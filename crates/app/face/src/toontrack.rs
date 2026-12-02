//! Toontrack (Superior Drummer / EZdrummer) kit view compiled to a generic
//! [`kontra_ui_model::Interface`] (plan steps 7–8, axioms A3–A4 of
//! `docs/specs/toontrack-format.md`).
//!
//! Each loaded drum renders at its `KitLayout` position (centered on
//! `Background.png` + `Coords`), with its stand aligned to its horizontal center
//! and top edge (`StandCoords`), perspective selected by `Angle` (`1..=3`),
//! alpha-threshold click hit testing (`EdgeDetection`, G8), click-to-audition
//! (`Binding::Note`, G7), and per-position drum swap menus (`Binding::Rebuild`,
//! G6) populated from the library's `uberconf` and `instrumentgroups`.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use kontra_format_toontrack::config::{InstGroup, Position};
use kontra_format_toontrack::format::{inspect_kit, library_roots};
use kontra_format_toontrack::kit::{DRUM_OPTION_PREFIX, Kit, KitPad, LibraryConf};
use kontra_format_toontrack::layout::{
    GraphicsIndex, KitLayout, LayoutDrum, LayoutPosition, animation_frames,
};
use kontra_ui_model as ui;

const BG_DEFAULT: (u32, u32) = (2000, 1379);
const MIN_VIEW_W: f64 = 1040.0;
const MIN_VIEW_H: f64 = 620.0;
const PAD_X: f64 = 72.0;
const PAD_Y: f64 = 48.0;

// Bottom drum-swap tray metrics (in source pixels of the kit Interface page).
const TRAY_PAD_X: f64 = 20.0;
const TRAY_PAD_Y: f64 = 14.0;
const TRAY_GAP_X: f64 = 10.0;
const TRAY_GAP_Y: f64 = 10.0;
const TRAY_LABEL_H: f64 = 22.0;
const TRAY_MENU_H: f64 = 34.0;
const TRAY_MAX_COLS: usize = 7;
const TRAY_Z: i32 = 1000;

/// Builds the kit view [`ui::Interface`] for a Toontrack preset on disk,
/// reflecting any active load-time drum `overrides`.
#[must_use]
pub fn interface(
    preset_path: &Path,
    overrides: &BTreeMap<String, String>,
) -> Option<ui::Interface> {
    let view = inspect_kit(preset_path, &library_roots(), overrides).ok()?;
    let layout = view.layout.as_ref()?;
    let gfx = GraphicsIndex::scan(&view.library_dir)?;
    let dir = &view.library_dir;
    let header_size = |rel: &str| read_png_size(&dir.join(rel));
    let tree = build(&view.conf, &view.kit, layout, &gfx, &header_size);
    tree.validate().ok()?;
    Some(tree)
}

/// Builds the kit view from parsed configs and a picture size lookup
/// (pure: no audio banks or disk walk required).
#[must_use]
pub fn build(
    conf: &LibraryConf,
    kit: &Kit,
    layout: &KitLayout,
    gfx: &GraphicsIndex,
    png_size: &dyn Fn(&str) -> Option<(u32, u32)>,
) -> ui::Interface {
    let mut bld = KitBuilder::new(png_size);

    let bg_path = gfx.background();
    let (bg_w, bg_h) = bg_path.and_then(png_size).unwrap_or(BG_DEFAULT);
    let (bg_wf, bg_hf) = (f64::from(bg_w), f64::from(bg_h));
    let (cx, cy) = (bg_wf / 2.0, bg_hf / 2.0);

    // Pre-resolve loaded drums so we can compute a tight, balanced studio crop.
    let resolved: Vec<ResolvedPosition<'_>> = layout
        .positions
        .iter()
        .map(|pos| resolve_position(pos, conf, kit, gfx, png_size))
        .collect();

    let (crop_x, crop_y, view_w, view_h) = compute_viewport(bg_wf, bg_hf, &resolved);
    let (origin_x, origin_y) = (cx - crop_x, cy - crop_y);

    // Positions shown in the swap tray: all KitLayout positions that exist in
    // uberconf (or have alternatives), preserving KitLayout visual order.
    let tray_positions: Vec<(&LayoutPosition, &Position)> = layout
        .positions
        .iter()
        .filter_map(|lp| {
            let up = conf
                .uber
                .positions
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(&lp.name))?;
            (!up.drums.is_empty()).then_some((lp, up))
        })
        .collect();

    let tray_rows = if tray_positions.is_empty() {
        0
    } else {
        tray_positions.len().div_ceil(TRAY_MAX_COLS)
    };
    let row_h = TRAY_LABEL_H + TRAY_MENU_H;
    let tray_h = if tray_rows == 0 {
        0.0
    } else {
        TRAY_PAD_Y * 2.0
            + row_h * tray_rows as f64
            + TRAY_GAP_Y * tray_rows.saturating_sub(1) as f64
    };

    let page = ui::PageRef(0);
    bld.ui.pages.push(ui::Page {
        name: "Kit".into(),
        size: ui::Size {
            width: view_w,
            height: view_h + tray_h,
        },
        height_rows: None,
        background: ui::Background {
            color: Some(ui::Rgba::rgb(0x10_1216)),
            ..ui::Background::default()
        },
    });

    // Studio background picture at lowest Z.
    if let Some(path) = bg_path {
        let asset = bld.image_asset(path, 1, Some((bg_w, bg_h)));
        let mut w = ui::Widget::new(
            "kit_background",
            page,
            ui::Rect {
                x: -crop_x,
                y: -crop_y,
                width: bg_wf,
                height: bg_hf,
            },
            ui::Kind::Image,
        );
        w.z = i32::MIN;
        w.intercepts_mouse = false;
        w.images
            .push(ui::ImageUse::new(asset, ui::Role::Background));
        bld.ui.widgets.push(w);
    }

    // Build swap tray menus first so drum triggers can link `context_menu` to them.
    let mut swap_menus: HashMap<String, ui::WidgetRef> = HashMap::new();
    if tray_rows > 0 {
        let mut tray_bg = ui::Widget::new(
            "kit_swap_tray",
            page,
            ui::Rect {
                x: 0.0,
                y: view_h,
                width: view_w,
                height: tray_h,
            },
            ui::Kind::Shape(ui::Shape::Rect { radius: 0.0 }),
        );
        tray_bg.z = TRAY_Z;
        tray_bg.intercepts_mouse = false;
        tray_bg.colors.background = Some(ui::Rgba::rgb(0x16_181D));
        tray_bg.colors.outline = Some(ui::Rgba::rgb(0x28_2C34));
        bld.ui.widgets.push(tray_bg);

        let label_style = bld.push_style(ui::TextStyle {
            font: ui::Font::Default,
            size: Some(14.0),
            weight: Some(600.0),
            inset: Some([2.0, 2.0]),
            color: ui::Rgba::rgb(0xA4_ACB9),
            align: ui::Align::Left,
        });
        let menu_style = bld.push_style(ui::TextStyle {
            font: ui::Font::Default,
            size: Some(15.0),
            weight: None,
            inset: Some([9.0, 22.0]),
            color: ui::Rgba::rgb(0xEC_F0F6),
            align: ui::Align::Left,
        });
        let empty_menu_style = bld.push_style(ui::TextStyle {
            font: ui::Font::Default,
            size: Some(15.0),
            weight: None,
            inset: Some([9.0, 22.0]),
            color: ui::Rgba::rgb(0x7C_8494),
            align: ui::Align::Left,
        });

        let cols = tray_positions.len().clamp(1, TRAY_MAX_COLS);
        let usable_w =
            (view_w - TRAY_PAD_X * 2.0 - TRAY_GAP_X * (cols.saturating_sub(1) as f64)).max(40.0);
        let cell_w = (usable_w / cols as f64).floor();

        for (i, (lp, up)) in tray_positions.iter().enumerate() {
            let row = i / cols;
            let col = i % cols;
            let x = TRAY_PAD_X + col as f64 * (cell_w + TRAY_GAP_X);
            let y = view_h + TRAY_PAD_Y + row as f64 * (row_h + TRAY_GAP_Y);

            let pos_label = position_label(lp, up);
            let mut lbl = ui::Widget::new(
                format!("pos_label_{}", lp.name),
                page,
                ui::Rect {
                    x,
                    y,
                    width: cell_w,
                    height: TRAY_LABEL_H,
                },
                ui::Kind::Label,
            );
            lbl.z = TRAY_Z + 1;
            lbl.intercepts_mouse = false;
            lbl.hide.background = true;
            lbl.text = pos_label.clone();
            lbl.style = Some(label_style);
            bld.ui.widgets.push(lbl);

            let current_code = kit
                .positions
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(&lp.name))
                .map(|p| p.code.as_str())
                .unwrap_or("");

            let mut items = Vec::with_capacity(up.drums.len() + 1);
            let mut rebuild_values = Vec::with_capacity(up.drums.len() + 1);
            let mut active_idx = up.drums.len() as i32; // default = Empty
            let mut active_title = "Empty".to_owned();

            for (idx, drum) in up.drums.iter().enumerate() {
                let title = if drum.title.is_empty() {
                    drum.code.clone()
                } else {
                    drum.title.clone()
                };
                if !current_code.is_empty() && drum.code.eq_ignore_ascii_case(current_code) {
                    active_idx = idx as i32;
                    active_title = title.clone();
                }
                items.push(ui::MenuItem {
                    text: title,
                    value: idx as i32,
                    visible: true,
                });
                rebuild_values.push(drum.code.clone());
            }
            items.push(ui::MenuItem {
                text: "— Empty —".into(),
                value: up.drums.len() as i32,
                visible: true,
            });
            rebuild_values.push(String::new());

            let menu_rect = ui::Rect {
                x,
                y: y + TRAY_LABEL_H,
                width: cell_w,
                height: TRAY_MENU_H,
            };
            let mut pill = ui::Widget::new(
                format!("swap_pill_{}", lp.name),
                page,
                menu_rect,
                ui::Kind::Shape(ui::Shape::Rect { radius: 5.0 }),
            );
            pill.z = TRAY_Z + 1;
            pill.intercepts_mouse = false;
            pill.colors.background = Some(if current_code.is_empty() {
                ui::Rgba::rgb(0x1B_1E24)
            } else {
                ui::Rgba::rgb(0x26_2C37)
            });
            pill.colors.outline = Some(if current_code.is_empty() {
                ui::Rgba::rgb(0x2B_303A)
            } else {
                ui::Rgba::rgb(0x41_4B5C)
            });
            bld.ui.widgets.push(pill);

            let mut menu = ui::Widget::new(
                format!("swap_{}", lp.name),
                page,
                menu_rect,
                ui::Kind::Menu { items },
            );
            menu.z = TRAY_Z + 2;
            menu.hide.background = true;
            menu.menu_arrow = true;
            menu.style = Some(if current_code.is_empty() {
                empty_menu_style
            } else {
                menu_style
            });
            menu.initial_value = f64::from(active_idx);
            menu.value = Some(ui::Value::Integer(active_idx));
            menu.binding = ui::Binding::Rebuild {
                option: format!("{DRUM_OPTION_PREFIX}{}", lp.name),
                value: current_code.to_owned(),
            };
            menu.rebuild_values = rebuild_values;
            menu.tooltip = format!("{pos_label}: {active_title} (click to swap)");

            let menu_ref = ui::WidgetRef(bld.ui.widgets.len());
            bld.ui.widgets.push(menu);
            swap_menus.insert(lp.name.to_ascii_lowercase(), menu_ref);
        }
    }

    // Emit stands, drums, pedal overlays, and secondary art triggers.
    for rp in &resolved {
        let Some(loaded) = &rp.loaded else {
            continue;
        };
        let pos = rp.position;
        let drum = loaded.layout_drum;
        let (dw, dh) = (f64::from(loaded.frame_w), f64::from(loaded.frame_h));
        let drum_x = origin_x + f64::from(pos.coords[0]) - dw / 2.0;
        let drum_y = origin_y + f64::from(pos.coords[1]) - dh / 2.0;
        let bg_z = drum.background_z.unwrap_or(pos.background_z);

        // Stand (non-interactive image behind or beside the drum).
        if let Some((stand_path, sw, sh)) = &loaded.stand {
            let sc = drum.stand_coords.unwrap_or(pos.stand_coords);
            let sz = drum.stand_z.unwrap_or(pos.stand_z);
            let stand_x = origin_x + f64::from(pos.coords[0] + sc[0]) - f64::from(*sw) / 2.0;
            let stand_y = drum_y + f64::from(sc[1]);
            let asset = bld.image_asset(stand_path, 1, Some((*sw, *sh)));
            let mut stand = ui::Widget::new(
                format!("stand_{}", pos.name),
                page,
                ui::Rect {
                    x: stand_x,
                    y: stand_y,
                    width: f64::from(*sw),
                    height: f64::from(*sh),
                },
                ui::Kind::Image,
            );
            stand.z = sz;
            stand.intercepts_mouse = false;
            stand
                .images
                .push(ui::ImageUse::new(asset, ui::Role::Background));
            bld.ui.widgets.push(stand);
        }

        // Primary drum interactive button with alpha-threshold hit mask & note trigger.
        let main_asset = bld.image_asset(
            &loaded.main_path,
            loaded.main_frames,
            Some((loaded.frame_w, loaded.frame_h)),
        );
        let mut drum_w = ui::Widget::new(
            format!("drum_{}", pos.name),
            page,
            ui::Rect {
                x: drum_x,
                y: drum_y,
                width: dw,
                height: dh,
            },
            ui::Kind::Button { momentary: true },
        );
        drum_w.z = bg_z;
        drum_w.hide.background = true;
        drum_w.hide.title = true;
        drum_w.images.push(ui::ImageUse {
            asset: main_asset,
            role: ui::Role::Background,
            frame: Some(0),
            part: 0,
            inset: [0.0, 0.0],
            strip_mode: ui::StripMode::Fixed(0),
            hit_shape: ui::HitShape::Alpha {
                threshold: drum.edge_detection.threshold,
            },
        });

        let primary_art = drum.arts.first();
        if let Some(art) = primary_art
            && let Some(hi_stem) = &art.hilite
            && let Some(hi_path) = gfx.resolve(hi_stem, pos.angle, Some(&pos.kind))
            && let Some((hw, hh)) = png_size(hi_path)
        {
            let hi_asset = bld.image_asset(hi_path, 1, Some((hw, hh)));
            drum_w.images.push(ui::ImageUse {
                asset: hi_asset,
                role: ui::Role::Highlight,
                frame: Some(0),
                part: 0,
                inset: [art.hilite_coords[0] as f32, art.hilite_coords[1] as f32],
                strip_mode: ui::StripMode::Fixed(0),
                hit_shape: ui::HitShape::Rect,
            });
        } else {
            let boost = primary_art
                .filter(|a| a.generate_hilite)
                .map_or(54, |a| a.generate_hilite_value)
                .clamp(48, 96) as u8;
            drum_w.highlight_boost = boost;
        }

        if let Some(key) = loaded.primary_key {
            drum_w.binding = ui::Binding::Note {
                key,
                velocity: ui::VelocityFrom::Center,
            };
        }
        drum_w.context_menu = swap_menus.get(&pos.name.to_ascii_lowercase()).copied();
        drum_w.tooltip = format!(
            "{} · {} (click to play, right-click to swap)",
            loaded.pos_label, loaded.drum_title
        );
        bld.ui.widgets.push(drum_w);

        // Kick pedal animation frame 0 overlay (when a drum has both Background and Animation).
        if let Some((anim_path, aw, ah, frames)) = &loaded.pedal_overlay {
            let fh = *ah / (*frames).max(1);
            let ax = origin_x + f64::from(pos.coords[0] + drum.animation_coords[0])
                - f64::from(*aw) / 2.0;
            let ay = origin_y + f64::from(pos.coords[1] + drum.animation_coords[1])
                - f64::from(fh) / 2.0;
            let asset = bld.image_asset(anim_path, *frames, Some((*aw, fh)));
            let mut pedal = ui::Widget::new(
                format!("pedal_{}", pos.name),
                page,
                ui::Rect {
                    x: ax,
                    y: ay,
                    width: f64::from(*aw),
                    height: f64::from(fh),
                },
                ui::Kind::Image,
            );
            pedal.z = bg_z + 1;
            pedal.intercepts_mouse = false;
            pedal.images.push(ui::ImageUse {
                asset,
                role: ui::Role::Background,
                frame: Some(0),
                part: 0,
                inset: [0.0, 0.0],
                strip_mode: ui::StripMode::Fixed(0),
                hit_shape: ui::HitShape::Rect,
            });
            bld.ui.widgets.push(pedal);
        }

        // Secondary focused articulation zones (e.g. ride bell) that sit on top
        // of the drum body with their own alpha-masked highlight.
        for sec in &loaded.secondary_zones {
            let hi_asset = bld.image_asset(&sec.hilite_path, 1, Some((sec.w, sec.h)));
            let mut zone = ui::Widget::new(
                format!("art_{}_{}", pos.name, sec.pad),
                page,
                ui::Rect {
                    x: drum_x + f64::from(sec.offset[0]),
                    y: drum_y + f64::from(sec.offset[1]),
                    width: f64::from(sec.w),
                    height: f64::from(sec.h),
                },
                ui::Kind::Button { momentary: true },
            );
            zone.z = bg_z + 2;
            zone.hide.background = true;
            zone.hide.title = true;
            zone.images.push(ui::ImageUse {
                asset: hi_asset,
                role: ui::Role::Highlight,
                frame: Some(0),
                part: 0,
                inset: [0.0, 0.0],
                strip_mode: ui::StripMode::Fixed(0),
                hit_shape: ui::HitShape::Alpha { threshold: 20 },
            });
            zone.binding = ui::Binding::Note {
                key: sec.key,
                velocity: ui::VelocityFrom::Center,
            };
            zone.context_menu = swap_menus.get(&pos.name.to_ascii_lowercase()).copied();
            zone.tooltip = format!(
                "{} · {} ({})",
                loaded.pos_label, loaded.drum_title, sec.label
            );
            bld.ui.widgets.push(zone);
        }
    }

    // Populate key names and keybed colors from kit pads & instrumentgroups.
    populate_keybed(&mut bld.ui, kit);

    bld.ui
}

struct KitBuilder<'a> {
    ui: ui::Interface,
    assets: HashMap<(String, u32), ui::AssetRef>,
    png_size: &'a dyn Fn(&str) -> Option<(u32, u32)>,
}

impl<'a> KitBuilder<'a> {
    fn new(png_size: &'a dyn Fn(&str) -> Option<(u32, u32)>) -> Self {
        Self {
            ui: ui::Interface {
                source: ui::Source::Kit,
                performance: true,
                z_order: ui::ZOrder::Global,
                picture_sizing: ui::PictureSizing::PreserveAuthoredRect,
                stock_skin: ui::StockSkin::Minimal,
                text_policy: ui::TextPolicy::FALCON_LUA,
                table_style: ui::TableStyle::KONTAKT,
                ..ui::Interface::default()
            },
            assets: HashMap::new(),
            png_size,
        }
    }

    fn image_asset(
        &mut self,
        path: &str,
        frames: u32,
        frame_size: Option<(u32, u32)>,
    ) -> ui::AssetRef {
        let frames = frames.max(1);
        let key = (path.to_owned(), frames);
        if let Some(&a) = self.assets.get(&key) {
            return a;
        }
        let size = frame_size.or_else(|| {
            let (w, h) = (self.png_size)(path)?;
            Some((w, h / frames))
        });
        let a = ui::AssetRef(self.ui.assets.len());
        self.ui.assets.push(ui::Asset {
            path: path.to_owned(),
            kind: ui::AssetKind::Image(ui::ImageMeta {
                frames,
                axis: ui::Orientation::Vertical,
                alpha: true,
                size: size.map(|(w, h)| ui::Size {
                    width: f64::from(w),
                    height: f64::from(h),
                }),
                stretch: [false, false],
                margins: ui::Margins::default(),
            }),
        });
        self.assets.insert(key, a);
        a
    }

    fn push_style(&mut self, style: ui::TextStyle) -> ui::StyleRef {
        let r = ui::StyleRef(self.ui.styles.len());
        self.ui.styles.push(style);
        r
    }
}

struct SecondaryZone {
    pad: String,
    label: String,
    hilite_path: String,
    offset: [i32; 2],
    w: u32,
    h: u32,
    key: u8,
}

struct LoadedDrumView<'a> {
    layout_drum: &'a LayoutDrum,
    pos_label: String,
    drum_title: String,
    main_path: String,
    main_frames: u32,
    frame_w: u32,
    frame_h: u32,
    stand: Option<(String, u32, u32)>,
    pedal_overlay: Option<(String, u32, u32, u32)>,
    primary_key: Option<u8>,
    secondary_zones: Vec<SecondaryZone>,
}

struct ResolvedPosition<'a> {
    position: &'a LayoutPosition,
    loaded: Option<LoadedDrumView<'a>>,
}

fn position_label(lp: &LayoutPosition, up: &Position) -> String {
    up.description
        .as_deref()
        .filter(|s| !s.is_empty())
        .map_or_else(|| lp.name.clone(), str::to_owned)
}

fn resolve_position<'a>(
    lp: &'a LayoutPosition,
    conf: &LibraryConf,
    kit: &Kit,
    gfx: &GraphicsIndex,
    png_size: &dyn Fn(&str) -> Option<(u32, u32)>,
) -> ResolvedPosition<'a> {
    let Some((pos_idx, kit_pos)) = kit
        .positions
        .iter()
        .enumerate()
        .find(|(_, p)| p.name.eq_ignore_ascii_case(&lp.name))
    else {
        return ResolvedPosition {
            position: lp,
            loaded: None,
        };
    };

    let layout_drum = lp
        .drum(&kit_pos.code)
        .or_else(|| lp.drums.iter().find(|d| !d.is_empty()));
    let Some(layout_drum) = layout_drum else {
        return ResolvedPosition {
            position: lp,
            loaded: None,
        };
    };

    let up = conf
        .uber
        .positions
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(&lp.name));
    let pos_label = up.map_or_else(|| lp.name.clone(), |u| position_label(lp, u));
    let drum_title = up
        .and_then(|u| {
            u.drums
                .iter()
                .find(|d| d.code.eq_ignore_ascii_case(&kit_pos.code))
        })
        .map(|d| d.title.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| kit_pos.code.clone());

    let (main_path, is_anim) = if let Some(bg) = &layout_drum.background
        && let Some(p) = gfx.resolve(bg, lp.angle, Some(&lp.kind))
    {
        (p.to_owned(), false)
    } else if let Some(anim) = layout_drum.animations.first()
        && let Some(p) = gfx.resolve(anim, lp.angle, Some(&lp.kind))
    {
        (p.to_owned(), true)
    } else {
        return ResolvedPosition {
            position: lp,
            loaded: None,
        };
    };

    let Some((img_w, img_h)) = png_size(&main_path) else {
        return ResolvedPosition {
            position: lp,
            loaded: None,
        };
    };
    let main_frames = if is_anim {
        animation_frames(&lp.kind, img_w, img_h)
    } else {
        1
    };
    let frame_w = img_w;
    let frame_h = (img_h / main_frames.max(1)).max(1);

    let stand = layout_drum
        .stand
        .as_deref()
        .and_then(|s| gfx.resolve(s, lp.angle, Some("Stand")))
        .and_then(|p| {
            let (sw, sh) = png_size(p)?;
            Some((p.to_owned(), sw, sh))
        });

    let pedal_overlay = if !is_anim {
        layout_drum
            .animations
            .first()
            .and_then(|a| gfx.resolve(a, lp.angle, Some(&lp.kind)))
            .and_then(|p| {
                let (aw, ah) = png_size(p)?;
                let frames = animation_frames(&lp.kind, aw, ah);
                Some((p.to_owned(), aw, ah, frames))
            })
    } else {
        None
    };

    let mainkeys = collect_mainkeys(&kit.instrument_groups);
    let pos_pads: Vec<&KitPad> = kit
        .pads
        .iter()
        .filter(|p| p.position == pos_idx && !p.notes.is_empty() && p.laws.nosound != Some(true))
        .collect();

    let pad_key = |pad_name: &str| -> Option<u8> {
        let pad = pos_pads
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(pad_name))?;
        pick_pad_key(pad, &mainkeys)
    };

    let primary_key = layout_drum
        .arts
        .iter()
        .find_map(|a| pad_key(&a.pad))
        .or_else(|| pos_pads.iter().find_map(|p| pick_pad_key(p, &mainkeys)));

    // Only emit focused secondary articulation zones (like ride bell `ride*BL`)
    // that don't shadow the entire drum head.
    let mut secondary_zones = Vec::new();
    for art in layout_drum.arts.iter().skip(1) {
        if !art.pad.ends_with("BL") {
            continue;
        }
        let Some(key) = pad_key(&art.pad) else {
            continue;
        };
        let Some(hi_stem) = &art.hilite else {
            continue;
        };
        let Some(hi_path) = gfx.resolve(hi_stem, lp.angle, Some(&lp.kind)) else {
            continue;
        };
        let Some((hw, hh)) = png_size(hi_path) else {
            continue;
        };
        let label = up
            .and_then(|u| {
                u.pads
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(&art.pad))
            })
            .and_then(|p| p.title.clone())
            .unwrap_or_else(|| art.pad.clone());
        secondary_zones.push(SecondaryZone {
            pad: art.pad.clone(),
            label,
            hilite_path: hi_path.to_owned(),
            offset: art.hilite_coords,
            w: hw,
            h: hh,
            key,
        });
    }

    ResolvedPosition {
        position: lp,
        loaded: Some(LoadedDrumView {
            layout_drum,
            pos_label,
            drum_title,
            main_path,
            main_frames,
            frame_w,
            frame_h,
            stand,
            pedal_overlay,
            primary_key,
            secondary_zones,
        }),
    }
}

fn collect_mainkeys(groups: &[InstGroup]) -> Vec<u8> {
    let mut out = Vec::new();
    fn walk(groups: &[InstGroup], out: &mut Vec<u8>) {
        for g in groups {
            if let Some(k) = g
                .mainkey
                .and_then(|k| u8::try_from(k).ok())
                .filter(|&k| k < 128)
            {
                out.push(k);
            }
            walk(&g.subs, out);
        }
    }
    walk(groups, &mut out);
    out
}

fn pick_pad_key(pad: &KitPad, mainkeys: &[u8]) -> Option<u8> {
    if pad.notes.is_empty() {
        return None;
    }
    pad.notes
        .iter()
        .copied()
        .find(|n| mainkeys.contains(n))
        .or_else(|| pad.notes.first().copied())
}

fn compute_viewport(
    bg_w: f64,
    bg_h: f64,
    resolved: &[ResolvedPosition<'_>],
) -> (f64, f64, f64, f64) {
    let (cx, cy) = (bg_w / 2.0, bg_h / 2.0);
    let (mut min_x, mut min_y, mut max_x, mut max_y) =
        (-360.0_f64, -260.0_f64, 360.0_f64, 280.0_f64);
    for rp in resolved {
        let px = f64::from(rp.position.coords[0]);
        let py = f64::from(rp.position.coords[1]);
        if let Some(loaded) = &rp.loaded {
            let (hw, hh) = (
                f64::from(loaded.frame_w) / 2.0,
                f64::from(loaded.frame_h) / 2.0,
            );
            min_x = min_x.min(px - hw);
            max_x = max_x.max(px + hw);
            min_y = min_y.min(py - hh);
            max_y = max_y.max(py + hh);
            if let Some((_, sw, sh)) = &loaded.stand {
                let sc = loaded
                    .layout_drum
                    .stand_coords
                    .unwrap_or(rp.position.stand_coords);
                let shw = f64::from(*sw) / 2.0;
                let st_top = py - hh + f64::from(sc[1]);
                min_x = min_x.min(px + f64::from(sc[0]) - shw);
                max_x = max_x.max(px + f64::from(sc[0]) + shw);
                min_y = min_y.min(st_top);
                max_y = max_y.max(st_top + f64::from(*sh));
            }
        } else {
            min_x = min_x.min(px);
            max_x = max_x.max(px);
            min_y = min_y.min(py);
            max_y = max_y.max(py);
        }
    }

    let half_w = (max_x.abs().max(min_x.abs()) + PAD_X)
        .max(MIN_VIEW_W / 2.0)
        .min(cx);
    let crop_x = (cx - half_w).max(0.0);
    let view_w = (half_w * 2.0).min(bg_w);

    let top = (cy + min_y - PAD_Y).clamp(0.0, bg_h);
    let bottom = (cy + max_y + PAD_Y).clamp((top + MIN_VIEW_H).min(bg_h), bg_h);
    let view_h = (bottom - top).max(1.0);
    (crop_x.round(), top.round(), view_w.round(), view_h.round())
}

fn populate_keybed(tree: &mut ui::Interface, kit: &Kit) {
    let mut seen: HashMap<u8, String> = HashMap::new();
    for pad in &kit.pads {
        if pad.laws.nosound == Some(true) || pad.notes.is_empty() {
            continue;
        }
        let pos_name = kit
            .positions
            .get(pad.position)
            .map_or("", |p| p.name.as_str());
        for &note in &pad.notes {
            seen.entry(note)
                .or_insert_with(|| format!("{pos_name}: {}", pad.name));
        }
    }
    let mut notes: Vec<(u8, String)> = seen.into_iter().collect();
    notes.sort_by_key(|(n, _)| *n);
    tree.keybed = notes
        .iter()
        .map(|&(n, _)| (n, ui::Rgba::rgb(0x4E_9AF1)))
        .collect();
    tree.key_names = notes;
}

/// Reads width and height from the 24-byte PNG IHDR header without decoding pixels.
fn read_png_size(path: &Path) -> Option<(u32, u32)> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 24];
    file.read_exact(&mut buf).ok()?;
    if &buf[..8] != b"\x89PNG\r\n\x1a\n" || &buf[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(buf[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(buf[20..24].try_into().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_format_toontrack::config::{self, Unknowns};
    use kontra_format_toontrack::layout;
    use kontra_format_toontrack::text::parse;

    fn synthetic_fixture() -> (LibraryConf, Kit, KitLayout, GraphicsIndex) {
        let mut u = Unknowns::default();
        let uber = config::uber(
            &parse(
                r#"
sticks {
    Drumsticks DS
}
kicktools {
    Felt FK
}
positions {
    Kick 01 {
        kicktool
        close Kick
        K1 KD01 "22x18 Maple Kick"
        K2 KD02 "24x14 Birch Kick"
        pads {
            kickR FH_R Hit
        }
    }
    Snare 01 {
        close Snare
        S1 SD01 "Black Beauty"
        S2 SD02 "Rogers Wood"
        pads {
            snareR FH_R Center
        }
    }
}
"#,
            )
            .unwrap(),
            &mut u,
        );
        let padconf = config::padconf(
            &parse("alias kickR 36 35\nalias snareR 38 40\n").unwrap(),
            &mut u,
        );
        let instrument_groups = config::instrument_groups(
            &parse(
                r#"
name "Kick" { mainkey 36 note 35 note 36 }
name "Snare" { mainkey 38 note 38 note 40 }
"#,
            )
            .unwrap(),
            &mut u,
        );
        let conf = LibraryConf {
            uber,
            padconf,
            instrument_groups,
            ..LibraryConf::default()
        };
        let preset = config::preset(
            &parse("HQ { soundlib \"SL-TEST\" }\ndrums {\nsticks Drumsticks\nkicktool Felt\nKick K1\nSnare S1\n}\n")
                .unwrap(),
            &mut u,
        );
        let kit = kontra_format_toontrack::kit::build(&conf, &preset);
        let kl = layout::parse(
            r#"
Position "Kick" 0 {
    Type Kick
    Coords -10 -80
    Angle 2
    BackgroundZ 50
    StandZ -1
    Drum K1 0 {
        Background "Kick1"
        EdgeDetection 220 8
        Art kickR {
            Hilite "KickHi"
            HiliteCoords 20 15
            Velocity 1
        }
    }
}
Position "Snare" 1 {
    Type Snare
    Coords -100 20
    StandCoords 0 -40
    Angle 3
    BackgroundZ 150
    StandZ 140
    Drum S1 0 {
        Background "Snare1"
        Stand "SnareStand"
        EdgeDetection 240 10
        Art snareR {
            GenerateHilite 1
            GenerateHiliteValue 40
            Velocity 1
        }
    }
}
"#,
        )
        .unwrap();
        let gfx = GraphicsIndex::from_paths(
            "GraphicsV3",
            [
                "GraphicsV3/Background.png",
                "GraphicsV3/Kick/Kick1_C.png",
                "GraphicsV3/Kick/KickHi_C.png",
                "GraphicsV3/Snare/Snare1.png",
                "GraphicsV3/Stand/SnareStand.png",
            ],
        );
        (conf, kit, kl, gfx)
    }

    #[test]
    fn builds_valid_kit_interface_with_alpha_hits_notes_and_swap_menus() {
        let (conf, kit, kl, gfx) = synthetic_fixture();
        let size = |p: &str| match p {
            "GraphicsV3/Background.png" => Some((2000, 1379)),
            "GraphicsV3/Kick/Kick1_C.png" => Some((400, 320)),
            "GraphicsV3/Kick/KickHi_C.png" => Some((100, 60)),
            "GraphicsV3/Snare/Snare1.png" => Some((300, 240)),
            "GraphicsV3/Stand/SnareStand.png" => Some((200, 300)),
            _ => None,
        };
        let tree = build(&conf, &kit, &kl, &gfx, &size);
        tree.validate().unwrap();
        assert_eq!(tree.source, ui::Source::Kit);
        assert_eq!(tree.z_order, ui::ZOrder::Global);

        // Kick drum widget: Note 36 (mainkey), alpha threshold 220, Highlight overlay.
        let kick = tree.widgets.iter().find(|w| w.name == "drum_Kick").unwrap();
        assert_eq!(
            kick.binding,
            ui::Binding::Note {
                key: 36,
                velocity: ui::VelocityFrom::Center,
            }
        );
        assert_eq!(
            kick.images[0].hit_shape,
            ui::HitShape::Alpha { threshold: 220 }
        );
        assert!(
            kick.images
                .iter()
                .any(|i| i.role == ui::Role::Highlight && i.inset == [20.0, 15.0])
        );
        assert!(kick.context_menu.is_some());

        // Snare drum widget: Note 38, alpha threshold 240, boost 40, stand below in Z.
        let snare = tree
            .widgets
            .iter()
            .find(|w| w.name == "drum_Snare")
            .unwrap();
        let stand = tree
            .widgets
            .iter()
            .find(|w| w.name == "stand_Snare")
            .unwrap();
        assert_eq!(
            snare.binding,
            ui::Binding::Note {
                key: 38,
                velocity: ui::VelocityFrom::Center,
            }
        );
        assert_eq!(snare.highlight_boost, 48);
        assert!(stand.z < snare.z);
        assert_eq!(stand.rect.y, snare.rect.y - 40.0);

        // Swap menus: Rebuild binding with all alternatives + Empty.
        let snare_menu = tree
            .widgets
            .iter()
            .find(|w| w.name == "swap_Snare")
            .unwrap();
        assert_eq!(
            snare_menu.binding,
            ui::Binding::Rebuild {
                option: "drum.Snare".into(),
                value: "S1".into(),
            }
        );
        assert_eq!(snare_menu.rebuild_values, ["S1", "S2", ""]);
    }

    #[test]
    fn real_avatar_kit_view_maps_every_loaded_position_to_a_sounding_pad() {
        let preset = Path::new(
            "/data/main/Libraries/Superior Drummer/EZDrummer/SL-Avatar/SampleProjs/EZDrummer.s20",
        );
        if !preset.is_file() {
            // silent-skip-ok: installed SL-Avatar SDX library is not in CI
            return;
        }
        let overrides = BTreeMap::new();
        let tree = interface(preset, &overrides).expect("Avatar kit interface builds");
        tree.validate().unwrap();
        let inst = kontra_format_toontrack::format::load_with_options(
            preset,
            &library_roots(),
            &overrides,
        )
        .expect("Avatar preset translates");

        let drums: Vec<_> = tree
            .widgets
            .iter()
            .filter(|w| w.name.starts_with("drum_"))
            .collect();
        assert!(!drums.is_empty());
        for d in &drums {
            let ui::Binding::Note { key, .. } = d.binding else {
                panic!("drum {} missing Note binding", d.name);
            };
            let sounds = inst
                .groups
                .iter()
                .flat_map(|g| &g.zones)
                .any(|z| z.keys.contains(&key));
            assert!(
                sounds,
                "drum {} triggers key {key}, which must map to a sounding zone in the kit",
                d.name
            );
            assert!(
                d.images
                    .iter()
                    .any(|i| matches!(i.hit_shape, ui::HitShape::Alpha { .. })),
                "drum {} must carry an Alpha hit shape",
                d.name
            );
            assert!(
                d.context_menu.is_some(),
                "drum {} must link its swap menu",
                d.name
            );
        }
        let swaps: Vec<_> = tree
            .widgets
            .iter()
            .filter(|w| matches!(w.binding, ui::Binding::Rebuild { .. }))
            .collect();
        assert_eq!(swaps.len(), 19, "all 19 Avatar positions get swap menus");
    }
}
