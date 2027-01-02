use std::time::Duration;

use kontra_ui_model::{
    Asset, AssetKind, AssetRef, ImageMeta, ImageUse, Page, Range, Rect, Rgba, Role, Size, Widget,
};
use morf::prelude::{Input, Size as ViewSize};

use super::*;
use kontra_ui_pictures::Image;

fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    if let Ok(mut w) = e.write_header() {
        assert!(w.write_image_data(rgba).is_ok());
    }
    out
}

/// `el` painted on the CPU, as RGBA rows.
fn paint(ui: &mut Ui, el: El, w: u16, h: u16) -> Vec<[u8; 4]> {
    let (w, h) = (u32::from(w), u32::from(h));
    let frame = ui.frame(
        el,
        Some(ViewSize::new(w as f32, h as f32)),
        Input::default(),
        1. / 60.,
    );
    let Ok(frame) = frame else {
        panic!("laid out");
    };
    let mut pixmap = morf::Pixmap::new(w, h);
    morf::SoftwareRenderer::new(w, h).render_scene(frame.scene, &mut pixmap);
    pixmap.data().as_chunks::<4>().0.to_vec()
}

#[test]
fn stock_atlas_label_uses_the_authored_left_inset() {
    let glyph = Arc::new(Image::rgba(1, 1, vec![255; 4]).unwrap());
    let glyphs: kontra_ui_pictures::Glyphs = vec![glyph; 256].into();
    let style = model::TextStyle {
        align: model::Align::Left,
        color: Rgba::rgb(0xff0000),
        ..model::TextStyle::default()
    };
    let label = stock::label(
        "A",
        &style,
        Some(0),
        (24., 8., 1., 1.),
        (13., 3.),
        (&glyphs, 3),
    )
    .unwrap();
    let pixels = paint(&mut Ui::default(), label, 24, 8);
    assert_eq!(pixels.iter().position(|p| *p == [255, 0, 0, 255]), Some(13));
}

#[test]
fn a_centred_atlas_label_sits_one_pixel_right_of_the_middle() {
    let glyph = Arc::new(Image::rgba(2, 1, vec![255; 8]).unwrap());
    let glyphs: kontra_ui_pictures::Glyphs = vec![glyph; 256].into();
    let style = model::TextStyle {
        align: model::Align::Center,
        color: Rgba::rgb(0xff0000),
        ..model::TextStyle::default()
    };
    // 20 px, 2 px each side and a 2 px glyph: the middle is x 9, Kontakt 10.
    let label = stock::label(
        "A",
        &style,
        Some(0),
        (20., 4., 1., 1.),
        (2., 2.),
        (&glyphs, 3),
    );
    let pixels = paint(&mut Ui::default(), label.unwrap(), 20, 4);
    assert_eq!(pixels.iter().position(|p| *p == [255, 0, 0, 255]), Some(10));
}

#[test]
fn fonts_1_and_13_count_an_unset_textpos_y_as_0_then_drop_2_px() {
    let (pixel, face) = (model::Font::Stock(0), model::Font::Stock(13));
    assert_eq!(super::atlas_top(&pixel, None), None);
    assert_eq!(super::atlas_top(&pixel, Some(0)), Some(0));
    assert_eq!(super::atlas_top(&face, None), Some(2));
    assert_eq!(super::atlas_top(&face, Some(0)), Some(2));
    assert_eq!(super::atlas_top(&face, Some(6)), Some(8));
}

/// A 20x10 page: grey, a wallpaper 10 px tall whose top 4 rows the skin
/// offset scrolls away, and a knob whose 2-frame strip shows its value.
fn tree() -> (Interface, Vec<u8>, Vec<u8>) {
    let red_green: Vec<u8> = (0..20 * 14)
        .flat_map(|i| {
            if i < 20 * 4 {
                [255, 0, 0, 255]
            } else {
                [0, 255, 0, 255]
            }
        })
        .collect();
    let blue_white: Vec<u8> = (0..4 * 8)
        .flat_map(|i| {
            if i < 4 * 4 {
                [0, 0, 255, 255]
            } else {
                [255; 4]
            }
        })
        .collect();
    let mut tree = Interface::default();
    let mut page = Page {
        size: Size {
            width: 20.,
            height: 10.,
        },
        ..Page::default()
    };
    page.background.color = Some(Rgba::rgb(0x808080));
    page.background.image = Some(AssetRef(0));
    page.background.offset_y = 4;
    tree.pages.push(page);
    tree.assets.push(Asset {
        path: "wall.png".into(),
        kind: AssetKind::Image(ImageMeta::default()),
    });
    tree.assets.push(Asset {
        path: "knob.png".into(),
        kind: AssetKind::Image(ImageMeta {
            frames: 2,
            size: Some(Size {
                width: 4.,
                height: 4.,
            }),
            ..ImageMeta::default()
        }),
    });
    let range = Range {
        min: 0.,
        max: 10.,
        ..Range::default()
    };
    let mut knob = Widget::new(
        "$knob",
        PageRef(0),
        Rect::new(2, 2, 30, 30),
        Kind::Knob {
            range,
            display: model::Display::default(),
        },
    );
    knob.images.push(ImageUse::new(AssetRef(1), Role::Strip));
    knob.value = Some(model::Value::Integer(10));
    tree.widgets.push(knob);
    (tree, png(20, 14, &red_green), png(4, 8, &blue_white))
}

static DECODE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock_decodes() -> std::sync::MutexGuard<'static, ()> {
    DECODE_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn pictures(wall: Vec<u8>, knob: Vec<u8>) -> Pictures {
    Pictures::new(Box::new(move |p| match p {
        "wall.png" => Some(wall.clone()),
        "knob.png" => Some(knob.clone()),
        _ => None,
    }))
}

/// Frames of `tree` until every picture they ask for is back, and how
/// many widgets they built.
fn settle(ui: &mut Ui, tree: &Interface, pictures: &mut Pictures, scale: f64) -> usize {
    let mut built = 0;
    for _ in 0..2000 {
        let (el, b) = page(ui, 0, tree, PageRef(0), pictures, (scale, &[]));
        assert!(
            ui.frame(
                el,
                Some(ViewSize::new(40., 20.)),
                Input::default(),
                1. / 60.
            )
            .is_ok()
        );
        built += b;
        pictures.poll();
        if pictures.pending() == 0 {
            let (el, b) = page(ui, 0, tree, PageRef(0), pictures, (scale, &[]));
            assert!(
                ui.frame(
                    el,
                    Some(ViewSize::new(40., 20.)),
                    Input::default(),
                    1. / 60.
                )
                .is_ok()
            );
            return built + b;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    built
}

#[test]
#[ignore = "MORF2-GAP(render): sRGB/u8 rounding yields [127,127,127,255] instead of [128,128,128,255]"]
fn a_page_draws_its_wallpaper_from_the_skin_offset_and_a_knob_at_its_value() {
    let (mut tree, wall, knob) = tree();
    let mut ui = crate::ui();
    let mut pictures = pictures(wall, knob);
    // The first frame waits on no picture: it is the page colour.
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    assert_eq!(
        paint(&mut ui, el, 20, 10).first(),
        Some(&[128, 128, 128, 255])
    );
    settle(&mut ui, &tree, &mut pictures, 1.);
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 20, 10);
    let at = |x: usize, y: usize| px.get(y * 20 + x).copied();
    assert_eq!(
        at(0, 0),
        Some([0, 255, 0, 255]),
        "the offset hides the red rows"
    );
    // The strip's frame size wins over the control's 30x30.
    assert_eq!(
        at(3, 3),
        Some([255; 4]),
        "value 10 of 0..10 is the last frame"
    );
    assert_eq!(at(7, 3), Some([0, 255, 0, 255]));
    if let Some(w) = tree.widgets.first_mut() {
        w.value = Some(model::Value::Integer(0));
    }
    // The shown frame stands in until the new one is decoded.
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    assert_eq!(
        paint(&mut ui, el, 20, 10).get(3 * 20 + 3).copied(),
        Some([255; 4])
    );
    settle(&mut ui, &tree, &mut pictures, 1.);
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    assert_eq!(
        paint(&mut ui, el, 20, 10).get(3 * 20 + 3).copied(),
        Some([0, 0, 255, 255])
    );
}

/// A resizable wallpaper taller than its page shows its own rows under the
/// skin offset; squeezed into the page, red would cover the top row.
#[test]
fn a_resizable_wallpaper_is_not_squeezed_into_a_smaller_page() {
    let (mut tree, wall, knob) = tree();
    tree.picture_sizing = model::PictureSizing::IntrinsicWhenUnstretched;
    if let Some(Asset {
        kind: AssetKind::Image(meta),
        ..
    }) = tree.assets.first_mut()
    {
        meta.size = Some(Size {
            width: 20.,
            height: 14.,
        });
        meta.stretch = [true, true];
    }
    let mut ui = crate::ui();
    let mut pictures = pictures(wall, knob);
    settle(&mut ui, &tree, &mut pictures, 1.);
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 20, 10);
    for row in [0, 9] {
        assert_eq!(px.get(row * 20 + 15), Some(&[0, 255, 0, 255]), "row {row}");
    }
}

#[test]
fn a_kontra_page_draws_its_controls_on_the_wallpaper_without_their_pictures() {
    let (tree, wall, knob) = tree();
    let mut ui = crate::ui();
    let mut pictures = pictures(wall, knob);
    settle(&mut ui, &tree, &mut pictures, 1.);
    let kontra = Presentation::Kontra;
    let (el, _) = page_as(
        &mut ui,
        0,
        &tree,
        PageRef(0),
        &mut pictures,
        (1., &[]),
        kontra,
    );
    let px = paint(&mut ui, el, 20, 10);
    let at = |x: usize, y: usize| px.get(y * 20 + x).copied();
    assert_eq!(at(0, 0), Some([0, 255, 0, 255]), "the wallpaper stays");
    assert!(!px.contains(&[255; 4]), "no knob strip");
    assert!(
        px.iter()
            .any(|p| ![[0, 255, 0, 255], [128, 128, 128, 255]].contains(p)),
        "a stock knob"
    );
}

/// A wordless button's picture is its label (an icon): KONTRA keeps it
/// rather than draw a blank stock button.
#[test]
fn a_kontra_page_keeps_a_wordless_buttons_picture() {
    let (mut tree, wall, knob) = tree();
    tree.widgets[0].kind = Kind::Button { momentary: false };
    assert!(tree.widgets[0].label_in_image());
    let mut ui = crate::ui();
    let mut pictures = pictures(wall, knob);
    settle(&mut ui, &tree, &mut pictures, 1.);
    let kontra = Presentation::Kontra;
    let (el, _) = page_as(
        &mut ui,
        0,
        &tree,
        PageRef(0),
        &mut pictures,
        (1., &[]),
        kontra,
    );
    let px = paint(&mut ui, el, 20, 10);
    assert!(
        px.iter().any(|p| [[255; 4], [0, 0, 255, 255]].contains(p)),
        "its picture"
    );
}

#[test]
fn an_idle_frame_builds_no_widget_and_a_moved_knob_builds_one() {
    let _decode_lock = lock_decodes();
    let (mut tree, wall, knob) = tree();
    let mut second = tree
        .widgets
        .first()
        .cloned()
        .unwrap_or_else(|| Widget::new("", PageRef(0), Rect::default(), Kind::Label));
    second.rect = Rect::new(10, 2, 4, 4);
    tree.widgets.push(second);
    let mut pictures = pictures(wall, knob);
    let mut ui = crate::ui();
    settle(&mut ui, &tree, &mut pictures, 2.);
    assert_eq!(
        settle(&mut ui, &tree, &mut pictures, 2.),
        0,
        "nothing moved, nothing built"
    );
    if let Some(w) = tree.widgets.get_mut(1) {
        w.value = Some(model::Value::Integer(3));
    }
    assert_eq!(settle(&mut ui, &tree, &mut pictures, 2.), 1);
}

#[test]
fn a_skin_offset_runs_through_the_wallpaper_across_its_frames() {
    // Una Corda: four 569-pixel frames, a 68-pixel header, the second tab
    // at a skin offset of 1138: the page starts 68 rows into frame 2.
    assert_eq!(wallpaper((0, 68, 1138), 569., 4), [(2, -68.), (3, 501.)]);
    // No offset: frame 0 from the header down, frame 1 under it.
    assert_eq!(wallpaper((0, 68, 0), 569., 4), [(0, -68.), (1, 501.)]);
    // A picture state picks the frame; a one-frame file shows only it.
    assert_eq!(wallpaper((1, 0, 0), 500., 2), [(1, 0.)]);
    assert_eq!(wallpaper((0, 68, 0), 569., 1), [(0, -68.)]);
}

#[test]
fn a_picture_made_for_the_old_header_fills_its_page() {
    // Fazioli: a 364-row picture behind a 320-row page.
    assert_eq!(header_rows((68, 0), (364., 1), 320.), 44);
    // With 4 rows shown above the page, 324 in all.
    assert_eq!(header_rows((64, 4), (364., 1), 320.), 40);
    // Made for today's header, as tall as the page, or a strip: as it was.
    assert_eq!(header_rows((68, 0), (388., 1), 320.), 68);
    assert_eq!(header_rows((68, 0), (320., 1), 320.), 68);
    assert_eq!(header_rows((68, 0), (364., 4), 320.), 68);
    assert_eq!(header_rows((0, 0), (364., 1), 320.), 0);
}

/// An attached level meter lights from the bottom with the part's peak; a
/// frame at the same level rebuilds nothing, so a silent part draws no new
/// frames.
#[test]
fn a_level_meter_lights_with_the_peak_and_idles_when_it_holds() {
    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: Size {
            width: 4.,
            height: 10.,
        },
        ..Page::default()
    });
    let mut m = Widget::new(
        "$meter",
        PageRef(0),
        Rect::new(0, 0, 4, 10),
        Kind::LevelMeter {
            orientation: model::Orientation::Vertical,
            channel: Some(0),
            bus: None,
        },
    );
    m.colors.on = Some(Rgba::rgb(0xff0000));
    m.colors.off = Some(Rgba::rgb(0x0000ff));
    tree.widgets.push(m);
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    // Half lit on its channel (left); the right is dark.
    let lit = |level| crate::Shown {
        level,
        ..Default::default()
    };
    let half = [lit(0.5), lit(0.)];
    let (el, built) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[half]));
    assert_eq!(built, 1);
    let pix = paint(&mut ui, el, 4, 10);
    assert_eq!(pix.get(4 * 2), Some(&[0, 0, 255, 255]));
    assert_eq!(pix.get(4 * 8), Some(&[255, 0, 0, 255]));
    let (_, again) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[half]));
    assert_eq!(again, 0);
    let (_, louder) = page(
        &mut ui,
        0,
        &tree,
        PageRef(0),
        &mut pictures,
        (1., &[[lit(1.), lit(0.)]]),
    );
    assert_eq!(louder, 1);
}

/// A script value edit with no picture draws Kontakt's dark stock field
/// (Pacific's light font-13 words read on it); hiding its background
/// leaves the page showing through.
#[test]
fn an_unpictured_script_control_draws_its_stock_field() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 20.,
            height: 10.,
        },
        background: model::Background {
            color: Some(Rgba::rgb(0xeeeee4)),
            ..model::Background::default()
        },
        ..Page::default()
    });
    let mut edit = Widget::new(
        "$edit",
        PageRef(0),
        Rect::new(0, 0, 20, 10),
        Kind::ValueEdit {
            range: Range::default(),
            display: model::Display::default(),
            arrows: false,
        },
    );
    edit.text = "Transpose".into();
    edit.value = Some(model::Value::Integer(0));
    tree.widgets.push(edit);
    assert_eq!(caption(&tree.widgets[0]), "Transpose 0");
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 20, 10);
    let dark = px.get(20 + 2).is_some_and(|p| p[0] < 80);
    assert!(dark, "a stock field under the words");
    if let Some(w) = tree.widgets.first_mut() {
        w.hide.background = true;
    }
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    assert_eq!(
        paint(&mut ui, el, 20, 10).get(20 + 2),
        Some(&[0xee, 0xee, 0xe4, 255])
    );
}

/// A value edit with a picture of its own shows its title and its value
/// apart, as an unpictured one does: the value stands at the right, whole,
/// however little room the title leaves it. Neither draws its words twice.
#[test]
fn a_pictured_value_edit_keeps_its_value_beside_its_title() {
    let (mut tree, ..) = tree();
    tree.stock_skin = model::StockSkin::Kontakt;
    (tree.pages[0].size.width, tree.pages[0].size.height) = (75., 18.);
    let image = tree.widgets[0].images[0];
    let mut edit = Widget::new(
        "$limit",
        PageRef(0),
        Rect::new(0, 0, 75, 18),
        Kind::ValueEdit {
            range: Range {
                min: 1.,
                max: 12.,
                default: 1.,
                step: Some(1.),
            },
            display: model::Display::default(),
            arrows: false,
        },
    );
    edit.value = Some(model::Value::Integer(12));
    // One editor for all, so what it remembers of a widget is tested too.
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    // The words drawn, and where each starts and ends.
    let mut words = |edit: &Widget| {
        tree.widgets = vec![edit.clone()];
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
        let frame = ui
            .frame(
                el,
                Some(ViewSize::new(75., 18.)),
                Input::default(),
                1. / 60.,
            )
            .unwrap();
        (frame.scene.commands.iter())
            .filter_map(|c| match c {
                morf::PaintCmd::Text {
                    text, rect, color, ..
                } => {
                    let ink = color.to_srgb_rgba8();
                    assert!(ink.iter().all(|&c| c > 250), "{text:?} is white: {ink:?}");
                    Some((text.as_str().to_owned(), rect.x, rect.x + rect.w))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    edit.text = "Limit".into();
    let [(title, ..), (value, ..)] = &words(&edit)[..] else {
        panic!("an unpictured edit draws its title and its value once");
    };
    assert_eq!((title.as_str(), value.as_str()), ("Limit:", "12"));
    edit.images.push(image);
    // The arrows a hover draws take the right 14.5 points, clear of the value.
    for (arrows_on, ends) in [(false, 75.), (true, 60.5)] {
        if let Kind::ValueEdit { arrows, .. } = &mut edit.kind {
            *arrows = arrows_on;
        }
        for title in ["Limit", "A title longer than its box"] {
            edit.text = title.into();
            let drawn = words(&edit);
            let [(name, left, _), (value, start, end)] = &drawn[..] else {
                panic!("a title and a value: {drawn:?}");
            };
            assert_eq!((name.as_str(), value.as_str()), (title, "12"));
            assert!(*left < 4., "the title starts at the left: {drawn:?}");
            assert!(*start > 40. && *end <= ends, "{drawn:?}");
        }
    }
    // The same words, split elsewhere, are drawn anew.
    for (title, value) in [("Low", "pass 4"), ("Low pass", "4")] {
        (edit.text, edit.value_text) = (title.into(), Some(value.into()));
        let drawn = words(&edit);
        let drawn: Vec<_> = drawn.iter().map(|w| w.0.as_str()).collect();
        assert_eq!(drawn, [title, value]);
    }
}

/// The title gets all the room the value leaves at the size it is drawn in,
/// which a stock face and a font's line height both make smaller.
#[test]
fn a_pictured_value_edit_measures_its_value_as_drawn() {
    let font = crate::NOTO_FACE.as_ref().unwrap();
    let edit = Widget::new("$v", PageRef(0), Rect::new(0, 0, 90, 18), Kind::Label);
    let by_height = model::TextPolicy {
        line_pitch: model::LinePitch::FontLineHeight,
        ..model::TextPolicy::KONTAKT
    };
    let em = kontra_ui_pictures::em_per_height(font);
    for (face, policy, drawn) in [
        (model::Font::Stock(1), model::TextPolicy::KONTAKT, 11.),
        (model::Font::File(AssetRef(0)), by_height, 16. * em),
    ] {
        let style = model::TextStyle {
            font: face,
            size: Some(16.),
            inset: Some([0., 0.]),
            color: Rgba::rgb(0xFF_FFFF),
            ..model::TextStyle::default()
        };
        let wide = |s: &str| kontra_ui_pictures::line_width(font, s, drawn).unwrap();
        // Just enough for both, and the gap of two points between them.
        let width = wide("Cutoff") + wide("12345") + 3.;
        let el = crate::field_el(
            ("Cutoff", "12345"),
            Some(&style),
            &edit,
            (width, 18.),
            (1., 1.),
            (None, Some(font)),
            &policy,
        );
        let mut ui = crate::ui();
        let size = Some(ViewSize::new(width as f32, 18.));
        let frame = ui.frame(el, size, Input::default(), 1. / 60.).unwrap();
        let title = frame.scene.commands.iter().find_map(|c| match c {
            morf::PaintCmd::Text { text, rect, .. } if text.as_str() == "Cutoff" => Some(rect.w),
            _ => None,
        });
        let title = f64::from(title.expect("the title is drawn"));
        assert!(title > wide("Cutoff") - 1., "{title} of {}", wide("Cutoff"));
    }
}

/// A value edit narrower than its arrows still lays out: its words get no
/// room rather than less than none (Conflux's 6.6-point fine-tune fields,
/// whose refusal froze the whole editor on the old frame).
#[test]
fn a_value_edit_narrower_than_its_arrows_still_draws() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 20.,
            height: 10.,
        },
        ..Page::default()
    });
    let mut edit = Widget::new(
        "$fine",
        PageRef(0),
        Rect::new(0, 0, 6, 10),
        Kind::ValueEdit {
            range: Range::default(),
            display: model::Display::default(),
            arrows: true,
        },
    );
    edit.value = Some(model::Value::Integer(0));
    tree.widgets.push(edit);
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    paint(&mut ui, el, 20, 10);
}

/// A resizable picture keeps its fixed ends and stretches the rest
/// (CHORUS's selected-row glow: 26 px, 12 px fixed each side, on a 260
/// point row); a control shorter than both ends shrinks them alike.
#[test]
fn a_resizable_picture_keeps_its_fixed_ends() {
    assert_eq!(
        cuts(true, (12, 12), (26., 26), 260., 1.),
        [(0, 12, 12.), (12, 2, 236.), (14, 12, 12.)]
    );
    assert_eq!(
        cuts(true, (12, 12), (26., 39), 390., 1.5),
        [(0, 18, 18.), (18, 3, 354.), (21, 18, 18.)],
        "decoded at 1.5x, drawn at 1.5 points a pixel"
    );
    assert_eq!(
        cuts(true, (12, 12), (26., 26), 12., 1.),
        [(0, 12, 6.), (14, 12, 6.)]
    );
    assert_eq!(cuts(false, (12, 12), (26., 26), 260., 1.), [(0, 26, 260.)]);
}

#[test]
fn a_note_names_value_edit_reads_its_note() {
    let mut w = Widget::new(
        "$ks",
        PageRef(0),
        Rect::new(0, 0, 70, 18),
        Kind::ValueEdit {
            range: Range::default(),
            display: model::Display {
                ratio: 0.,
                ..model::Display::default()
            },
            arrows: false,
        },
    );
    w.value = Some(model::Value::Integer(12));
    assert_eq!(readout(&w), "C-1");
}

#[test]
fn a_script_switch_with_no_picture_draws_kontakts_stock_button() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 20.,
            height: 10.,
        },
        ..Page::default()
    });
    tree.widgets.push(Widget::new(
        "$s",
        PageRef(0),
        Rect::new(0, 0, 20, 10),
        Kind::Switch,
    ));
    let mut pictures = Pictures::new(Box::new(|_| None));
    let mut shade = |on: i32| {
        tree.widgets[0].value = Some(model::Value::Integer(on));
        let mut ui = crate::ui();
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
        paint(&mut ui, el, 20, 10).get(20 * 5 + 2).copied()
    };
    // Off: Kontakt's dark grey; on: its light face (measured on Pacific).
    assert_eq!(shade(0), Some([0x5f, 0x5f, 0x5f, 255]));
    assert!(shade(1).is_some_and(|p| p[0] > 0xe0));
}

/// A switch picture of any frame count sits one pixel right and down in its
/// face, drawn whole (Kontakt 8, probed at 100 % and 150 %).
#[test]
#[ignore = "MORF2-GAP(render): sRGB/u8 rounding yields [127,127,127,255] instead of [128,128,128,255] on page corner"]
fn a_switch_picture_sits_one_pixel_in() {
    let mut tree = Interface::default();
    let mut face = Page {
        size: Size {
            width: 8.,
            height: 4.,
        },
        ..Page::default()
    };
    face.background.color = Some(Rgba::rgb(0x808080));
    tree.pages.push(face);
    tree.assets.push(Asset {
        path: "sw.png".into(),
        kind: AssetKind::Image(ImageMeta {
            frames: 2,
            size: Some(Size {
                width: 4.,
                height: 2.,
            }),
            ..ImageMeta::default()
        }),
    });
    let mut switch = Widget::new("$s", PageRef(0), Rect::new(0, 0, 5, 3), Kind::Switch);
    let mut img = ImageUse::new(AssetRef(0), Role::Strip);
    img.inset = [1.0, 1.0];
    switch.images.push(img);
    switch.value = Some(model::Value::Integer(0));
    tree.widgets.push(switch);
    let red = png(4, 4, [255, 0, 0, 255].repeat(16).as_slice());
    let mut pictures = Pictures::new(Box::new(move |p| (p == "sw.png").then(|| red.clone())));
    let mut ui = crate::ui();
    settle(&mut ui, &tree, &mut pictures, 1.);
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 8, 4);
    let at = |x: usize, y: usize| px.get(y * 8 + x).copied();
    assert_eq!(at(0, 0), Some([128, 128, 128, 255]), "the corner is page");
    assert_eq!(at(1, 1), Some([255, 0, 0, 255]), "the picture starts 1 in");
    assert_eq!(at(4, 2), Some([255, 0, 0, 255]), "and runs its whole 4 x 2");
    assert_eq!(at(5, 2), Some([128, 128, 128, 255]), "the control clips it");
}

/// A label in a library picture font draws that font's glyph pixels, not
/// an outline face (Shreddage's RoadGeek FX labels).
#[test]
fn a_picture_font_label_draws_its_glyphs() {
    // 256 one-pixel glyphs under a row of red markers; 'A' is green.
    let mut rgba = vec![[255, 0, 0, 255]; 256];
    rgba.extend((0..256).map(|n| if n == 65 { [0, 255, 0, 255] } else { [0; 4] }));
    let font = png(256, 2, rgba.as_flattened());
    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: Size {
            width: 8.,
            height: 1.,
        },
        ..Page::default()
    });
    tree.assets.push(Asset {
        path: "font.png".into(),
        kind: AssetKind::BitmapFont,
    });
    tree.styles.push(model::TextStyle {
        font: model::Font::Bitmap(AssetRef(0)),
        size: None,
        color: Rgba::rgb(0xffffff),
        align: model::Align::Left,
        ..model::TextStyle::default()
    });
    let mut label = Widget::new("$l", PageRef(0), Rect::new(0, 0, 8, 1), Kind::Label);
    label.text = "AA".into();
    label.style = Some(model::StyleRef(0));
    tree.widgets.push(label);
    let mut pictures = Pictures::new(Box::new(move |p| (p == "font.png").then(|| font.clone())));
    let mut ui = crate::ui();
    settle(&mut ui, &tree, &mut pictures, 1.);
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 8, 1);
    // Left-aligned two pixels in: one green pixel per 'A'.
    assert_eq!(px.get(2..4), Some(&[[0, 255, 0, 255]; 2][..]), "{px:?}");
}

#[test]
fn kontra_draws_a_picture_slider_even_when_its_background_is_hidden() {
    let _decode_lock = lock_decodes();
    let (mut tree, wall, knob) = tree();
    let widget = tree.widgets.first_mut().unwrap();
    widget.kind = Kind::Slider {
        range: Range {
            min: 0.,
            max: 1.,
            default: 0.,
            step: None,
        },
        orientation: model::Orientation::Vertical,
    };
    widget.hide.background = true;
    assert!(!stock::shows(&tree, &tree.widgets[0], false));
    assert!(stock::shows(&tree, &tree.widgets[0], true));
    let mut ui = crate::ui();
    let mut pictures = pictures(wall, knob);
    let kontra = Presentation::Kontra;
    let (el, _) = page_as(
        &mut ui,
        0,
        &tree,
        PageRef(0),
        &mut pictures,
        (1., &[]),
        kontra,
    );
    let pixels = paint(&mut ui, el, 20, 10);
    assert!(pixels.iter().any(|p| *p != [128, 128, 128, 255]));
}

#[test]
#[ignore = "MORF2-GAP(kit): stock knob vertical gradient token unimplemented (upper=58, lower=58)"]
fn original_stock_knob_has_a_lit_upper_ring_and_shadow_below() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 90.,
            height: 40.,
        },
        ..Page::default()
    });
    tree.widgets.push(Widget::new(
        "$gain",
        PageRef(0),
        Rect::new(0, 0, 38, 40),
        Kind::Knob {
            range: Range::default(),
            display: model::Display::default(),
        },
    ));
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let pixels = paint(&mut ui, el, 90, 40);
    let upper = pixels[4 * 90 + 19][0];
    let lower = pixels[34 * 90 + 19][0];
    assert!(upper > lower + 10, "upper ring {upper}, lower ring {lower}");
}

#[test]
fn uvi_table_draws_fractional_bars_and_repaints_after_a_script_write() {
    let mut tree = Interface {
        table_style: model::TableStyle::UVI,
        ..Default::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 20.,
            height: 10.,
        },
        ..Default::default()
    });
    let mut w = Widget::new(
        "curve",
        PageRef(0),
        Rect {
            x: 0.,
            y: 0.,
            width: 20.,
            height: 10.,
        },
        Kind::Table {
            columns: 2,
            range: Range {
                min: 0.,
                max: 1.,
                default: 0.,
                step: None,
            },
            bipolar: false,
            cells: vec![0.25, 0.75],
            steps_shown: None,
        },
    );
    w.colors.background = Some(Rgba::rgb(0x000000));
    w.colors.bar = Some(Rgba::rgb(0xff0000));
    w.value = Some(model::Value::Reals(vec![0.25, 0.75]));
    tree.widgets.push(w);
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let before = paint(&mut ui, el, 20, 10);
    assert_eq!(before.get(5 * 20 + 5), Some(&[0, 0, 0, 255]));
    assert_eq!(before.get(5 * 20 + 15), Some(&[255, 0, 0, 255]));
    tree.widgets[0].value = Some(model::Value::Reals(vec![0.75, 0.25]));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let after = paint(&mut ui, el, 20, 10);
    assert_eq!(after.get(5 * 20 + 5), Some(&[255, 0, 0, 255]));
    assert_eq!(after.get(5 * 20 + 15), Some(&[0, 0, 0, 255]));
}

/// Hovering a script control shows its `set_control_help` text.
#[test]
fn hovering_a_control_shows_its_help() {
    let _decode_lock = lock_decodes();
    let (mut tree, wall, knob) = tree();
    if let Some(w) = tree.widgets.first_mut() {
        w.tooltip = "Filter cutoff".into();
    }
    let mut pictures = pictures(wall, knob);
    let mut ui = crate::ui();
    let hover = morf::prelude::PointerInput {
        pos: Some(Vec2::new(8., 8.)),
        ..morf::prelude::PointerInput::default()
    };
    let mut tip = None;
    for dt in [0.016, 0.016, 1.0] {
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (2., &[]));
        let f = ui.frame(el, Some(ViewSize::new(40., 20.)), Input::from(hover), dt);
        tip = f.ok().and_then(|f| f.tip.map(|(t, _)| t));
    }
    assert_eq!(tip.as_deref(), Some("Filter cutoff"));
}

#[test]
fn multiline_labels_draw_each_line_and_keep_empty_rows() {
    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: Size {
            width: 80.,
            height: 80.,
        },
        ..Default::default()
    });
    let mut label = Widget::new("$list", PageRef(0), Rect::new(0, 0, 80, 80), Kind::Label);
    label.text = "ONE\n\nTWO\n\nTHREE".into();
    label.text_y = Some(0);
    tree.widgets.push(label);
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let pixels = paint(&mut ui, el, 80, 80);
    let ink = |from: usize, to: usize| {
        pixels
            .iter()
            .skip(from * 80)
            .take((to - from) * 80)
            .filter(|p| p[0] > 30)
            .count()
    };
    assert!(ink(0, 13) > 5, "first line");
    assert_eq!(ink(13, 26), 0, "empty line");
    assert!(ink(26, 39) > 5, "second line");
    assert_eq!(ink(39, 52), 0, "empty line");
    assert!(ink(52, 65) > 5, "third line");
}

#[test]
fn label_caption_preserves_translator_normalized_text() {
    let mut widget = Widget::new("$label", PageRef(0), Rect::default(), Kind::Label);
    widget.text = "         Marcato Short".into();
    assert_eq!(plan::caption(&widget), "         Marcato Short");
}

#[test]
fn the_wheel_over_a_scrolling_region_never_scrolls_the_rack() {
    let _decode_lock = lock_decodes();
    let at = |y, h| Rect {
        x: 0.,
        y,
        width: 100.,
        height: h,
    };
    let mut port = Widget::new("port", PageRef(0), at(0., 100.), Kind::Panel);
    port.viewport = Some([0, 0]);
    let mut rows = Widget::new("rows", PageRef(0), at(0., 300.), Kind::Panel);
    rows.parent = Some(model::WidgetRef(0));
    let tree = Interface {
        pages: vec![Page {
            size: Size {
                width: 200.,
                height: 200.,
            },
            ..Page::default()
        }],
        widgets: vec![port, rows],
        ..Interface::default()
    };
    let mut pictures = pictures(Vec::new(), Vec::new());
    let mut ui = Ui::default();
    // While the inner region still has room to scroll (180 < max 200), it consumes
    // the wheel and the outer rack stays at 0.0.
    for n in 0..5 {
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
        let rack = col![col![el, block(200., 600.)].scroll().h(200.).id("rack")];
        let input = Input {
            pointer: morf::prelude::PointerInput {
                pos: Some(Vec2::new(50., 50.)),
                ..Default::default()
            },
            wheel: Vec2::new(0., if n >= 2 { 60. } else { 0. }),
            ..Default::default()
        };
        assert!(
            ui.frame(rack, Some(ViewSize::new(200., 200.)), input, 1. / 60.)
                .is_ok()
        );
    }
    assert!(
        (ui.scroll_y("kontra-v-0-0") - 180.).abs() < 1e-3,
        "the inner region consumes wheel while it has scroll room"
    );
    assert_eq!(
        ui.scroll_y("rack"),
        0.,
        "the rack does not scroll while the inner region can still scroll"
    );

    // Once the inner region hits its bottom (200), remaining wheel delta chains
    // cleanly to the outer rack (P0-7 nested wheel chaining).
    for _ in 0..4 {
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
        let rack = col![col![el, block(200., 600.)].scroll().h(200.).id("rack")];
        let input = Input {
            pointer: morf::prelude::PointerInput {
                pos: Some(Vec2::new(50., 50.)),
                ..Default::default()
            },
            wheel: Vec2::new(0., 60.),
            ..Default::default()
        };
        assert!(
            ui.frame(rack, Some(ViewSize::new(200., 200.)), input, 1. / 60.)
                .is_ok()
        );
    }
    assert!((ui.scroll_y("kontra-v-0-0") - 200.).abs() < 1e-3);
    assert!(
        ui.scroll_y("rack") > 0.,
        "overflow wheel past inner region end chains to the outer rack"
    );
}

/// A widget in a scrolling region sits where the script put it in that
/// region, the band a page shows above its y 0 counted once.
#[test]
fn a_widget_in_a_scrolling_region_keeps_its_place_under_the_band() {
    let _decode_lock = lock_decodes();
    let at = |y, h| Rect {
        x: 0.,
        y,
        width: 100.,
        height: h,
    };
    let mut port = Widget::new("port", PageRef(0), at(10., 100.), Kind::Panel);
    port.viewport = Some([0, 0]);
    let mut go = Widget::new(
        "go",
        PageRef(0),
        at(0., 20.),
        Kind::Button { momentary: true },
    );
    go.parent = Some(model::WidgetRef(0));
    let tree = Interface {
        pages: vec![Page {
            size: Size {
                width: 200.,
                height: 200.,
            },
            background: model::Background {
                above: 4,
                ..model::Background::default()
            },
            ..Page::default()
        }],
        widgets: vec![port, go],
        ..Interface::default()
    };
    let mut pictures = pictures(Vec::new(), Vec::new());
    let mut ui = Ui::default();
    for _ in 0..2 {
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
        assert!(
            ui.frame(
                el,
                Some(ViewSize::new(200., 210.)),
                Input::default(),
                1. / 60.
            )
            .is_ok()
        );
    }
    let y = |id: &str| ui.rect(id).map(|r| r.y);
    assert_eq!(y(&surface(0, 1)), Some(14.));
}

#[test]
fn a_pixel_font_stem_at_150_percent_is_one_full_and_one_half_column() {
    // Font pixels 0 and 1 over three screen pixels: 0 fills the first and
    // half the second, 1 the other half and the third.
    let cols = crate::stock::area(2, 3, 1.5);
    let share = |i: usize, j: usize| {
        cols.get(i)
            .and_then(|c| c.iter().find(|&&(k, _)| k == j))
            .map_or(0., |&(_, w)| w)
    };
    assert!((share(0, 0) - 1.).abs() < 1e-9);
    assert!((share(1, 0) - 0.5).abs() < 1e-9);
    assert!((share(1, 1) - 0.5).abs() < 1e-9);
    assert!((share(2, 1) - 1.).abs() < 1e-9);
}

/// Kontakt's grey bare-label face is a script `ui_label`'s only: a
/// native_ui text on a KSP page (no UI id) draws none (Conflux's tabs and
/// captions turned into grey boxes, #1507).
#[test]
fn only_a_script_label_draws_kontakts_bare_label_face() {
    let tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    let mut label = Widget::new("Edit", PageRef(0), Rect::new(0, 0, 40, 12), Kind::Label);
    assert!(crate::stock::label_face(&tree, &label, (40., 12., 1.)).is_none());
    label.source_id = Some(7);
    assert!(crate::stock::label_face(&tree, &label, (40., 12., 1.)).is_some());
}

/// At 125 %, 150 % and 200 % a picture at a whole logical place paints its
/// device-scaled pixels as they are: its edges sit on whole pixels, so the
/// renderer never filters it a second time at a half-pixel offset.
#[test]
#[ignore = "MORF2-GAP(render): 1.5x zoom resampling off by 1 LSB (20 vs 19)"]
fn a_picture_lands_on_whole_pixels_at_every_zoom() {
    let row: Vec<u8> = (0..8)
        .flat_map(|i| if i % 2 == 0 { [255; 4] } else { [0, 0, 0, 255] })
        .collect();
    for scale in [1.25, 1.5, 2.] {
        let mut tree = Interface::default();
        let mut face = Page {
            size: Size {
                width: 12.,
                height: 4.,
            },
            ..Page::default()
        };
        face.background.color = Some(Rgba::rgb(0));
        tree.pages.push(face);
        tree.assets.push(Asset {
            path: "p.png".into(),
            kind: AssetKind::Image(ImageMeta {
                frames: 1,
                size: Some(Size {
                    width: 8.,
                    height: 2.,
                }),
                ..ImageMeta::default()
            }),
        });
        let mut label = Widget::new("$l", PageRef(0), Rect::new(1, 1, 8, 2), Kind::Label);
        label.images.push(ImageUse::new(AssetRef(0), Role::Strip));
        tree.widgets.push(label);
        let file = png(8, 2, &row.repeat(2));
        let mut pictures = Pictures::new(Box::new(move |p| (p == "p.png").then(|| file.clone())));
        let mut ui = crate::ui();
        settle(&mut ui, &tree, &mut pictures, scale);
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (scale, &[]));
        let w = (12. * scale).ceil() as usize;
        let px = paint(&mut ui, el, w as u16, (4. * scale).ceil() as u16);
        let (x0, y) = ((scale).round() as usize, (1.5 * scale) as usize);
        let want: Vec<u8> = Image::rgba(8, 2, row.repeat(2))
            .and_then(|i| kontra_ui_pictures::at(i, scale as f32))
            .map(|i| {
                i.rgba
                    .chunks(4)
                    .take(i.width as usize)
                    .map(|p| p[0])
                    .collect()
            })
            .unwrap_or_default();
        let got: Vec<u8> = (x0..x0 + want.len())
            .map(|x| px.get(y * w + x).map_or(0, |p| p[0]))
            .collect();
        assert!(!want.is_empty());
        assert_eq!(got, want, "at {scale}");
    }
}

/// At 50 % (the smallest editor size) a pixel font's two pixels share one
/// device pixel half and half: Kontakt's area law, read down as well as up.
#[test]
fn a_pixel_font_at_50_percent_averages_each_pair_of_pixels() {
    let cols = crate::stock::area(4, 2, 0.5);
    assert_eq!(cols, [vec![(0, 0.5), (1, 0.5)], vec![(2, 0.5), (3, 0.5)]]);
}

/// A stock XY pad as Kontakt 8 draws one (probe/xy.ksp at 100 %): the
/// frame line 7 in, the active cursor filled, the other hollow, y up.
#[test]
#[ignore = "MORF2-GAP(render): sRGB/u8 rounding on #787878 active cursor yields 119 instead of 120"]
fn a_stock_xy_pad_draws_its_frame_and_cursors_where_kontakt_does() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 200.,
            height: 150.,
        },
        ..Page::default()
    });
    let mut pad = Widget::new(
        "?xy",
        PageRef(0),
        Rect::new(0, 0, 200, 150),
        Kind::Xy {
            cursors: 2,
            sensitivity: [None; 2],
            mouse_mode: None,
        },
    );
    pad.value = Some(model::Value::Reals(vec![0.2, 0.8, 0.8, 0.2]));
    tree.widgets.push(pad);
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 200, 150);
    let at = |x: usize, y: usize| px.get(y * 200 + x).map(|p| p[0]);
    // Kontakt: the active cursor's square 38..50 by 28..40, filled #787878.
    assert_eq!(at(44, 34), Some(0x78));
    assert_eq!(at(38, 34), Some(0xFF));
    // The frame line, and the field inside it.
    assert_eq!(at(7, 75), Some(0xA6));
    assert_eq!(at(100, 75), Some(0x3F));
    // The second cursor (0.8, 0.2): its edge at 149, hollow inside.
    assert_eq!(at(149, 115), Some(0xFF));
    assert_eq!(at(155, 115), Some(0x3F));
}

/// A press on a cursor that does not move it edits nothing: its corner,
/// unrounded, gives back its values (200 by 150 at 0.5, where the drawn
/// corner rounds to 94, 69).
#[test]
fn an_xy_cursor_corner_gives_back_its_values() {
    let mut pad = Widget::new(
        "?xy",
        PageRef(0),
        Rect::new(0, 0, 200, 150),
        Kind::Xy {
            cursors: 1,
            sensitivity: [None; 2],
            mouse_mode: None,
        },
    );
    pad.value = Some(model::Value::Reals(vec![0.5, 0.5]));
    for art in [None, Some((2., 2.))] {
        let corner = xy::corner(&pad, 0, (200., 150.), art);
        let back = corner.map(|c| xy::value(c, (200., 150.), art));
        assert!(back.is_some_and(|(x, y)| (x - 0.5).abs() < 1e-9 && (y - 0.5).abs() < 1e-9));
    }
}

/// A meter's range narrows or inverts what it shows (`RANGE_MIN`/`MAX`,
/// default 0 to 1000000; probe/wave.ksp).
#[test]
fn a_meter_range_narrows_and_inverts_its_display() {
    assert!((crate::ranged(0.75, None) - 0.75).abs() < 1e-9);
    assert!((crate::ranged(0.75, Some([0, 500_000])) - 1.5).abs() < 1e-9);
    assert!((crate::ranged(0.75, Some([1_000_000, 0])) - 0.25).abs() < 1e-9);
    assert!((crate::ranged(0.75, Some([500_000, 1_000_000])) - 0.5).abs() < 1e-9);
}

/// A waveform sits in the stock rim on a #3F3F3F field under its
/// background at `BG_ALPHA`: red at 128 shows #9F1F1F (probe/wave.ksp).
#[test]
fn a_waveform_background_blends_over_its_field_at_its_alpha() {
    let mut w = Widget::new("$w", PageRef(0), Rect::new(0, 0, 20, 10), Kind::Waveform);
    w.colors.background = Some(Rgba::rgb(0xFF_0000));
    let wave = model::Waveform {
        zone: 0,
        flags: 0,
        cursor_us: 0,
        table: vec![],
        highlighted: None,
        midi_start_note: 60,
        peaks: vec![[0, 0]; 4],
        length_us: 1,
        xray: false,
        density: vec![],
        frames: vec![],
        frame: 0,
        alpha: [Some(128), None, None, None, None],
    };
    let img = crate::wave::raster(&wave, crate::wave::Look::of(&w), (20, 10, 1.));
    let px = |x: usize, y: usize| {
        let i = (y * 20 + x) * 4;
        img.as_ref()
            .and_then(|img| img.rgba.get(i..i + 4))
            .and_then(|p| <[u8; 4]>::try_from(p).ok())
    };
    assert_eq!(px(0, 0), Some([0x2C, 0x2C, 0x2C, 255]));
    assert_eq!(px(1, 1), Some([0x39, 0x39, 0x39, 255]));
    assert_eq!(px(3, 2), Some([0x9F, 0x1F, 0x1F, 255]));
}

/// A wavetable frame drawn narrower than its points still shows a spike
/// that falls between two pixel edges, and a huge display rasterises
/// within its budget, stretched to its box.
#[test]
fn a_wavetable_keeps_its_spikes_and_its_raster_is_bounded() {
    let w = Widget::new(
        "$t",
        PageRef(0),
        Rect::new(0, 0, 64, 40),
        Kind::Wavetable {
            three_d: false,
            parallax: [0, 0],
        },
    );
    let mut cycle = vec![0i8; 256];
    if let Some(p) = cycle.get_mut(66) {
        *p = 127;
    }
    let wave = model::Waveform {
        zone: 0,
        flags: 0,
        cursor_us: -1,
        table: vec![],
        highlighted: None,
        midi_start_note: 60,
        peaks: vec![],
        length_us: 1,
        xray: false,
        density: vec![],
        frames: vec![cycle],
        frame: 0,
        alpha: [None; 5],
    };
    let look = crate::wave::Look::of(&w);
    let img = crate::wave::raster(&wave, look, (64, 40, 1.));
    // Point 66 of 255 lands in column 16; the top 0.9 of the half height
    // is lit there.
    let lit = |x: usize, y: usize| {
        let i = (y * 64 + x) * 4;
        img.as_ref()
            .and_then(|img| img.rgba.get(i))
            .is_some_and(|&r| r > 0x80)
    };
    assert!((3..8).any(|y| lit(16, y)), "the spike shows");
    let big = crate::wave::raster(&wave, look, (10_000, 10_000, 1.));
    let size = big.as_ref().map(|i| i.rgba.len() / 4);
    assert!(size.is_some_and(|n| n <= 2_000_000), "{size:?}");
}

#[test]
fn state_styles_select_on_hover_and_pressed_fonts_with_fallback() {
    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: Size {
            width: 40.,
            height: 20.,
        },
        ..Page::default()
    });
    let mk_style = |rgb: u32| model::TextStyle {
        font: model::Font::Stock(1),
        size: Some(12.),
        color: Rgba::rgb(rgb),
        align: model::Align::Center,
        ..model::TextStyle::default()
    };
    // 0: off, 1: on, 2: off_pressed, 3: on_hover
    tree.styles.push(mk_style(0x11_1111));
    tree.styles.push(mk_style(0xFF_0000));
    tree.styles.push(mk_style(0x00_FF00));
    tree.styles.push(mk_style(0x00_00FF));

    let mut sw = Widget::new("$sw", PageRef(0), Rect::new(0, 0, 40, 20), Kind::Switch);
    sw.text = "ON".into();
    sw.style = Some(model::StyleRef(0));
    sw.state_styles = [
        Some(model::StyleRef(0)),
        Some(model::StyleRef(1)),
        Some(model::StyleRef(2)),
        None, // on_pressed falls back to state_styles[1] (on)
        None, // off_hover falls back to state_styles[0] (off)
        Some(model::StyleRef(3)),
    ];
    sw.value = Some(model::Value::Integer(0));
    tree.widgets.push(sw);

    let style_of =
        |tree: &Interface, pressed: &[model::WidgetRef], hovered: &[model::WidgetRef]| {
            plan::page(tree, PageRef(0), false, 1., (pressed, hovered))
                .and_then(|p| p.widgets.into_iter().next()?.style_ref)
        };
    let r0 = model::WidgetRef(0);
    assert_eq!(style_of(&tree, &[], &[]), Some(model::StyleRef(0)));
    assert_eq!(style_of(&tree, &[r0], &[]), Some(model::StyleRef(2)));
    assert_eq!(style_of(&tree, &[], &[r0]), Some(model::StyleRef(0)));

    tree.widgets[0].value = Some(model::Value::Integer(1));
    assert_eq!(style_of(&tree, &[], &[]), Some(model::StyleRef(1)));
    assert_eq!(style_of(&tree, &[r0], &[]), Some(model::StyleRef(1)));
    assert_eq!(style_of(&tree, &[], &[r0]), Some(model::StyleRef(3)));
}

#[test]
#[ignore = "MORF2-GAP(text): unspecified switch caption fallback size renders 1 ink row instead of 8"]
fn pictureless_switch_caption_uses_the_selected_state_size() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 80.,
            height: 40.,
        },
        background: model::Background {
            color: Some(Rgba::rgb(0)),
            ..Default::default()
        },
        ..Page::default()
    });
    for size in [Some(10.), Some(20.), None] {
        tree.styles.push(model::TextStyle {
            font: model::Font::Default,
            size,
            // Red words, told apart from the body $HIDE_PART_BG keeps.
            color: Rgba::rgb(0xff_0000),
            align: model::Align::Center,
            ..model::TextStyle::default()
        });
    }
    let mut sw = Widget::new("$sw", PageRef(0), Rect::new(0, 0, 80, 40), Kind::Switch);
    sw.text = "ON".into();
    sw.hide.background = true;
    sw.state_styles = [
        Some(model::StyleRef(0)),
        Some(model::StyleRef(1)),
        None,
        None,
        None,
        None,
    ];
    tree.widgets.push(sw);

    let mut pictures = Pictures::new(Box::new(|_| None));
    let mut ui = crate::ui();
    let mut ink_rows = |tree: &mut Interface, value, on_style| {
        if let Some(sw) = tree.widgets.first_mut() {
            sw.value = Some(model::Value::Integer(value));
            sw.state_styles[1] = Some(model::StyleRef(on_style));
        }
        let (el, _) = page(&mut ui, 0, tree, PageRef(0), &mut pictures, (1., &[]));
        paint(&mut ui, el, 80, 40)
            .as_chunks::<80>()
            .0
            .iter()
            .filter(|row| row.iter().any(|p| p[0] > 128 && p[1] < 64))
            .count()
    };
    let off = ink_rows(&mut tree, 0, 1);
    let on = ink_rows(&mut tree, 1, 1);
    let fallback = ink_rows(&mut tree, 1, 2);

    assert!(0 < off && off < on, "off={off}, on={on}");
    assert_eq!(fallback, off, "the unspecified size defaults to 10 points");
}

#[test]
fn pressed_button_shifts_caption_only_when_text_shift_on_press_is_enabled() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 40.,
            height: 20.,
        },
        ..Page::default()
    });
    let mut btn = Widget::new(
        "$b",
        PageRef(0),
        Rect::new(0, 0, 40, 20),
        Kind::Button { momentary: false },
    );
    btn.text = "GO".into();
    btn.text_shift_on_press = true;
    tree.widgets.push(btn);

    let r0 = model::WidgetRef(0);
    let plan_idle = plan::page(&tree, PageRef(0), false, 1., (&[], &[])).unwrap();
    assert!(!plan_idle.widgets[0].text_shift);
    let plan_held = plan::page(&tree, PageRef(0), false, 1., (&[r0], &[])).unwrap();
    assert!(plan_held.widgets[0].text_shift);

    tree.widgets[0].text_shift_on_press = false;
    let plan_disabled = plan::page(&tree, PageRef(0), false, 1., (&[r0], &[])).unwrap();
    assert!(!plan_disabled.widgets[0].text_shift);
}

#[test]
#[ignore = "MORF2-GAP(render): dimmed bipolar bar alpha-blends to [85,31,46,255] outside expected sRGB range"]
fn kontakt_table_honors_steps_shown_bipolar_colors_hide_bg_and_picture() {
    let mut tree = Interface {
        table_style: model::TableStyle::KONTAKT,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 40.,
            height: 20.,
        },
        background: model::Background {
            color: Some(Rgba::rgb(0x10_2030)),
            ..model::Background::default()
        },
        ..Page::default()
    });
    // 4-column bipolar table with steps_shown = 2: col 0 (+100) fills left half
    // above center, col 1 (-100) fills right half below center; cols 2..4 hidden.
    let mut table = Widget::new(
        "%t",
        PageRef(0),
        Rect::new(0, 0, 40, 20),
        Kind::Table {
            columns: 4,
            range: Range {
                min: -100.,
                max: 100.,
                default: 0.,
                step: Some(1.),
            },
            bipolar: true,
            cells: vec![100., -100., 100., 100.],
            steps_shown: Some(2),
        },
    );
    table.value = Some(model::Value::Integers(vec![100, -100, 100, 100]));
    table.colors.bar = Some(Rgba::rgb(0xFF_0000));
    table.colors.zero_line = Some(Rgba::rgb(0x00_FF00));
    table.hide.background = true;
    tree.widgets.push(table);

    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 40, 20);
    let at = |x: usize, y: usize| px.get(y * 40 + x).copied();

    // HIDE_PART_BG drops the frame and field: a column's empty part is the
    // bar colour at a quarter alpha over the page (the reference 8.13,
    // tools/ksp-ui tables page), and the gap after a column is the page.
    let dim = |p: Option<[u8; 4]>| {
        p.is_some_and(|[r, g, b, _]| {
            (70..=80).contains(&r) && (20..=28).contains(&g) && (32..=40).contains(&b)
        })
    };
    assert_eq!(at(5, 3), Some([0xFF, 0, 0, 255]), "col 0 positive bar");
    assert!(dim(at(5, 16)), "col 0 lower is dimmed bar: {:?}", at(5, 16));
    assert!(dim(at(25, 3)), "col 1 upper is dimmed bar: {:?}", at(25, 3));
    assert_eq!(at(25, 16), Some([0xFF, 0, 0, 255]), "col 1 negative bar");
    assert_eq!(at(19, 5), Some([0x10, 0x20, 0x30, 255]), "gap shows page");
    assert_eq!(at(19, 10), Some([0, 0xFF, 0, 255]), "bipolar zero line");

    // Adding a custom background picture draws both picture AND bars on top.
    tree.assets.push(Asset {
        path: "tbl.png".into(),
        kind: AssetKind::Image(ImageMeta {
            frames: 1,
            size: Some(Size {
                width: 40.,
                height: 20.,
            }),
            ..ImageMeta::default()
        }),
    });
    tree.widgets[0]
        .images
        .push(ImageUse::new(AssetRef(0), Role::Background));
    let blue = png(40, 20, [0, 0, 255, 255].repeat(40 * 20).as_slice());
    let mut pictures = Pictures::new(Box::new(move |p| (p == "tbl.png").then(|| blue.clone())));
    let mut ui = crate::ui();
    settle(&mut ui, &tree, &mut pictures, 1.);
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 40, 20);
    let at = |x: usize, y: usize| px.get(y * 40 + x).copied();
    assert_eq!(at(5, 3), Some([0xFF, 0, 0, 255]), "bar draws over picture");
    assert!(
        at(5, 16).is_some_and(|[r, _, b, _]| r > 50 && b > 150),
        "picture shows behind the dimmed column: {:?}",
        at(5, 16)
    );
}

#[test]
fn stock_menu_respects_menu_arrow_flag() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 40.,
            height: 20.,
        },
        ..Page::default()
    });
    let mut menu = Widget::new(
        "$m",
        PageRef(0),
        Rect::new(0, 0, 40, 20),
        Kind::Menu { items: Vec::new() },
    );
    menu.menu_arrow = false;
    tree.widgets.push(menu);

    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let without_arrow = paint(&mut ui, el, 40, 20);

    tree.widgets[0].menu_arrow = true;
    let (el, built) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    assert_eq!(built, 1, "menu_arrow change invalidates memo");
    let with_arrow = paint(&mut ui, el, 40, 20);
    assert_ne!(without_arrow, with_arrow, "arrow renders only when enabled");
}

#[test]
fn style_font_and_value_y_invalidate_memo_and_table_columns_align_to_steps_shown() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 80.,
            height: 40.,
        },
        background: model::Background {
            color: Some(Rgba::rgb(0x10_2030)),
            ..model::Background::default()
        },
        ..Page::default()
    });
    tree.styles.push(model::TextStyle {
        font: model::Font::Stock(1),
        size: Some(12.),
        color: Rgba::rgb(0xFF_FFFF),
        align: model::Align::Center,
        ..model::TextStyle::default()
    });
    let mut label = Widget::new("$l", PageRef(0), Rect::new(0, 0, 40, 20), Kind::Label);
    label.text = "HI".into();
    label.style = Some(model::StyleRef(0));
    tree.widgets.push(label);

    let mut field = Widget::new(
        "$v",
        PageRef(0),
        Rect::new(40, 0, 40, 20),
        Kind::ValueEdit {
            range: Range {
                min: 0.,
                max: 100.,
                default: 50.,
                step: Some(1.),
            },
            display: model::Display::default(),
            arrows: false,
        },
    );
    field.value = Some(model::Value::Integer(50));
    field.value_y = Some(1);
    tree.widgets.push(field);

    // 4-column table with only 2 stored values and steps_shown = 8 (clamped to 4):
    // bars must occupy only the left half, leaving columns 2..4 empty.
    let mut tbl = Widget::new(
        "%t",
        PageRef(0),
        Rect::new(0, 20, 40, 20),
        Kind::Table {
            columns: 4,
            range: Range {
                min: 0.,
                max: 100.,
                default: 0.,
                step: Some(1.),
            },
            bipolar: false,
            cells: vec![100., 100.],
            steps_shown: Some(8),
        },
    );
    tbl.hide.background = true;
    tbl.colors.bar = Some(Rgba::rgb(0x00_FF00));
    tbl.value = Some(model::Value::Integers(vec![100, 100]));
    tree.widgets.push(tbl);

    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 80, 40);
    let at = |x: usize, y: usize| px.get(y * 80 + x).copied();
    assert_eq!(
        at(5, 30),
        Some([0, 0xFF, 0, 255]),
        "col 0 draws in first quarter"
    );
    assert_eq!(
        at(15, 30),
        Some([0, 0xFF, 0, 255]),
        "col 1 draws in second quarter"
    );
    // An empty column keeps only its dimmed cell (a quarter of the bar
    // colour over the page).
    assert!(
        at(25, 30).is_some_and(|[r, g, _, _]| r < 0x20 && (0x50..0x80).contains(&g)),
        "col 2 stays empty rather than stretching 2 bars across 4 columns: {:?}",
        at(25, 30)
    );

    // Changing only `style.font` (keeping StyleRef(0) and color/align/size identical)
    // must invalidate the label's memo.
    tree.styles[0].font = model::Font::Stock(12);
    let (_, built) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    assert_eq!(built, 1, "style.font change invalidates memo");

    // Changing `value_y` on the ValueEdit must invalidate and move the painted pixels.
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let before = paint(&mut ui, el, 80, 40);
    tree.widgets[1].value_y = Some(6);
    let (el, built) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    assert_eq!(built, 1, "value_y change invalidates memo");
    let after = paint(&mut ui, el, 80, 40);
    assert_ne!(before, after, "value_y changes painted pixels");
}

/// A slider drawn with a filmstrip of square frames is a knob to its user
/// (Areia): KONTRA draws a dial. A long, thin strip stays a fader.
#[test]
fn kontra_draws_a_slider_with_a_rotary_strip_as_a_dial() {
    let (mut tree, ..) = tree();
    tree.widgets[0].kind = Kind::Slider {
        range: Range::default(),
        orientation: model::Orientation::Vertical,
    };
    let look = |tree: &Interface, bare| {
        let w = &tree.widgets[0];
        stock::Look::of(tree, w, 0.5, bare, false)
    };
    assert!(stock::rotary(&tree, &tree.widgets[0]), "4 by 4 frames");
    assert!(matches!(
        look(&tree, true),
        Some(stock::Look::Dial { turn: 500 })
    ));
    assert!(look(&tree, false).is_none(), "Original draws its strip");
    if let model::AssetKind::Image(m) = &mut tree.assets[1].kind {
        m.size = Some(Size {
            width: 4.,
            height: 40.,
        });
    }
    assert!(!stock::rotary(&tree, &tree.widgets[0]), "a fader's strip");
    assert!(look(&tree, true).is_none());
    if let model::AssetKind::Image(m) = &mut tree.assets[1].kind {
        (m.frames, m.size) = (
            1,
            Some(Size {
                width: 51.,
                height: 50.,
            }),
        );
    }
    assert!(
        stock::rotary(&tree, &tree.widgets[0]),
        "a one-frame ring is a knob too"
    );
}

/// A picture the script turns with a control's value (Widget::shows) is
/// that control's own graphic: KONTRA leaves it out, Original draws it.
#[test]
fn kontra_leaves_out_a_picture_that_shows_a_controls_value() {
    let (mut tree, ..) = tree();
    let mut cylinder = tree.widgets[0].clone();
    cylinder.kind = Kind::Label;
    cylinder.images[0].role = Role::Background;
    cylinder.shows = Some(model::WidgetRef(0));
    tree.widgets.push(cylinder);
    let drawn = |tree: &Interface, bare| {
        let page = plan::page(tree, PageRef(0), bare, 1., (&[], &[])).unwrap();
        page.widgets.iter().map(|w| w.index.0).collect::<Vec<_>>()
    };
    assert_eq!(drawn(&tree, false), [0, 1]);
    assert_eq!(drawn(&tree, true), [0]);
    tree.widgets[0].hidden = true;
    assert_eq!(
        drawn(&tree, true),
        [1],
        "with its control hidden, it shows the value"
    );
}

/// A picture KONTRA leaves out that spelled a menu's chosen item (a macro's
/// name) keeps that word in its place: nothing the Original says is lost.
#[test]
fn kontra_writes_the_word_a_left_out_picture_spelled() {
    let (mut tree, ..) = tree();
    let mut name = Widget::new(
        "$name",
        PageRef(0),
        Rect::new(0, 0, 1, 1),
        Kind::Menu {
            items: vec![model::MenuItem {
                text: "Rhythm".into(),
                value: 0,
                visible: true,
            }],
        },
    );
    name.hidden = true;
    tree.widgets.push(name);
    let mut word = tree.widgets[0].clone();
    word.kind = Kind::Label;
    word.images[0].role = Role::Background;
    word.shows = Some(model::WidgetRef(0));
    word.spells = Some(model::WidgetRef(1));
    tree.widgets.push(word);
    let page = plan::page(&tree, PageRef(0), true, 1., (&[], &[])).unwrap();
    let w = page.widgets.iter().find(|w| w.index.0 == 2).expect("kept");
    assert_eq!(w.words, "Rhythm");
    assert!(w.picture.is_none(), "its picture is still left out");
    let page = plan::page(&tree, PageRef(0), false, 1., (&[], &[])).unwrap();
    let w = page.widgets.iter().find(|w| w.index.0 == 2).expect("drawn");
    assert!(
        w.words.is_empty() && w.picture.is_some(),
        "Original draws the picture"
    );
}

/// Kontakt paints a label under a slider in the same layer (type rank), so
/// a label behind a knob's picture shows through its clear middle (Analog
/// Strings' "volume"). KONTRA's dial takes the slider's place in that order
/// and paints no face: the label still shows through.
#[test]
fn kontra_dial_leaves_what_paints_under_it_visible() {
    let (mut tree, wall, knob) = tree();
    tree.widgets[0].kind = Kind::Slider {
        range: Range::default(),
        orientation: model::Orientation::Vertical,
    };
    tree.widgets[0].rect = Rect::new(0, 0, 10, 10);
    // Declared after the slider, still painted before it.
    let mut under = Widget::new("$label", PageRef(0), Rect::new(0, 0, 10, 10), Kind::Label);
    under
        .images
        .push(ImageUse::new(AssetRef(0), Role::Background));
    tree.widgets.push(under);
    tree.z_order = model::ZOrder::Global; // KSP's
    assert_eq!(
        tree.draw_order(PageRef(0)),
        [model::WidgetRef(1), model::WidgetRef(0)]
    );
    tree.pages[0].background.image = None;
    let mut ui = crate::ui();
    let mut pictures = pictures(wall, knob);
    settle(&mut ui, &tree, &mut pictures, 1.);
    let kontra = Presentation::Kontra;
    let (el, _) = page_as(
        &mut ui,
        0,
        &tree,
        PageRef(0),
        &mut pictures,
        (1., &[]),
        kontra,
    );
    let px = paint(&mut ui, el, 20, 10);
    let at = |x: usize, y: usize| px.get(y * 20 + x).copied();
    assert_eq!(
        at(5, 6),
        Some([0, 255, 0, 255]),
        "the label, through the dial"
    );
    assert!(
        (0..10).any(|x| at(x, 5).is_some_and(|p| p != [0, 255, 0, 255])),
        "the dial's ring"
    );
}

/// KONTRA's fader thumb is an outline, so a label painted under the
/// control (Analog Strings' "tune") stays readable through it.
#[test]
#[ignore = "MORF2-GAP(kit): fader thumb fill composites [237,159,159,255] over background instead of leaving [255,0,0,255] visible"]
fn kontra_fader_thumb_leaves_what_paints_under_it_visible() {
    let (mut tree, wall, knob) = tree();
    tree.widgets[0].kind = Kind::Slider {
        range: Range::default(),
        orientation: model::Orientation::Horizontal,
    };
    tree.widgets[0].rect = Rect::new(0, 0, 20, 10);
    tree.widgets[0].value = Some(model::Value::Integer(0));
    if let model::AssetKind::Image(m) = &mut tree.assets[1].kind {
        m.size = Some(Size {
            width: 20.,
            height: 4.,
        });
    }
    let mut under = Widget::new("$label", PageRef(0), Rect::new(0, 0, 20, 10), Kind::Label);
    under
        .images
        .push(ImageUse::new(AssetRef(0), Role::Background));
    tree.widgets.push(under);
    tree.z_order = model::ZOrder::Global;
    tree.pages[0].background.image = None;
    let mut ui = crate::ui();
    let mut pictures = pictures(wall, knob);
    settle(&mut ui, &tree, &mut pictures, 1.);
    let kontra = Presentation::Kontra;
    let (el, _) = page_as(
        &mut ui,
        0,
        &tree,
        PageRef(0),
        &mut pictures,
        (1., &[]),
        kontra,
    );
    let px = paint(&mut ui, el, 20, 10);
    // The thumb sits at the left (value 0), 6 by 8 from y 1; its middle,
    // above the track, is the label's red row.
    assert_eq!(px.get(2 * 20 + 3).copied(), Some([255, 0, 0, 255]));
    assert!(
        (0..6).any(|x| px.get(20 + x).is_some_and(|p| *p != [255, 0, 0, 255])),
        "the thumb's outline"
    );
}

/// A button's and a menu's words follow TEXT_ALIGNMENT (the reference 8.13,
/// tools/ksp-ui fields page): left, centre and right start further right in turn.
#[test]
fn stock_button_and_menu_words_follow_their_text_alignment() {
    let first_ink = |kind: Kind, align: model::Align| {
        let mut tree = Interface {
            stock_skin: model::StockSkin::Kontakt,
            ..Interface::default()
        };
        tree.pages.push(Page {
            size: Size {
                width: 120.,
                height: 20.,
            },
            background: model::Background {
                color: Some(Rgba::rgb(0)),
                ..Default::default()
            },
            ..Page::default()
        });
        tree.styles.push(model::TextStyle {
            font: model::Font::Stock(0),
            color: Rgba::rgb(0xff_ffff),
            align,
            ..model::TextStyle::default()
        });
        let mut w = Widget::new("$w", PageRef(0), Rect::new(0, 0, 120, 20), kind);
        w.text = "Lowpass".into();
        w.value = Some(model::Value::Integer(0));
        w.style = Some(model::StyleRef(0));
        w.hide.background = true;
        w.menu_arrow = false;
        tree.widgets.push(w);
        let mut ui = crate::ui();
        let mut pictures = Pictures::new(Box::new(|_| None));
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
        let px = paint(&mut ui, el, 120, 20);
        (0..120)
            .find(|&x| (0..20).any(|y| px.get(y * 120 + x).is_some_and(|p| p[0] > 128)))
            .unwrap_or(usize::MAX)
    };
    let item = || model::MenuItem {
        text: "Lowpass".into(),
        value: 0,
        visible: true,
    };
    for kind in [
        Kind::Button { momentary: false },
        Kind::Menu {
            items: vec![item()],
        },
    ] {
        let [l, c, r] = [
            model::Align::Left,
            model::Align::Center,
            model::Align::Right,
        ]
        .map(|a| first_ink(kind.clone(), a));
        assert!(l < c && c < r && r < 120, "{kind:?}: {l} {c} {r}");
    }
}

/// A script label's face is black at half alpha over the page (the reference
/// 8.13, tools/ksp-ui text page): #777671 on the default page, dark red on red.
#[test]
#[ignore = "MORF2-GAP(render): label face alpha darkening composites to [186,34,21] instead of r in 120..=132"]
fn a_label_face_darkens_what_lies_under_it() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 40.,
            height: 20.,
        },
        background: model::Background {
            color: Some(Rgba::rgb(0xff_3322)),
            ..Default::default()
        },
        ..Page::default()
    });
    let mut label = Widget::new("$l", PageRef(0), Rect::new(0, 0, 40, 20), Kind::Label);
    label.source_id = Some(1);
    tree.widgets.push(label);
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 40, 20);
    let [r, g, b, _] = px.get(10 * 40 + 20).copied().unwrap_or_default();
    assert!((120..=132).contains(&r) && g < 32 && b < 24, "{r} {g} {b}");
}

/// A button's words in a chosen font with no pixel atlas draw as a label's
/// in that font (the reference 8.13, tools/ksp-ui fields page).
#[test]
fn a_chosen_font_draws_a_buttons_words_as_a_labels() {
    let ink = |kind: Kind| {
        let mut tree = Interface {
            stock_skin: model::StockSkin::Kontakt,
            ..Interface::default()
        };
        tree.pages.push(Page {
            size: Size {
                width: 72.,
                height: 20.,
            },
            background: model::Background {
                color: Some(Rgba::rgb(0)),
                ..Default::default()
            },
            ..Page::default()
        });
        tree.styles.push(model::TextStyle {
            font: model::Font::Stock(1),
            size: Some(12.6),
            weight: Some(700.),
            color: Rgba::rgb(0xff_ffff),
            align: model::Align::Left,
            ..model::TextStyle::default()
        });
        let mut w = Widget::new("$w", PageRef(0), Rect::new(0, 0, 72, 20), kind);
        w.text = "Lowpass 4".into();
        w.style = Some(model::StyleRef(0));
        w.hide.background = true;
        tree.widgets.push(w);
        let mut ui = crate::ui();
        let mut pictures = Pictures::new(Box::new(|_| None));
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
        // Where the white words sit: a button's grey body (kept under
        // $HIDE_PART_BG) only changes how their edges blend.
        let lit: Vec<(usize, usize)> = (paint(&mut ui, el, 72, 20).iter().enumerate())
            .filter(|(_, p)| p[0] > 240)
            .map(|(i, _)| (i % 72, i / 72))
            .collect();
        let xs = lit.iter().map(|p| p.0);
        let ys = lit.iter().map(|p| p.1);
        (xs.clone().min(), xs.max(), ys.clone().min(), ys.max())
    };
    let label = ink(Kind::Label);
    assert!(label.0.is_some());
    assert_eq!(ink(Kind::Button { momentary: false }), label);
}

/// A stock button keeps its body under $HIDE_PART_BG and its words under
/// $HIDE_PART_TITLE (the reference 8.13, tools/ksp-ui layers page button pb
/// and geometry page switches s1 and s2).
#[test]
fn a_stock_button_keeps_its_body_and_words_under_hide_parts() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 60.,
            height: 20.,
        },
        background: model::Background {
            color: Some(Rgba::rgb(0)),
            ..Default::default()
        },
        ..Page::default()
    });
    let mut b = Widget::new(
        "$b",
        PageRef(0),
        Rect::new(0, 0, 60, 20),
        Kind::Button { momentary: false },
    );
    b.text = "pb".into();
    b.hide.background = true;
    b.hide.title = true;
    tree.widgets.push(b);
    let mut ui = crate::ui();
    let mut pictures = Pictures::new(Box::new(|_| None));
    let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pictures, (1., &[]));
    let px = paint(&mut ui, el, 60, 20);
    assert_eq!(px.get(10 * 60 + 50).map(|p| p[0]), Some(0x5f), "the body");
    assert!(px.iter().any(|p| p[0] > 200), "the words");
}

/// TEXTPOS_Y moves a stock menu's or button's words down by its value and a
/// value edit's by half, rounded up; unset and negative count as 0 (the
/// reference 8.13, tools/ksp-ui textpos page).
#[test]
fn stock_words_drop_by_textpos_y_never_above_their_place() {
    let drops: Vec<_> = [None, Some(0), Some(-4), Some(3), Some(6), Some(10)]
        .into_iter()
        .map(|y| (stock::text_drop(y), stock::half_drop(y)))
        .collect();
    assert_eq!(
        drops,
        [(0., 0.), (0., 0.), (0., 0.), (3., 2.), (6., 3.), (10., 5.)]
    );
}

/// A snapshot swap within the instrument hands the face a new copy of its
/// tree: nothing decodes again, and only the widgets whose script values
/// changed build. A second face of the same library (another preset, the
/// editor reopened) decodes nothing either, and a page hidden for a while
/// (another tab) comes back without building, input meanwhile or not.
#[test]
fn a_snapshot_swap_decodes_nothing_and_builds_only_what_changed() {
    let _decode_lock = lock_decodes();
    let (tree, wall, knob) = tree();
    let mut ui = crate::ui();
    let mut store = pictures(wall.clone(), knob.clone());
    settle(&mut ui, &tree, &mut store, 1.);
    let decodes = kontra_ui_pictures::decodes();

    // The same snapshot again: a fresh copy, nothing changed.
    let same = tree.clone();
    assert_eq!(settle(&mut ui, &same, &mut store, 1.), 0);
    assert_eq!(kontra_ui_pictures::decodes(), decodes);

    // A face made anew over the same files decodes nothing; its first
    // frame, before the worker answers, builds the widgets without art.
    let mut again = pictures(wall, knob);
    settle(&mut ui, &same, &mut again, 1.);
    assert_eq!(
        kontra_ui_pictures::decodes(),
        decodes,
        "decoded once per process"
    );

    // The page leaves the frame (another tab) while input arrives, and
    // comes back.
    for buttons in [
        morf::prelude::Buttons::PRIMARY,
        morf::prelude::Buttons::default(),
    ] {
        let input = Input {
            pointer: morf::prelude::PointerInput {
                pos: Some(Vec2::new(1., 1.)),
                down: buttons,
                ..Default::default()
            },
            ..Default::default()
        };
        let other = block(40., 20.);
        assert!(
            ui.frame(other, Some(ViewSize::new(40., 20.)), input, 1. / 60.)
                .is_ok()
        );
    }
    assert_eq!(
        settle(&mut ui, &same, &mut again, 1.),
        0,
        "kept while hidden"
    );

    // A snapshot whose script set the knob elsewhere builds the knob only.
    let mut moved = same.clone();
    if let Some(w) = moved.widgets.first_mut() {
        w.value = Some(model::Value::Integer(0));
    }
    // Its old frame stands in until the new one decodes; then it builds.
    assert_eq!(settle(&mut ui, &moved, &mut again, 1.), 1);
}

#[test]
fn negative_y_wallpaper_reuses_cached_crop_and_zero_new_images_after_frame_one() {
    let _decode_lock = lock_decodes();
    let (mut tree, _, knob) = tree();
    // Large enough wallpaper with negative y (offset_y = 64 on a 256px-tall wall)
    // to exercise the top-crop path (Una Corda / ANALOG STRINGS / Dolce / Barbarian Brass).
    let wall_w = 128u32;
    let wall_h = 256u32;
    let wall_rgba = [32u8, 64, 96, 255].repeat((wall_w * wall_h) as usize);
    let wall_png = png(wall_w, wall_h, &wall_rgba);
    tree.assets[0].kind = AssetKind::Image(ImageMeta {
        size: Some(Size {
            width: f64::from(wall_w),
            height: f64::from(wall_h),
        }),
        frames: 1,
        ..ImageMeta::default()
    });
    tree.pages[0].size = Size {
        width: f64::from(wall_w),
        height: 192.0,
    };
    tree.pages[0].background.offset_y = 64;

    let mut ui = crate::ui();
    let mut store = pictures(wall_png, knob);
    settle(&mut ui, &tree, &mut store, 1.);

    let collect_image_ids = |scene: &morf::ResolvedScene| -> Vec<u64> {
        let mut ids = Vec::new();
        for cmd in &scene.commands {
            match cmd {
                morf::PaintCmd::Image { image, .. } => ids.push(image.texels().id()),
                morf::PaintCmd::Draw(morf::raw::Draw::Image { image, .. }) => {
                    ids.push(image.texels().id())
                }
                morf::PaintCmd::Draws { draws, .. } => {
                    for d in draws.iter() {
                        if let morf::raw::Draw::Image { image, .. } = d {
                            ids.push(image.texels().id());
                        }
                    }
                }
                _ => {}
            }
        }
        ids
    };

    // Frame 1 establishes the steady-state image IDs.
    let (el1, _) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
    let f1 = ui
        .frame(
            el1,
            Some(ViewSize::new(128.0, 192.0)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame 1");
    let baseline_ids = collect_image_ids(f1.scene);
    assert!(
        !baseline_ids.is_empty(),
        "negative-y wallpaper must emit at least one image command"
    );

    // Frames 2..=11 must produce 0 new morf::Image / Texels::id allocations and run fast.
    let start = std::time::Instant::now();
    for i in 0..10 {
        let (el, built) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
        assert_eq!(built, 0, "frame {i}: widgets must stay memoized");
        let frame = ui
            .frame(
                el,
                Some(ViewSize::new(128.0, 192.0)),
                Input::default(),
                1. / 60.,
            )
            .expect("steady frame");
        let ids = collect_image_ids(frame.scene);
        assert_eq!(
            ids, baseline_ids,
            "frame {i}: negative-y wallpaper must reuse the exact same Texels::id (0 new images)"
        );
    }
    let avg = start.elapsed() / 10;
    assert!(
        avg < std::time::Duration::from_millis(5),
        "10 steady negative-y wallpaper frames averaged {avg:?}/frame (must be < 5 ms)"
    );
}

/// Regression proof: `StockSkin::Minimal` (used by SFZ, DecentSampler, Ample,
/// Toontrack, and native `.kontra` instruments) must emit visible vector control
/// bodies in default `Presentation::Original` for Knob, Slider, Button, Switch,
/// ValueEdit, Label, and Menu — without distorting Knob bounds to Kontakt's 87×40
/// or fetching Kontakt `@stock/*` bitmaps.
#[test]
fn stock_skin_minimal_emits_visible_bodies_for_all_core_controls() {
    let mut tree = Interface {
        source: model::Source::Generated,
        performance: true,
        stock_skin: model::StockSkin::Minimal,
        pages: vec![Page {
            name: "Minimal".into(),
            size: Size {
                width: 600.0,
                height: 240.0,
            },
            ..Default::default()
        }],
        ..Interface::default()
    };

    let mut knob = Widget::new(
        "cutoff",
        PageRef(0),
        Rect::new(16, 16, 64, 80),
        Kind::Knob {
            range: model::Range {
                min: 0.0,
                max: 1.0,
                default: 0.5,
                step: None,
            },
            display: model::Display::default(),
        },
    );
    knob.text = "Cutoff".into();
    knob.value = Some(model::Value::Real(0.65));

    let mut slider = Widget::new(
        "level",
        PageRef(0),
        Rect::new(96, 16, 120, 24),
        Kind::Slider {
            range: model::Range {
                min: 0.0,
                max: 1.0,
                default: 0.5,
                step: None,
            },
            orientation: model::Orientation::Horizontal,
        },
    );
    slider.value = Some(model::Value::Real(0.5));

    let mut button = Widget::new(
        "bypass",
        PageRef(0),
        Rect::new(96, 52, 80, 28),
        Kind::Button { momentary: false },
    );
    button.text = "Bypass".into();
    button.value = Some(model::Value::Integer(1));

    let mut switch = Widget::new("mono", PageRef(0), Rect::new(186, 52, 80, 28), Kind::Switch);
    switch.text = "Mono".into();
    switch.value = Some(model::Value::Integer(0));

    let mut value_edit = Widget::new(
        "tune",
        PageRef(0),
        Rect::new(280, 16, 110, 26),
        Kind::ValueEdit {
            range: model::Range {
                min: -12.0,
                max: 12.0,
                default: 0.0,
                step: Some(1.0),
            },
            display: model::Display::default(),
            arrows: true,
        },
    );
    value_edit.text = "Tune".into();
    value_edit.value = Some(model::Value::Real(3.0));

    let mut label = Widget::new(
        "status",
        PageRef(0),
        Rect::new(280, 52, 110, 26),
        Kind::Label,
    );
    label.text = "Ready".into();
    label.colors.background = Some(model::Rgba::rgb(0x1F_232B));

    let mut menu = Widget::new(
        "mode",
        PageRef(0),
        Rect::new(404, 16, 120, 26),
        Kind::Menu {
            items: vec![model::MenuItem {
                text: "Poly".into(),
                value: 0,
                visible: true,
            }],
        },
    );
    menu.value = Some(model::Value::Integer(0));

    tree.widgets = vec![knob, slider, button, switch, value_edit, label, menu];
    assert_eq!(tree.validate(), Ok(()));

    // 1. Unit assertions on stock look resolution & sizing
    let knob_look = crate::stock::Look::of(&tree, &tree.widgets[0], 0.65, false, false)
        .expect("Minimal Knob must resolve to a stock Look");
    assert!(knob_look.is_minimal());
    assert_eq!(
        knob_look.size(64.0, 80.0, 1.0),
        (64.0, 80.0),
        "Minimal Knob must preserve its authored rect instead of Kontakt 87x40"
    );
    assert!(
        crate::stock::shows(&tree, &tree.widgets[1], false),
        "Minimal Slider must be drawn by stock::face"
    );
    assert!(
        crate::stock::Look::of(&tree, &tree.widgets[2], 1.0, false, false)
            .is_some_and(|l| l.is_minimal()),
        "Minimal Button must resolve to a minimal stock Look"
    );
    assert!(
        crate::stock::Look::of(&tree, &tree.widgets[3], 0.0, false, false)
            .is_some_and(|l| l.is_minimal()),
        "Minimal Switch must resolve to a minimal stock Look"
    );
    assert!(
        crate::stock::Look::of(&tree, &tree.widgets[4], 0.625, false, false)
            .is_some_and(|l| l.is_minimal()),
        "Minimal ValueEdit must resolve to a minimal stock Look"
    );
    assert!(
        crate::stock::label_face(&tree, &tree.widgets[5], (110.0, 26.0, 1.0)).is_some(),
        "Minimal Label with plate color must emit a visible label body"
    );
    assert!(
        crate::stock::Look::of(&tree, &tree.widgets[6], 0.0, false, false)
            .is_some_and(|l| l.is_minimal()),
        "Minimal Menu must resolve to a minimal stock Look"
    );

    // 2. Render proof: compare rendered scene command count against StockSkin::None.
    let render_commands = |skin: model::StockSkin| -> usize {
        let mut t = tree.clone();
        t.stock_skin = skin;
        let mut ui = crate::ui();
        let mut store = Pictures::new(Box::new(|_| None));
        let (el, built) = crate::page(&mut ui, 0, &t, PageRef(0), &mut store, (1.0, &[]));
        assert_eq!(built, t.widgets.len());
        let frame = ui
            .frame(
                el,
                Some(ViewSize::new(600.0, 240.0)),
                Input::default(),
                1. / 60.,
            )
            .expect("frame renders");
        frame.scene.commands.len()
    };

    let minimal_cmds = render_commands(model::StockSkin::Minimal);
    let none_cmds = render_commands(model::StockSkin::None);
    assert!(
        minimal_cmds >= none_cmds + 10,
        "StockSkin::Minimal must emit visible vector control bodies across all 7 controls \
         (minimal_cmds={minimal_cmds}, none_cmds={none_cmds})"
    );
}

#[test]
fn menu_with_hide_title_still_renders_selected_item_pixels() {
    let mut tree = Interface {
        text_policy: model::TextPolicy::FALCON_LUA,
        ..Interface::default()
    };
    tree.pages.push(model::Page {
        size: model::Size {
            width: 100.,
            height: 24.,
        },
        ..Default::default()
    });
    tree.styles.push(model::TextStyle {
        font: model::Font::Default,
        size: Some(11.),
        color: model::Rgba::rgb(0xFF_FFFF),
        align: model::Align::Center,
        ..model::TextStyle::default()
    });
    let mut menu = Widget::new(
        "HarmonizerScaleMenu",
        PageRef(0),
        Rect::new(0, 0, 100, 24),
        Kind::Menu {
            items: vec![model::MenuItem {
                text: "Chromatic".into(),
                value: 1,
                visible: true,
            }],
        },
    );
    menu.hide.title = true;
    menu.menu_arrow = false;
    menu.value = Some(model::Value::Integer(1));
    menu.style = Some(model::StyleRef(0));
    menu.colors.background = Some(model::Rgba::rgb(0x10_1010));
    tree.widgets.push(menu);

    let mut ui = crate::ui();
    let mut store = Pictures::new(Box::new(|_| None));
    let (el, _) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
    let frame = ui
        .frame(
            el.clone(),
            Some(ViewSize::new(100.0, 24.0)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame renders");
    let saw_item = frame.scene.commands.iter().any(|cmd| {
        matches!(
            cmd,
            morf::PaintCmd::Text { text, .. } if text.as_str() == "Chromatic"
        )
    });
    assert!(
        saw_item,
        "Menu with hide.title=true must still emit PaintCmd::Text for its selected item"
    );

    let pixels = paint(&mut ui, el, 100, 24);
    let bright_pixels = pixels
        .iter()
        .filter(|p| p[0] > 100 && p[1] > 100 && p[2] > 100)
        .count();
    assert!(
        bright_pixels > 20,
        "Menu selected item must paint visible text pixels (got {bright_pixels})"
    );
}

#[test]
fn readout_preserves_float_precision_for_non_integer_compact_value_edit() {
    let make_box = |step: Option<f64>, val: f64| {
        let mut w = Widget::new(
            "num",
            PageRef(0),
            Rect::new(0, 0, 40, 16),
            Kind::ValueEdit {
                range: model::Range {
                    min: 0.0,
                    max: 64.0,
                    default: val,
                    step,
                },
                display: model::Display {
                    ratio: 1.0,
                    unit: "Generic".into(),
                    format: model::ValueFormat::CompactTrimmed,
                },
                arrows: false,
            },
        );
        w.value = Some(model::Value::Real(val));
        w
    };

    assert_eq!(crate::readout(&make_box(None, 1.25)), "1.25");
    assert_eq!(crate::readout(&make_box(Some(1.0), 16.0)), "16");
}

#[test]
fn library_face_uses_noto_sans_and_condenses_tight_kontakt_labels_without_ellipsis() {
    let text_cmds = |tree: &Interface, w: f32, h: f32| -> Vec<(String, f32, Option<usize>, bool)> {
        let mut ui = crate::ui();
        let mut store = Pictures::new(Box::new(|_| None));
        let (el, _) = crate::page(&mut ui, 0, tree, PageRef(0), &mut store, (1.0, &[]));
        let frame = ui
            .frame(el, Some(ViewSize::new(w, h)), Input::default(), 1. / 60.)
            .expect("frame renders");
        frame
            .scene
            .commands
            .iter()
            .filter_map(|cmd| match cmd {
                morf::PaintCmd::Text {
                    text,
                    size_px,
                    max_lines,
                    axes,
                    ..
                } => Some((
                    text.as_str().to_owned(),
                    *size_px,
                    *max_lines,
                    axes.iter().any(|(tag, v)| tag == b"wdth" && *v < 99.0),
                )),
                _ => None,
            })
            .collect()
    };

    // 1. Conflux NUI "Velocity" tab label (`47.88×15`, 12px bold — exact Noto Sans
    //    `wght=700` HVAR advance width emitted by `face::nui::layout`): fits at full
    //    size in Noto Sans without stepping down.
    let mut conflux = Interface {
        text_policy: model::TextPolicy::KONTAKT,
        ..Interface::default()
    };
    conflux.pages.push(model::Page {
        size: model::Size {
            width: 60.,
            height: 20.,
        },
        ..Default::default()
    });
    conflux.styles.push(model::TextStyle {
        font: model::Font::Default,
        size: Some(12.0),
        weight: Some(700.0),
        inset: Some([0.0, 0.0]),
        color: model::Rgba::rgb(0xFF_FFFF),
        align: model::Align::Center,
    });
    let mut vel = Widget::new(
        "Velocity",
        PageRef(0),
        Rect {
            x: 0.0,
            y: 0.0,
            width: 47.88,
            height: 15.0,
        },
        Kind::Label,
    );
    vel.text = "Velocity".into();
    vel.style = Some(model::StyleRef(0));
    conflux.widgets.push(vel);
    let conflux_cmds = text_cmds(&conflux, 60.0, 20.0);
    assert_eq!(conflux_cmds.len(), 1);
    assert_eq!(conflux_cmds[0].0, "Velocity");
    assert!(
        (conflux_cmds[0].1 - 12.0).abs() < 0.05,
        "Conflux 'Velocity' must fit at full 12px in Noto Sans (got {:?})",
        conflux_cmds[0]
    );
    assert_eq!(conflux_cmds[0].2, None);

    // 2. Afflatus "Mono Spd" (`56×17`, Stock(23) bold 11.5px, Kontakt 7px insets):
    //    condenses via Noto Sans `wdth` axis instead of falling back to ellipsized
    //    `max_lines = Some(1)`.
    let mut afflatus = Interface {
        text_policy: model::TextPolicy::KONTAKT,
        ..Interface::default()
    };
    afflatus.pages.push(model::Page {
        size: model::Size {
            width: 60.,
            height: 20.,
        },
        ..Default::default()
    });
    afflatus.styles.push(model::TextStyle {
        font: model::Font::Stock(23),
        size: Some(11.5),
        weight: Some(600.0),
        inset: None,
        color: model::Rgba::rgb(0xFF_FFFF),
        align: model::Align::Left,
    });
    let mut mono = Widget::new(
        "$label_mono_speed",
        PageRef(0),
        Rect::new(0, 0, 56, 17),
        Kind::Label,
    );
    mono.text = "Mono Spd".into();
    mono.hide.background = true;
    mono.style = Some(model::StyleRef(0));
    afflatus.widgets.push(mono);
    let afflatus_cmds = text_cmds(&afflatus, 60.0, 20.0);
    assert_eq!(afflatus_cmds.len(), 1);
    assert_eq!(afflatus_cmds[0].0, "Mono Spd");
    assert_eq!(
        afflatus_cmds[0].2, None,
        "Afflatus 'Mono Spd' must fit without ellipsizing (got {:?})",
        afflatus_cmds[0]
    );
    assert!(
        afflatus_cmds[0].3,
        "Afflatus 'Mono Spd' should engage condensed wdth axis (got {:?})",
        afflatus_cmds[0]
    );
}

#[test]
fn uvi_numbox_vertically_centers_text_instead_of_pinning_to_top() {
    // Mirrors Augmented Orchestra `MasterPolyphony` (32×30) and `KeyboardRangeLow_1_1`
    // (24×9): `fits(steps)` must keep tight text height so `row.align(Align::Center)`
    // centers the text vertically instead of pinning it to the top of `line_h`.
    let mut tree = Interface {
        text_policy: model::TextPolicy::FALCON_LUA,
        ..Interface::default()
    };
    tree.pages.push(model::Page {
        size: model::Size {
            width: 80.,
            height: 40.,
        },
        ..Default::default()
    });
    tree.styles.push(model::TextStyle {
        font: model::Font::Default,
        size: Some(11.0),
        color: model::Rgba::rgb(0xFF_FFFF),
        align: model::Align::Center,
        ..model::TextStyle::default()
    });
    let mut tall = Widget::new(
        "MasterPolyphony",
        PageRef(0),
        Rect::new(0, 0, 32, 30),
        Kind::ValueEdit {
            range: model::Range {
                min: 1.0,
                max: 64.0,
                default: 16.0,
                step: Some(1.0),
            },
            display: model::Display {
                ratio: 1.0,
                unit: "Generic".into(),
                format: model::ValueFormat::CompactTrimmed,
            },
            arrows: false,
        },
    );
    tall.value = Some(model::Value::Real(16.0));
    tall.style = Some(model::StyleRef(0));
    tree.widgets.push(tall);

    let mut ui = crate::ui();
    let mut store = Pictures::new(Box::new(|_| None));
    let (el, _) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
    let frame = ui
        .frame(
            el,
            Some(ViewSize::new(80.0, 40.0)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame renders");
    let rect = frame
        .scene
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            morf::PaintCmd::Text { text, rect, .. } if text.as_str() == "16" => Some(*rect),
            _ => None,
        })
        .expect("NumBox '16' must emit PaintCmd::Text");
    let mid_y = rect.y + rect.h * 0.5;
    assert!(
        (mid_y - 15.0).abs() < 1.5,
        "30px NumBox text must center around y=15 (got rect={rect:?}, mid_y={mid_y})"
    );
}

#[test]
fn exact_mode_snaps_widget_draw_coordinates_to_physical_device_pixels() {
    assert_eq!(crate::snap_device(10.3, 1.0), 10.0);
    assert_eq!(crate::snap_device(10.3, 2.0), 10.5);
    assert_eq!(crate::snap_device(10.74, 2.0), 10.5);
    assert_eq!(crate::snap_device(10.76, 2.0), 11.0);

    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: Size {
            width: 100.,
            height: 40.,
        },
        ..Default::default()
    });
    tree.assets.push(Asset {
        path: "dot.png".into(),
        kind: AssetKind::Image(ImageMeta {
            frames: 1,
            size: Some(Size {
                width: 4.,
                height: 4.,
            }),
            ..ImageMeta::default()
        }),
    });
    let mut lbl = Widget::new(
        "$box",
        PageRef(0),
        Rect {
            x: 10.33,
            y: 5.17,
            width: 4.0,
            height: 4.0,
        },
        Kind::Label,
    );
    lbl.images.push(ImageUse::new(AssetRef(0), Role::Strip));
    tree.widgets.push(lbl);

    let file = png(4, 4, &[255u8; 4 * 4 * 4]);
    let mut ui = crate::ui();
    let mut store = Pictures::new(Box::new(move |p| (p == "dot.png").then(|| file.clone())));
    settle(&mut ui, &tree, &mut store, 1.0);
    let (el, _) = crate::page_as_flashed_exact(
        &mut ui,
        0,
        &tree,
        PageRef(0),
        &mut store,
        (1.0, &[]),
        Presentation::Original,
        None,
    );
    let frame = ui
        .frame(
            el,
            Some(ViewSize::new(100.0, 40.0)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame renders");
    // At default ui_scale=1.0, widget origin (10.33, 5.17) must snap to whole device pixels (10.0, 5.0).
    let img_rect = frame
        .scene
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            morf::PaintCmd::Image { rect, .. } => Some(*rect),
            _ => None,
        })
        .expect("pictured widget emits PaintCmd::Image");
    assert!(
        (img_rect.x - 10.0).abs() < 1e-3 && (img_rect.y - 5.0).abs() < 1e-3,
        "Exact mode must snap image placement to physical device pixels (got {img_rect:?})"
    );
}

#[test]
fn classic_kontakt_menu_keeps_long_caption_clear_of_right_arrow() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Kontakt,
        text_policy: model::TextPolicy::KONTAKT,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 200.,
            height: 30.,
        },
        ..Default::default()
    });
    tree.styles.push(model::TextStyle {
        font: model::Font::Stock(18),
        size: Some(10.9),
        weight: Some(600.0),
        color: Rgba::rgb(0xFF_FFFF),
        align: model::Align::Left,
        inset: None,
    });
    let mut menu = Widget::new(
        "$source1GroupSelection",
        PageRef(0),
        Rect::new(0, 0, 187, 19),
        Kind::Menu {
            items: vec![model::MenuItem {
                text: "Atmos - Alien Bubblescape".into(),
                value: 0,
                visible: true,
            }],
        },
    );
    menu.value = Some(model::Value::Integer(0));
    menu.style = Some(model::StyleRef(0));
    menu.menu_arrow = true;
    tree.widgets.push(menu);

    let mut ui = crate::ui();
    let mut store = Pictures::new(Box::new(|_| None));
    let (el, _) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
    let frame = ui
        .frame(
            el,
            Some(ViewSize::new(200.0, 30.0)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame renders");
    let text_rect = frame
        .scene
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            morf::PaintCmd::Text { text, rect, .. }
                if text.as_str() == "Atmos - Alien Bubblescape" =>
            {
                Some(*rect)
            }
            _ => None,
        })
        .expect("menu caption emits PaintCmd::Text");
    // Menu width is 187 and arrow box occupies the rightmost >= 19px (x >= 168).
    assert!(
        text_rect.x + text_rect.w <= 167.0,
        "menu caption must stay clear of right arrow (got rect={text_rect:?}, right={})",
        text_rect.x + text_rect.w
    );
}

#[test]
fn hidpi_pixel_font_upscale_uses_smooth_catmull_rom_instead_of_2x2_blocks() {
    // 3x3 single-pixel diagonal stroke upscaled 2x: nearest-neighbor / box area(2.0)
    // produces only {0, 255} alpha pixels, whereas Catmull-Rom produces smooth
    // intermediate anti-aliased edge coverage.
    let mut glyph_px = vec![0u8; 3 * 3 * 4];
    for i in 0..3 {
        let off = (i * 3 + i) * 4;
        glyph_px[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
    }
    let glyph = Arc::new(Image::rgba(3, 3, glyph_px).unwrap());
    let glyphs: kontra_ui_pictures::Glyphs = vec![glyph; 256].into();
    let style = model::TextStyle {
        align: model::Align::Left,
        color: Rgba::rgb(0xFF_FFFF),
        ..model::TextStyle::default()
    };
    let (img, _, _) = stock::rasterize_label_image(
        "A",
        &style,
        Some(0),
        (5.0, 5.0, 1.0, 2.0),
        (1.0, 0.0),
        (&glyphs, 3),
    )
    .expect("rasterizes at 2x");
    assert_eq!((img.width, img.height), (10, 10));
    let has_intermediate_alpha = img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[3] > 0 && p[3] < 255);
    assert!(
        has_intermediate_alpha,
        "2x pixel-font upscale should produce smooth Catmull-Rom anti-aliased edges rather than pure 2x2 binary blocks"
    );
}

#[test]
fn uvi_menu_keeps_full_centered_caption_without_kontakt_stock_font_leak() {
    use std::sync::atomic::{AtomicBool, Ordering};

    let leaked_kontakt_font = Arc::new(AtomicBool::new(false));
    let leak_flag = Arc::clone(&leaked_kontakt_font);

    let mut tree = Interface {
        stock_skin: model::StockSkin::None,
        text_policy: model::TextPolicy::FALCON_LUA,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 120.,
            height: 40.,
        },
        ..Default::default()
    });
    tree.styles.push(model::TextStyle {
        font: model::Font::Default,
        size: Some(11.0),
        weight: None,
        inset: None,
        color: Rgba::rgb(0xFF_FFFF),
        align: model::Align::Center,
    });
    let mut menu = Widget::new(
        "autoVibOn",
        PageRef(0),
        Rect::new(10, 10, 75, 21),
        Kind::Menu {
            items: vec![
                model::MenuItem {
                    text: "Auto Time".into(),
                    value: 1,
                    visible: true,
                },
                model::MenuItem {
                    text: "Manual".into(),
                    value: 2,
                    visible: true,
                },
            ],
        },
    );
    menu.value = Some(model::Value::Integer(1));
    menu.style = Some(model::StyleRef(0));
    menu.menu_arrow = true;
    menu.colors.arrow = Some(Rgba {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    });
    tree.widgets.push(menu);

    let mut ui = crate::ui();
    let mut store = Pictures::new(Box::new(move |path: &str| {
        if path == "@stock/stock-face" {
            leak_flag.store(true, Ordering::Relaxed);
        }
        None
    }));
    // Render at HiDPI 2x (`device = 2.0`), where PR #1350 previously leaked `@stock/stock-face`.
    let (el, _) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (2.0, &[]));
    let frame = ui
        .frame(
            el,
            Some(ViewSize::new(240.0, 80.0)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame renders");

    assert!(
        !leaked_kontakt_font.load(Ordering::Relaxed),
        "UVI (StockSkin::None) menus must never request Kontakt's @stock/stock-face"
    );
    let text_rect = frame
        .scene
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            morf::PaintCmd::Text { text, rect, .. } if text.as_str() == "Auto Time" => Some(*rect),
            _ => None,
        })
        .expect("UVI menu caption must emit PaintCmd::Text for 'Auto Time'");
    // At 2x scale, widget spans x=[20..170] (width=150, center=95). Text must be centered
    // across the full box (not pushed left by a phantom 46px arrow inset).
    let text_center = text_rect.x + text_rect.w * 0.5;
    assert!(
        (text_center - 95.0).abs() <= 6.0,
        "UVI 'Auto Time' must stay centered in its 75pt rect without phantom arrow inset (rect={text_rect:?}, center={text_center})"
    );
    assert!(
        text_rect.w >= 90.0,
        "UVI 'Auto Time' at 2x must not ellipsize to narrow 'Auto...' (rect={text_rect:?})"
    );
}

#[test]
fn widget_text_min_scale_propagates_to_narrow_uvi_menu_squash() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::None,
        text_policy: model::TextPolicy::FALCON_LUA,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 120.,
            height: 40.,
        },
        ..Default::default()
    });
    tree.styles.push(model::TextStyle {
        font: model::Font::Default,
        size: Some(12.0),
        weight: None,
        inset: None,
        color: Rgba::rgb(0xFF_FFFF),
        align: model::Align::Center,
    });
    let mut menu = Widget::new(
        "longMenu",
        PageRef(0),
        Rect::new(0, 0, 72, 20),
        Kind::Menu {
            items: vec![model::MenuItem {
                text: "Virtual Space Hall".into(),
                value: 1,
                visible: true,
            }],
        },
    );
    menu.value = Some(model::Value::Integer(1));
    menu.style = Some(model::StyleRef(0));
    menu.menu_arrow = false;
    menu.text_min_scale = Some(0.55);
    tree.widgets.push(menu);

    let mut ui = crate::ui();
    let mut store = Pictures::new(Box::new(|_| None));
    let (el, _) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
    let frame = ui
        .frame(
            el,
            Some(ViewSize::new(120.0, 40.0)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame renders");
    let wdth = frame
        .scene
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            morf::PaintCmd::Text { text, axes, .. } if text.as_str() == "Virtual Space Hall" => {
                axes.iter().find(|(tag, _)| tag == b"wdth").map(|(_, v)| *v)
            }
            _ => None,
        })
        .expect("narrow UVI menu must engage Noto Sans wdth condensing");
    assert!(
        (55.0..70.0).contains(&wdth),
        "menu with text_min_scale=0.55 must condense below default 70% floor (got wdth={wdth})"
    );
}

#[test]
fn stock_skin_minimal_uses_sharp_zero_radius_graphite_surfaces_and_panels() {
    let mut tree = Interface {
        source: model::Source::Generated,
        performance: true,
        stock_skin: model::StockSkin::Minimal,
        text_policy: model::TextPolicy::FALCON_LUA,
        pages: vec![Page {
            name: "Graphite".into(),
            size: Size {
                width: 320.0,
                height: 120.0,
            },
            ..Default::default()
        }],
        ..Interface::default()
    };
    let mut panel = Widget::new("card", PageRef(0), Rect::new(8, 8, 304, 104), Kind::Panel);
    panel.colors.background = Some(Rgba::rgb(0x26_2626));
    panel.colors.outline = Some(Rgba::rgb(0x2E_2E2E));

    let mut btn = Widget::new(
        "active_btn",
        PageRef(0),
        Rect::new(16, 16, 90, 28),
        Kind::Button { momentary: false },
    );
    btn.text = "Active".into();
    btn.value = Some(model::Value::Integer(1));

    let mut menu = Widget::new(
        "mode_menu",
        PageRef(0),
        Rect::new(116, 16, 110, 28),
        Kind::Menu {
            items: vec![model::MenuItem {
                text: "Poly".into(),
                value: 0,
                visible: true,
            }],
        },
    );
    menu.value = Some(model::Value::Integer(0));

    let meter = Widget::new(
        "lvl_meter",
        PageRef(0),
        Rect::new(240, 16, 12, 80),
        Kind::LevelMeter {
            orientation: model::Orientation::Vertical,
            channel: Some(0),
            bus: None,
        },
    );

    tree.widgets = vec![panel, btn, menu, meter];
    assert_eq!(tree.validate(), Ok(()));
    assert!(
        crate::stock::label_face(&tree, &tree.widgets[0], (304.0, 104.0, 1.0)).is_some(),
        "StockSkin::Minimal Panel with graphite colors must render a visible plate"
    );

    let mut ui = crate::ui();
    let mut store = Pictures::new(Box::new(|_| None));
    let (el, _) = crate::page(
        &mut ui,
        0,
        &tree,
        PageRef(0),
        &mut store,
        (
            1.0,
            &[[Shown {
                level: 0.5,
                ..Shown::default()
            }; 2]],
        ),
    );
    let frame = ui
        .frame(
            el,
            Some(ViewSize::new(320.0, 120.0)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame renders");

    let rounded_quads: Vec<_> = frame
        .scene
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            morf::PaintCmd::Quad { radius, .. } if radius.iter().any(|&r| r > 0.0) => Some(*radius),
            _ => None,
        })
        .collect();
    assert!(
        rounded_quads.is_empty(),
        "StockSkin::Minimal panels, buttons, menus, and meters must use sharp 0px corners (got radii={rounded_quads:?})"
    );
}

#[test]
fn narrow_kontakt_stock_face_label_scales_continuously_without_overflow() {
    let mut tree = Interface {
        stock_skin: model::StockSkin::Classic,
        text_policy: model::TextPolicy::KONTAKT,
        ..Interface::default()
    };
    tree.pages.push(Page {
        size: Size {
            width: 80.,
            height: 40.,
        },
        ..Default::default()
    });
    tree.styles.push(model::TextStyle {
        font: model::Font::Stock(23),
        size: Some(11.5),
        weight: Some(600.0),
        inset: None,
        color: Rgba::rgb(0xFF_FFFF),
        align: model::Align::Center,
    });
    // Narrow 44pt centered label (30pt room after 7+7 Kontakt insets) holding "volume":
    // stock-face.ttf (10.0px ppem) would otherwise overflow or coarsely jump.
    let mut lbl = Widget::new(
        "volume_lbl",
        PageRef(0),
        Rect::new(0, 0, 44, 24),
        Kind::Label,
    );
    lbl.text = "volume".into();
    lbl.hide.background = true;
    lbl.style = Some(model::StyleRef(0));
    tree.widgets.push(lbl);

    let mut ui = crate::ui();
    let mut store = Pictures::new(Box::new(|_| None));
    let (el, _) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (2.0, &[]));
    let frame = ui
        .frame(
            el,
            Some(ViewSize::new(160.0, 80.0)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame renders");
    let text_rect = frame
        .scene
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            morf::PaintCmd::Text { text, rect, .. } if text.as_str() == "volume" => Some(*rect),
            _ => None,
        })
        .expect("label emits PaintCmd::Text");
    // At 2x scale, 44pt widget spans x=[0..88]; text must remain cleanly inside the ring bounds.
    assert!(
        text_rect.x >= 10.0 && text_rect.x + text_rect.w <= 78.0,
        "narrow centered Kontakt label must stay clear of outer ring (rect={text_rect:?})"
    );
}

#[test]
fn kontakt_inset_switch_bottom_and_right_border_rows_render_unclipped() {
    // 26×13 switch picture with bright 1px border around all 4 edges (like Areia's `^|v` switch)
    // and an 11×11 toggle picture with bright 1px border (like Areia's `[o]` Sordino/Niente).
    let bordered_png = |w: u32, h: u32, border: [u8; 4]| {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let on_edge = x == 0 || y == 0 || x + 1 == w || y + 1 == h;
                rgba.extend_from_slice(if on_edge { &border } else { &[20, 20, 20, 255] });
            }
        }
        png(w, h, &rgba)
    };
    let sw_bytes = bordered_png(26, 13, [240, 210, 80, 255]);
    let tg_bytes = bordered_png(11, 11, [120, 220, 250, 255]);

    let mut tree = Interface::default();
    tree.pages.push(Page {
        size: Size {
            width: 80.,
            height: 30.,
        },
        ..Default::default()
    });
    tree.assets.push(Asset {
        path: "sw.png".into(),
        kind: AssetKind::Image(ImageMeta {
            size: Some(Size {
                width: 26.,
                height: 13.,
            }),
            frames: 1,
            stretch: [false, false],
            ..Default::default()
        }),
    });
    tree.assets.push(Asset {
        path: "tg.png".into(),
        kind: AssetKind::Image(ImageMeta {
            size: Some(Size {
                width: 11.,
                height: 11.,
            }),
            frames: 1,
            stretch: [false, false],
            ..Default::default()
        }),
    });

    // Resolved widget rects after `layout::resolve` accounts for `inset = [1.0, 1.0]`:
    // 26×13 -> 27×14 at (4, 4), and 11×11 -> 12×12 at (40, 4).
    let mut sw = Widget::new(
        "$switch_neighbor_borrow_mode",
        PageRef(0),
        Rect::new(4, 4, 27, 14),
        Kind::Switch,
    );
    let mut sw_use = ImageUse::new(AssetRef(0), Role::Background);
    sw_use.inset = [1.0, 1.0];
    sw.images.push(sw_use);

    let mut tg = Widget::new(
        "$switch_sordino",
        PageRef(0),
        Rect::new(40, 4, 12, 12),
        Kind::Switch,
    );
    let mut tg_use = ImageUse::new(AssetRef(1), Role::Background);
    tg_use.inset = [1.0, 1.0];
    tg.images.push(tg_use);

    tree.widgets.extend([sw, tg]);

    let mut store = Pictures::new(Box::new(move |p| match p {
        "sw.png" => Some(sw_bytes.clone()),
        "tg.png" => Some(tg_bytes.clone()),
        _ => None,
    }));
    let mut ui = crate::ui();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let el = loop {
        let _ = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
        store.poll();
        if store.pending() == 0 {
            let (el, _) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
            break el;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "pictures must finish decoding (pending={})",
            store.pending()
        );
        std::thread::sleep(Duration::from_millis(2));
    };

    let pixels = paint(&mut ui, el, 80, 30);
    let px = |x: usize, y: usize| pixels[y * 80 + x];

    // 26×13 switch placed at (4 + 1, 4 + 1) = (5, 5): spans x=[5..=30], y=[5..=17].
    // Row 12 of the sprite sits at y = 5 + 12 = 17; col 25 sits at x = 5 + 25 = 30.
    assert_eq!(
        px(18, 17),
        [240, 210, 80, 255],
        "26×13 switch bottom border (row 12 -> y=17) must render unclipped"
    );
    assert_eq!(
        px(30, 11),
        [240, 210, 80, 255],
        "26×13 switch right border (col 25 -> x=30) must render unclipped"
    );

    // 11×11 toggle placed at (40 + 1, 4 + 1) = (41, 5): spans x=[41..=51], y=[5..=15].
    // Row 10 sits at y = 15; col 10 sits at x = 51.
    assert_eq!(
        px(46, 15),
        [120, 220, 250, 255],
        "11×11 toggle bottom border (row 10 -> y=15) must render unclipped"
    );
    assert_eq!(
        px(51, 10),
        [120, 220, 250, 255],
        "11×11 toggle right border (col 10 -> x=51) must render unclipped"
    );
}

/// UI-01: In KSP (`ZOrder::Global`), a sized `ui_panel` NEVER clips its children
/// and NEVER collapses its children behind top-level `ui_label` backgrounds —
/// even when the panel's own rect lies completely off-page.
#[test]
fn global_z_order_ksp_panel_does_not_clip_or_bury_children_on_both_render_paths() {
    let mut tree = Interface {
        z_order: model::ZOrder::Global,
        ..Interface::default()
    };
    tree.pages.push(Page {
        name: "main".into(),
        size: Size {
            width: 80.,
            height: 60.,
        },
        ..Page::default()
    });
    let solid = |w: u32, h: u32, c: [u8; 4]| png(w, h, &c.repeat((w * h) as usize));
    let red_bg = solid(80, 60, [255, 0, 0, 255]);
    let green_btn = solid(30, 20, [0, 255, 0, 255]);
    let blue_btn = solid(16, 16, [0, 0, 255, 255]);
    tree.assets.push(Asset {
        path: "bg.png".into(),
        kind: AssetKind::Image(ImageMeta {
            size: Some(Size {
                width: 80.,
                height: 60.,
            }),
            ..ImageMeta::default()
        }),
    });
    tree.assets.push(Asset {
        path: "green.png".into(),
        kind: AssetKind::Image(ImageMeta {
            size: Some(Size {
                width: 30.,
                height: 20.,
            }),
            ..ImageMeta::default()
        }),
    });
    tree.assets.push(Asset {
        path: "blue.png".into(),
        kind: AssetKind::Image(ImageMeta {
            size: Some(Size {
                width: 16.,
                height: 16.,
            }),
            ..ImageMeta::default()
        }),
    });

    // Widget 0: sized KSP ui_panel (10×10) at (10, 10), declared BEFORE the top-level label.
    let panel = Widget::new("$panel", PageRef(0), Rect::new(10, 10, 10, 10), Kind::Panel);
    // Widget 1: top-level ui_label background covering the whole page.
    let mut bg = Widget::new("$bg", PageRef(0), Rect::new(0, 0, 80, 60), Kind::Label);
    bg.images.push(ImageUse::new(AssetRef(0), Role::Background));
    // Widget 2: child button extending well outside the 10×10 panel bounds (30×20 at local 0,0 -> page 10..40, 10..30).
    let mut child = Widget::new(
        "$child_btn",
        PageRef(0),
        Rect::new(0, 0, 30, 20),
        Kind::Button { momentary: false },
    );
    child.parent = Some(model::WidgetRef(0));
    child.images.push(ImageUse::new(AssetRef(1), Role::Strip));
    // Widget 3: off-page sized KSP ui_panel at (-200, -200, 10, 10).
    let off_panel = Widget::new(
        "$off_panel",
        PageRef(0),
        Rect::new(-200, -200, 10, 10),
        Kind::Panel,
    );
    // Widget 4: child of off-page panel whose page_rect lands on-page at (50, 30, 16, 16).
    let mut off_child = Widget::new(
        "$off_child_btn",
        PageRef(0),
        Rect::new(250, 230, 16, 16),
        Kind::Button { momentary: false },
    );
    off_child.parent = Some(model::WidgetRef(3));
    off_child
        .images
        .push(ImageUse::new(AssetRef(2), Role::Strip));

    tree.widgets = vec![panel, bg, child, off_panel, off_child];
    assert_eq!(tree.validate(), Ok(()));

    let mut store = Pictures::new(Box::new(move |p| match p {
        "bg.png" => Some(red_bg.clone()),
        "green.png" => Some(green_btn.clone()),
        "blue.png" => Some(blue_btn.clone()),
        _ => None,
    }));
    let mut ui = crate::ui();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    loop {
        let _ = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
        store.poll();
        if store.pending() == 0 {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }

    // 1. Unindexed path (`page`).
    let (el_unindexed, _) = crate::page(&mut ui, 0, &tree, PageRef(0), &mut store, (1.0, &[]));
    let px_unindexed = paint(&mut ui, el_unindexed, 80, 60);
    // 2. Indexed path (`page_as_flashed_exact_indexed`).
    let index = crate::PageIndex::build(0, &tree, PageRef(0));
    assert!(
        index.hosts.iter().all(Option::is_none),
        "ZOrder::Global non-viewport panels must not own child hosts"
    );
    assert!(
        index.region_kinds.iter().all(|&k| k == 0),
        "ZOrder::Global non-viewport panels must not register clip regions"
    );
    let (el_indexed, _) = crate::page_as_flashed_exact_indexed(
        &mut ui,
        0,
        &tree,
        &index,
        1,
        &mut store,
        (1.0, &[]),
        Presentation::default(),
        None,
    );
    let px_indexed = paint(&mut ui, el_indexed, 80, 60);

    for (label, pixels) in [("unindexed", px_unindexed), ("indexed", px_indexed)] {
        let at = |x: usize, y: usize| pixels[y * 80 + x];
        // Inside panel bounds: child renders ABOVE top-level label background.
        assert_eq!(
            at(14, 14),
            [0, 255, 0, 255],
            "{label}: panel child must paint above top-level ui_label background"
        );
        // Outside 10×10 panel bounds (x=35, y=25 is inside child's 10..40 × 10..30): NOT clipped!
        assert_eq!(
            at(35, 25),
            [0, 255, 0, 255],
            "{label}: child extending outside KSP ui_panel bounds must not be clipped"
        );
        // Child of off-page panel landing at (50..66, 30..46): still rendered!
        assert_eq!(
            at(58, 38),
            [0, 0, 255, 255],
            "{label}: on-page child of off-page KSP ui_panel must render"
        );
        // Background outside children remains visible.
        assert_eq!(
            at(2, 2),
            [255, 0, 0, 255],
            "{label}: background remains intact"
        );
    }
}

/// UI-08: Pictured `ui_menu` renders 6-state Kontakt hover/pressed/state frames
/// when `StripMode::SixStateKontakt` (or default `StripMode::Value`) is set,
/// and honors explicit `StripMode::Fixed` / `PICTURE_STATE`.
#[test]
fn pictured_menu_uses_six_state_and_fixed_frames() {
    let mut w = Widget::new(
        "$menu",
        PageRef(0),
        Rect::new(0, 0, 40, 20),
        Kind::Menu { items: vec![] },
    );
    w.value = Some(model::Value::Integer(0));
    let mut img = ImageUse::new(AssetRef(0), Role::Strip);
    img.strip_mode = model::StripMode::SixStateKontakt;

    assert_eq!(crate::plan::frame(&w, &img, 6, false, false), 0);
    assert_eq!(crate::plan::frame(&w, &img, 6, true, false), 2);
    assert_eq!(crate::plan::frame(&w, &img, 6, false, true), 4);
    w.value = Some(model::Value::Integer(1));
    assert_eq!(crate::plan::frame(&w, &img, 6, false, false), 1);
    assert_eq!(crate::plan::frame(&w, &img, 6, true, false), 3);
    assert_eq!(crate::plan::frame(&w, &img, 6, false, true), 5);

    // Explicit PICTURE_STATE pins the frame.
    img.frame = Some(4);
    img.strip_mode = model::StripMode::Fixed(4);
    assert_eq!(crate::plan::frame(&w, &img, 6, true, true), 4);
}
