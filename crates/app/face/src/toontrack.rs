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

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

use kontra_format_toontrack::config::{InstGroup, Position};
use kontra_format_toontrack::format::{cached_graphics, inspect_kit, library_roots};
use kontra_format_toontrack::kit::{
    Adjust, BLEED_OPTION_PREFIX, DRUM_OPTION_PREFIX, ENV_LIMITS, ENV_OPTION_PREFIX,
    GLOBAL_BLEED_OPTION, KICKTOOL_OPTION, Kit, KitPad, KitPosition, LibraryConf, STICKS_OPTION,
    TUNE_LIMIT, TUNE_OPTION_PREFIX,
};
use kontra_format_toontrack::layout::{
    GraphicsIndex, KitLayout, LayoutDrum, LayoutPosition, animation_frames, read_asset_bytes,
    read_asset_prefix,
};
use kontra_ui_model as ui;

type OpaqueKey = (PathBuf, String, u32);

static OPAQUE_CACHE: LazyLock<Mutex<HashMap<OpaqueKey, u64>>> = LazyLock::new(Mutex::default);

const BG_DEFAULT: (u32, u32) = (2000, 1379);
/// Alpha at or above which a secondary articulation's highlight is clickable.
pub const SECONDARY_ALPHA: u8 = 20;
/// The least of the studio picture that shows, and its margin round the kit.
const MIN_VIEW_W: f64 = 720.0;
const MIN_VIEW_H: f64 = 480.0;
const PAD_X: f64 = 24.0;
const PAD_Y: f64 = 16.0;

/// Builds the kit view [`ui::Interface`] for a Toontrack preset on disk,
/// reflecting any active load-time drum `overrides`.
#[must_use]
pub fn interface(
    preset_path: &Path,
    overrides: &BTreeMap<String, String>,
) -> Option<ui::Interface> {
    interface_with_roots(preset_path, &[], overrides)
}

/// Extra loaded SDX library graphics metadata (`(title, LibraryConf, Option<KitLayout>, GraphicsIndex)`).
pub type ExtraGraphics = BTreeMap<String, (String, LibraryConf, Option<KitLayout>, GraphicsIndex)>;

/// Builds the kit view [`ui::Interface`] for a Toontrack preset on disk,
/// searching `extra_roots` before [`library_roots()`] for its SDX/EZX library.
#[must_use]
pub fn interface_with_roots(
    preset_path: &Path,
    extra_roots: &[PathBuf],
    overrides: &BTreeMap<String, String>,
) -> Option<ui::Interface> {
    let mut roots = extra_roots.to_vec();
    roots.extend(library_roots());
    let view = inspect_kit(preset_path, &roots, overrides).ok()?;
    let layout = view.layout.as_ref()?;
    let gfx = cached_graphics(&view.library_dir)?;
    let mut extra_gfx = BTreeMap::new();
    let mut extra_dirs: BTreeMap<String, PathBuf> = BTreeMap::new();
    for (id_key, (edir, econf, elayout, etitle)) in &view.extra_libraries {
        if let Some(egfx) = cached_graphics(edir) {
            extra_dirs.insert(id_key.clone(), edir.clone());
            extra_gfx.insert(
                id_key.clone(),
                (etitle.clone(), econf.clone(), elayout.clone(), egfx),
            );
        }
    }
    let dir = &view.library_dir;
    let header_size = |rel: &str| {
        let (root, inner) = resolve_asset_root(dir, &extra_dirs, rel);
        read_asset_prefix(root, inner, 24).and_then(|b| read_png_size_bytes(&b))
    };
    let opaque = |rel: &str, rows: u32| {
        let (root, inner) = resolve_asset_root(dir, &extra_dirs, rel);
        let key = (root.to_path_buf(), inner.to_owned(), rows);
        {
            let guard = OPAQUE_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(&cached) = guard.get(&key) {
                return Some(cached);
            }
        }
        let count = read_asset_bytes(root, inner).and_then(|b| read_png_opaque_bytes(&b, rows))?;
        let mut guard = OPAQUE_CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.len() >= 512 {
            guard.clear();
        }
        guard.insert(key, count);
        Some(count)
    };
    let tree = build_with_extras(
        &view.conf,
        &view.kit,
        layout,
        &gfx,
        &extra_gfx,
        &header_size,
        &opaque,
    );
    tree.validate().ok()?;
    Some(tree)
}

fn resolve_asset_root<'a>(
    dir: &'a Path,
    extra_dirs: &'a BTreeMap<String, PathBuf>,
    asset_path: &'a str,
) -> (&'a Path, &'a str) {
    if let Some(rest) = asset_path.strip_prefix("ext/")
        && let Some((lib_key, rel)) = rest.split_once('/')
        && let Some(edir) = extra_dirs.get(&lib_key.to_ascii_lowercase())
    {
        return (edir.as_path(), rel);
    }
    (dir, asset_path)
}

/// Builds the kit view from parsed configs, a picture size lookup and an
/// opaque-pixel count lookup (pure: no audio banks or disk walk required).
///
/// `opaque(path, rows)` counts the pixels in the top `rows` rows of a
/// picture whose alpha is at least [`SECONDARY_ALPHA`].
#[must_use]
pub fn build(
    conf: &LibraryConf,
    kit: &Kit,
    layout: &KitLayout,
    gfx: &GraphicsIndex,
    png_size: &dyn Fn(&str) -> Option<(u32, u32)>,
    opaque: &dyn Fn(&str, u32) -> Option<u64>,
) -> ui::Interface {
    build_with_extras(conf, kit, layout, gfx, &BTreeMap::new(), png_size, opaque)
}

/// Like [`build`], additionally resolving cross-library X-drum slots,
/// multi-SDX swap tray preview artwork/labels, articulation audition pads,
/// `StateAnimation` overlays, `Pos.opacity`, and mic/bleed indicators.
#[must_use]
pub fn build_with_extras(
    conf: &LibraryConf,
    kit: &Kit,
    layout: &KitLayout,
    gfx: &GraphicsIndex,
    extra_libs: &ExtraGraphics,
    png_size: &dyn Fn(&str) -> Option<(u32, u32)>,
    opaque: &dyn Fn(&str, u32) -> Option<u64>,
) -> ui::Interface {
    let mut bld = KitBuilder::new(png_size);

    let bg_path = gfx.background();
    let (bg_w, bg_h) = bg_path.and_then(png_size).unwrap_or(BG_DEFAULT);
    let (bg_wf, bg_hf) = (f64::from(bg_w), f64::from(bg_h));
    let (cx, cy) = (bg_wf / 2.0, bg_hf / 2.0);

    // Pre-resolve loaded primary drums and X-drums so viewport includes both.
    let mut resolved: Vec<ResolvedPosition<'_>> = layout
        .positions
        .iter()
        .map(|pos| resolve_primary_position(pos, conf, kit, gfx, png_size, opaque))
        .collect();
    let occupied: Vec<[i32; 2]> = resolved
        .iter()
        .filter(|r| r.loaded.is_some())
        .map(|r| r.coords)
        .collect();
    let xdrums = resolve_xdrum_positions(
        conf, kit, layout, gfx, extra_libs, &occupied, png_size, opaque,
    );
    resolved.extend(xdrums);

    let (crop_x, crop_y, view_w, view_h) = compute_viewport(bg_wf, bg_hf, &resolved);
    let (origin_x, origin_y) = (cx - crop_x, cy - crop_y);

    // Positions shown in the swap tray: all KitLayout positions that exist in
    // uberconf (or have alternatives), plus any active X-drum slots.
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

    let page = ui::PageRef(0);
    bld.ui.pages.push(ui::Page {
        name: "Kit".into(),
        size: ui::Size {
            width: view_w,
            height: view_h,
        },
        height_rows: None,
        // The editor's stage, so the kit has no box of its own.
        background: ui::Background {
            color: Some(ui::Rgba::rgb(0x11_1111)),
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

    // Build swap menus first so drum triggers can link `context_menu` to them.
    // Marked `hidden` on the scaled picture page so the editor chrome
    // renders them in a native, intrinsic-sized tray at 1:1 interface scale.
    let sticks = push_tool_menu(
        &mut bld,
        page,
        ("Sticks", STICKS_OPTION),
        &conf.uber.sticks,
        kit.sticks.as_deref(),
    );
    let beaters = push_tool_menu(
        &mut bld,
        page,
        ("Beater", KICKTOOL_OPTION),
        &conf.uber.kicktools,
        kit.kicktool.as_deref(),
    );
    // A drum the library ties to one tool has no choice to offer.
    let tool_of = |up: &Position| match (&up.tool, up.kicktool) {
        (Some(_), _) => None,
        (None, true) => beaters,
        (None, false) => sticks,
    };
    push_adjust(
        &mut bld,
        page,
        ("adjust_bleed_all", "Kit bleed"),
        GLOBAL_BLEED_OPTION.to_owned(),
        kit.overall.bleed,
        (0.0, 1.0, 1.0),
    );
    let mut swap_menus: HashMap<String, ui::WidgetRef> = HashMap::new();
    for (lp, up) in &tray_positions {
        let pos_label = position_label(lp, up);
        let current_code = kit
            .positions
            .iter()
            .find(|p| p.xpad_index.is_none() && p.name.eq_ignore_ascii_case(&lp.name))
            .map(|p| p.code.as_str())
            .unwrap_or("");
        let preview_info = resolved
            .iter()
            .find(|r| r.xpad_index.is_none() && r.position.name.eq_ignore_ascii_case(&lp.name))
            .and_then(|r| r.loaded.as_ref());
        let menu_ref = push_swap_menu(
            &mut bld,
            page,
            format!("swap_{}", lp.name),
            &lp.name,
            &pos_label,
            None,
            up,
            current_code,
            preview_info,
        );
        if let Some(menu) = bld.ui.widgets.get_mut(menu_ref.0) {
            menu.context_menu = tool_of(up);
        }
        swap_menus.insert(lp.name.to_ascii_lowercase(), menu_ref);
    }

    // Also add swap menus for loaded X-drums (including cross-library SDX sources).
    let mut xdrum_menus: HashMap<String, ui::WidgetRef> = HashMap::new();
    for rp in resolved.iter().filter(|r| r.xpad_index.is_some()) {
        let Some(loaded) = &rp.loaded else {
            continue;
        };
        let src_conf = rp
            .lib_key
            .as_deref()
            .and_then(|k| extra_libs.get(k).map(|(_, c, _, _)| c))
            .unwrap_or(conf);
        let Some(up) = src_conf
            .uber
            .positions
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(&rp.position.name))
        else {
            continue;
        };
        let menu_ref = push_swap_menu(
            &mut bld,
            page,
            format!("swap_{}", rp.widget_suffix),
            &rp.position.name,
            &loaded.pos_label,
            rp.lib_label.as_deref(),
            up,
            &loaded.code,
            Some(loaded),
        );
        if rp.lib_key.is_none()
            && let Some(menu) = bld.ui.widgets.get_mut(menu_ref.0)
        {
            menu.context_menu = tool_of(up);
        }
        xdrum_menus.insert(rp.widget_suffix.clone(), menu_ref);
    }

    // Emit stands, drums, pedal/state overlays, secondary art triggers,
    // hidden articulation audition buttons, and mic/bleed indicators.
    for rp in &resolved {
        let Some(loaded) = &rp.loaded else {
            continue;
        };
        let pos = rp.position;
        let drum = loaded.layout_drum;
        let (dw, dh) = (f64::from(loaded.frame_w), f64::from(loaded.frame_h));
        let drum_x = origin_x + f64::from(rp.coords[0]) - dw / 2.0;
        let drum_y = origin_y + f64::from(rp.coords[1]) - dh / 2.0;
        let bg_z = drum.background_z.unwrap_or(pos.background_z);
        let pos_opacity = if pos.opacity > 0 && pos.opacity < 100 {
            (pos.opacity as f32 / 100.0).clamp(0.05, 1.0)
        } else {
            1.0
        };
        let menu_ref = if rp.xpad_index.is_some() {
            xdrum_menus.get(&rp.widget_suffix).copied()
        } else {
            swap_menus.get(&pos.name.to_ascii_lowercase()).copied()
        };

        // Stand (non-interactive image behind or beside the drum).
        if let Some((stand_path, sw, sh)) = &loaded.stand {
            let sc = drum.stand_coords.unwrap_or(pos.stand_coords);
            let sz = drum.stand_z.unwrap_or(pos.stand_z);
            let stand_x = origin_x + f64::from(rp.coords[0] + sc[0]) - f64::from(*sw) / 2.0;
            let stand_y = drum_y + f64::from(sc[1]);
            let asset = bld.image_asset(stand_path, 1, Some((*sw, *sh)));
            let mut stand = ui::Widget::new(
                format!("stand_{}", rp.widget_suffix),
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
            stand.opacity = pos_opacity;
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
            format!("drum_{}", rp.widget_suffix),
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
        drum_w.opacity = pos_opacity;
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
            && let Some(hi_path) = rp.gfx.resolve(hi_stem, pos.angle, Some(&pos.kind))
            && let Some(hi_full) = prefix_lib_path(rp.lib_key.as_deref(), hi_path)
            && let Some((hw, hh)) = png_size(&hi_full)
        {
            let hi_asset = bld.image_asset(&hi_full, 1, Some((hw, hh)));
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
                velocity: velocity_from(loaded.primary_velocity),
            };
        }
        drum_w.context_menu = menu_ref;
        drum_w.tooltip = if let Some(lib_label) = &rp.lib_label {
            format!(
                "{} [{}] · {} (click to play, Shift-click softly, right-click for more)",
                loaded.pos_label, lib_label, loaded.drum_title
            )
        } else {
            format!(
                "{} · {} (click to play, Shift-click softly, right-click for more)",
                loaded.pos_label, loaded.drum_title
            )
        };
        bld.ui.widgets.push(drum_w);

        // Kick pedal / animation overlay (animated strip when multi-frame).
        if let Some((anim_path, aw, ah, frames)) = &loaded.pedal_overlay {
            let fh = *ah / (*frames).max(1);
            let ax = origin_x + f64::from(rp.coords[0] + drum.animation_coords[0])
                - f64::from(*aw) / 2.0;
            let ay = pedal_overlay_y(
                &pos.kind,
                drum_y,
                dh,
                f64::from(fh),
                drum.animation_coords[1],
            );
            let asset = bld.image_asset(anim_path, *frames, Some((*aw, fh)));
            let animated = *frames > 1;
            let kind = if animated {
                ui::Kind::Slider {
                    range: ui::Range {
                        min: 0.0,
                        max: 1.0,
                        default: 0.0,
                        step: None,
                    },
                    orientation: ui::Orientation::Vertical,
                }
            } else {
                ui::Kind::Image
            };
            let mut pedal = ui::Widget::new(
                format!("pedal_{}", rp.widget_suffix),
                page,
                ui::Rect {
                    x: ax,
                    y: ay,
                    width: f64::from(*aw),
                    height: f64::from(fh),
                },
                kind,
            );
            pedal.z = bg_z + 1;
            pedal.opacity = pos_opacity;
            pedal.intercepts_mouse = false;
            pedal.source_id = loaded.primary_key.map(i32::from);
            if animated {
                pedal.hide = ui::Parts {
                    background: true,
                    value: true,
                    title: true,
                    unit: true,
                };
                pedal.initial_value = 0.0;
                pedal.value = Some(ui::Value::Real(0.0));
                pedal.images.push(ui::ImageUse {
                    asset,
                    role: ui::Role::Strip,
                    frame: None,
                    part: 0,
                    inset: [0.0, 0.0],
                    strip_mode: ui::StripMode::Value,
                    hit_shape: ui::HitShape::Rect,
                });
            } else {
                pedal.images.push(ui::ImageUse {
                    asset,
                    role: ui::Role::Background,
                    frame: Some(0),
                    part: 0,
                    inset: [0.0, 0.0],
                    strip_mode: ui::StripMode::Fixed(0),
                    hit_shape: ui::HitShape::Rect,
                });
            }
            bld.ui.widgets.push(pedal);
        }

        // StateAnimation overlay (e.g., hi-hat footboard pedal, snare throw-off).
        // `StateAnimCoords` uses the same top-edge Y convention as `StandCoords`.
        if let Some((st_path, sw, sh, frames)) = &loaded.state_overlay {
            let fh = *sh / (*frames).max(1);
            let sx = origin_x + f64::from(rp.coords[0] + drum.state_anim_coords[0])
                - f64::from(*sw) / 2.0;
            let sy = drum_y + f64::from(drum.state_anim_coords[1]);
            let asset = bld.image_asset(st_path, *frames, Some((*sw, fh)));
            let animated = *frames > 1;
            let kind = if animated {
                ui::Kind::Slider {
                    range: ui::Range {
                        min: 0.0,
                        max: 1.0,
                        default: 0.0,
                        step: None,
                    },
                    orientation: ui::Orientation::Vertical,
                }
            } else {
                ui::Kind::Image
            };
            let mut state_w = ui::Widget::new(
                format!("state_{}", rp.widget_suffix),
                page,
                ui::Rect {
                    x: sx,
                    y: sy,
                    width: f64::from(*sw),
                    height: f64::from(fh),
                },
                kind,
            );
            state_w.z = bg_z + 1;
            state_w.opacity = pos_opacity;
            state_w.intercepts_mouse = false;
            state_w.source_id = loaded.primary_key.map(i32::from);
            if animated {
                state_w.hide = ui::Parts {
                    background: true,
                    value: true,
                    title: true,
                    unit: true,
                };
                state_w.initial_value = 0.0;
                state_w.value = Some(ui::Value::Real(0.0));
                state_w.images.push(ui::ImageUse {
                    asset,
                    role: ui::Role::Strip,
                    frame: None,
                    part: 0,
                    inset: [0.0, 0.0],
                    strip_mode: ui::StripMode::Value,
                    hit_shape: ui::HitShape::Rect,
                });
            } else {
                state_w.images.push(ui::ImageUse {
                    asset,
                    role: ui::Role::Background,
                    frame: Some(0),
                    part: 0,
                    inset: [0.0, 0.0],
                    strip_mode: ui::StripMode::Fixed(0),
                    hit_shape: ui::HitShape::Rect,
                });
            }
            bld.ui.widgets.push(state_w);
        }

        // Secondary focused articulation zones (e.g. ride bell) that sit on top
        // of the drum body with their own alpha-masked highlight.
        for sec in &loaded.secondary_zones {
            let hi_asset = bld.image_asset(&sec.hilite_path, 1, Some((sec.w, sec.h)));
            let mut zone = ui::Widget::new(
                format!("art_{}_{}", rp.widget_suffix, sec.pad),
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
            zone.opacity = pos_opacity;
            zone.hide.background = true;
            zone.hide.title = true;
            zone.images.push(ui::ImageUse {
                asset: hi_asset,
                role: ui::Role::Highlight,
                frame: Some(0),
                part: 0,
                inset: [0.0, 0.0],
                strip_mode: ui::StripMode::Fixed(0),
                hit_shape: ui::HitShape::Alpha {
                    threshold: SECONDARY_ALPHA,
                },
            });
            zone.binding = ui::Binding::Note {
                key: sec.key,
                velocity: velocity_from(sec.velocity),
            };
            zone.context_menu = menu_ref;
            zone.tooltip = format!(
                "{} · {} ({})",
                loaded.pos_label, loaded.drum_title, sec.label
            );
            bld.ui.widgets.push(zone);
        }

        // Per-articulation audition buttons linked to the swap tray entry via `context_menu`.
        for art_prev in &loaded.art_previews {
            let mut prev = ui::Widget::new(
                format!("preview_{}_{}", rp.widget_suffix, art_prev.pad),
                page,
                ui::Rect::new(0, 0, 1, 1),
                ui::Kind::Button { momentary: true },
            );
            prev.hidden = true;
            prev.intercepts_mouse = false;
            prev.context_menu = menu_ref;
            prev.text = art_prev.label.clone();
            prev.binding = ui::Binding::Note {
                key: art_prev.key,
                velocity: velocity_from(art_prev.velocity),
            };
            prev.tooltip = format!("{} · {}", loaded.pos_label, art_prev.label);
            bld.ui.widgets.push(prev);
        }

        push_adjusts(&mut bld, page, &rp.widget_suffix, &pos.name, loaded.adjust);

        // Mic & bleed indicator widgets linked to the swap tray entry via `context_menu`.
        let mut mic_ind = ui::Widget::new(
            format!("mic_ind_{}", rp.widget_suffix),
            page,
            ui::Rect::new(0, 0, 1, 1),
            ui::Kind::Menu {
                items: named_items(loaded.close_mics.iter().cloned()),
            },
        );
        mic_ind.hidden = true;
        mic_ind.intercepts_mouse = false;
        mic_ind.context_menu = menu_ref;
        mic_ind.text = loaded.pos_label.clone();
        mic_ind.value = Some(ui::Value::Integer(loaded.close_mics.len() as i32));
        mic_ind.value_text = Some(format!(
            "{} close · {} bleed",
            loaded.close_mics.len(),
            loaded.bleed_mics.len()
        ));
        mic_ind.tooltip = if loaded.close_mics.is_empty() {
            "No close mics assigned".to_owned()
        } else {
            format!("Close mics: {}", loaded.close_mics.join(", "))
        };
        bld.ui.widgets.push(mic_ind);

        let mut bleed_ind = ui::Widget::new(
            format!("bleed_ind_{}", rp.widget_suffix),
            page,
            ui::Rect::new(0, 0, 1, 1),
            ui::Kind::Label,
        );
        bleed_ind.hidden = true;
        bleed_ind.intercepts_mouse = false;
        bleed_ind.context_menu = menu_ref;
        let has_bleed = !loaded.bleed_mics.is_empty();
        bleed_ind.text = format!("{} Bleed", loaded.pos_label);
        bleed_ind.value = Some(ui::Value::Integer(i32::from(has_bleed)));
        bleed_ind.value_text = Some(if has_bleed {
            loaded.bleed_mics.join(", ")
        } else {
            "Bleed Off".to_owned()
        });
        bleed_ind.tooltip = if has_bleed {
            format!("Active bleed mics: {}", loaded.bleed_mics.join(", "))
        } else {
            "Bleed disabled or zero leak".to_owned()
        };
        bld.ui.widgets.push(bleed_ind);
    }

    // Populate key names and keybed colors from kit pads & instrumentgroups.
    populate_keybed(&mut bld.ui, kit, conf);

    bld.ui
}

#[allow(clippy::too_many_arguments)]
fn push_swap_menu(
    bld: &mut KitBuilder<'_>,
    page: ui::PageRef,
    widget_name: String,
    pos_name: &str,
    pos_label: &str,
    lib_label: Option<&str>,
    up: &Position,
    current_code: &str,
    preview_info: Option<&LoadedDrumView<'_>>,
) -> ui::WidgetRef {
    let mut items = Vec::with_capacity(up.drums.len() + 1);
    let mut rebuild_values = Vec::with_capacity(up.drums.len() + 1);
    let mut active_idx = up.drums.len() as i32; // default = Empty
    let mut active_title = "Empty".to_owned();

    for (idx, drum) in up.drums.iter().enumerate() {
        let title = if drum.title.is_empty() {
            drum.code.clone()
        } else {
            readable_title(&drum.title)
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

    let label_with_lib = match lib_label {
        Some(l) if !l.is_empty() => format!("{pos_label} ({l})"),
        _ => pos_label.to_owned(),
    };
    let mut menu = ui::Widget::new(
        widget_name,
        page,
        ui::Rect::new(0, 0, 1, 1),
        ui::Kind::Menu { items },
    );
    menu.hidden = true;
    menu.intercepts_mouse = false;
    menu.text = label_with_lib.clone();
    menu.value_text = Some(active_title.clone());
    menu.initial_value = f64::from(active_idx);
    menu.value = Some(ui::Value::Integer(active_idx));
    menu.binding = ui::Binding::Rebuild {
        option: format!("{DRUM_OPTION_PREFIX}{pos_name}"),
        value: current_code.to_owned(),
    };
    menu.rebuild_values = rebuild_values;
    menu.tooltip = match preview_info {
        Some(loaded) => format!(
            "{label_with_lib}: {active_title} · {} close · {} bleed · {} arts",
            loaded.close_mics.len(),
            loaded.bleed_mics.len(),
            loaded.art_previews.len()
        ),
        None => format!("{label_with_lib}: {active_title}"),
    };
    if let Some(loaded) = preview_info {
        let preview_asset = bld.image_asset(
            &loaded.main_path,
            loaded.main_frames,
            Some((loaded.frame_w, loaded.frame_h)),
        );
        menu.images.push(ui::ImageUse {
            asset: preview_asset,
            role: ui::Role::Background,
            frame: Some(0),
            part: 0,
            inset: [0.0, 0.0],
            strip_mode: ui::StripMode::Fixed(0),
            hit_shape: ui::HitShape::Rect,
        });
    }

    let menu_ref = ui::WidgetRef(bld.ui.widgets.len());
    bld.ui.widgets.push(menu);
    menu_ref
}

/// The hidden slider of one load-time number the inspector edits:
/// `(least, most, default)` in the option's own unit.
fn push_adjust(
    bld: &mut KitBuilder<'_>,
    page: ui::PageRef,
    (name, label): (&str, &str),
    option: String,
    value: f64,
    (min, max, default): (f64, f64, f64),
) {
    let mut w = ui::Widget::new(
        name,
        page,
        ui::Rect::new(0, 0, 1, 1),
        ui::Kind::Slider {
            range: ui::Range {
                min,
                max,
                default,
                step: None,
            },
            orientation: ui::Orientation::Horizontal,
        },
    );
    w.hidden = true;
    w.intercepts_mouse = false;
    w.text = label.to_owned();
    w.initial_value = default;
    w.value = Some(ui::Value::Real(value));
    w.binding = ui::Binding::Rebuild {
        option,
        value: value.to_string(),
    };
    bld.ui.widgets.push(w);
}

/// One drum's tune, bleed and decay, named `adjust_<what>_<suffix>`.
fn push_adjusts(
    bld: &mut KitBuilder<'_>,
    page: ui::PageRef,
    suffix: &str,
    position: &str,
    adjust: Adjust,
) {
    let plain = Adjust::default();
    for (what, label, prefix, value, range) in [
        (
            "tune",
            "Tune",
            TUNE_OPTION_PREFIX,
            adjust.tune,
            (-TUNE_LIMIT, TUNE_LIMIT, plain.tune),
        ),
        (
            "bleed",
            "Bleed",
            BLEED_OPTION_PREFIX,
            adjust.bleed,
            (0.0, 1.0, plain.bleed),
        ),
        // A take cannot ring longer than it was recorded.
        (
            "env",
            "Decay",
            ENV_OPTION_PREFIX,
            adjust.env,
            (ENV_LIMITS.0, 1.0, plain.env),
        ),
    ] {
        push_adjust(
            bld,
            page,
            (&format!("adjust_{what}_{suffix}"), label),
            format!("{prefix}{position}"),
            value,
            range,
        );
    }
}

fn named_items(names: impl IntoIterator<Item = String>) -> Vec<ui::MenuItem> {
    names
        .into_iter()
        .zip(0..)
        .map(|(text, value)| ui::MenuItem {
            text,
            value,
            visible: true,
        })
        .collect()
}

/// The hidden menu of the kit's sticks or beaters (`tool_<option>`); `None`
/// when the library has no choice of them.
fn push_tool_menu(
    bld: &mut KitBuilder<'_>,
    page: ui::PageRef,
    (label, option): (&str, &str),
    tools: &[(String, String)],
    current: Option<&str>,
) -> Option<ui::WidgetRef> {
    if tools.len() < 2 {
        return None;
    }
    // A name the library lacks plays its first tool, as the translator does.
    let at = current
        .and_then(|c| tools.iter().position(|(n, _)| n.eq_ignore_ascii_case(c)))
        .unwrap_or(0);
    let mut w = ui::Widget::new(
        format!("tool_{option}"),
        page,
        ui::Rect::new(0, 0, 1, 1),
        ui::Kind::Menu {
            items: named_items(tools.iter().map(|(n, _)| spaced(n))),
        },
    );
    w.hidden = true;
    w.intercepts_mouse = false;
    w.text = label.to_owned();
    w.initial_value = at as f64;
    w.value = i32::try_from(at).ok().map(ui::Value::Integer);
    w.rebuild_values = tools.iter().map(|(n, _)| n.clone()).collect();
    w.binding = ui::Binding::Rebuild {
        option: option.to_owned(),
        value: w.rebuild_values.get(at).cloned().unwrap_or_default(),
    };
    let r = ui::WidgetRef(bld.ui.widgets.len());
    bld.ui.widgets.push(w);
    Some(r)
}

/// `FeltMallets` as words.
fn spaced(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    let mut lower = false;
    for c in name.chars() {
        if c.is_uppercase() && lower {
            out.push(' ');
        }
        lower = c.is_lowercase();
        out.push(c);
    }
    out
}

/// A library's drum title as one reads it: `6.5x14" Ludwig` (its files write
/// `^` for the inch mark) is `6.5"×14" Ludwig`, and the `><` that marks a turned cymbal is a word.
fn readable_title(title: &str) -> String {
    let number = |s: &str| s.parse::<f64>().is_ok();
    let words: Vec<String> = title
        .split_whitespace()
        .map(
            |w| match w.strip_suffix(['^', '"']).and_then(|w| w.split_once('x')) {
                Some((a, b)) if number(a) && number(b) => format!("{a}\"×{b}\""),
                _ if w == "><" => "(turned)".to_owned(),
                _ => w.replace('^', "\""),
            },
        )
        .collect();
    words.join(" ")
}

/// What to call `pad`: the library's title, else its take's articulation
/// code in words, else its own name.
fn articulation_label(up: Option<&Position>, pad: &str) -> String {
    let def = up.and_then(|u| u.pads.iter().find(|p| p.name.eq_ignore_ascii_case(pad)));
    if let Some(title) = def.and_then(|p| p.title.clone()).filter(|t| !t.is_empty()) {
        return title;
    }
    let code = def.and_then(|p| p.art.as_deref()).unwrap_or_default();
    let word = match code.split('_').next().unwrap_or_default() {
        "FH" => "Hit",
        "FO" | "PU" => "Edge",
        "FX" => "Rimshot",
        "SS" => "Sidestick",
        "RO" => "Rim Only",
        "MT" => "Muted",
        "FL" => "Flam",
        "GR" => "Roll",
        "RF" => "Ruff",
        "VV" => "Swirl",
        "CR" => "Crash",
        "RD" => "Bow",
        "BL" => "Bell",
        "CL" => "Closed",
        _ => return pad.to_owned(),
    };
    word.to_owned()
}

/// Aggregated metadata for one SD3 swap tray slot so the UI swap tray can
/// render thumbnails (`preview_asset`), per-articulation preview triggers
/// (`preview_*`), and mic/bleed badges (`mic_ind_*`, `bleed_ind_*`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwapTraySlot {
    pub menu: ui::WidgetRef,
    pub preview_asset: Option<ui::AssetRef>,
    pub previews: Vec<ui::WidgetRef>,
    pub mic_indicator: Option<ui::WidgetRef>,
    pub bleed_indicator: Option<ui::WidgetRef>,
}

/// Collects all swap-tray slots and their linked preview/mic/bleed widgets from
/// a Toontrack kit [`ui::Interface`].
#[must_use]
pub fn swap_tray_slots(iface: &ui::Interface) -> Vec<SwapTraySlot> {
    let mut slots = Vec::new();
    for (idx, w) in iface.widgets.iter().enumerate() {
        if !matches!(w.kind, ui::Kind::Menu { .. })
            || !matches!(w.binding, ui::Binding::Rebuild { .. })
        {
            continue;
        }
        let menu_ref = ui::WidgetRef(idx);
        let preview_asset = w.image(ui::Role::Background);
        let mut previews = Vec::new();
        let mut mic_indicator = None;
        let mut bleed_indicator = None;
        for (c_idx, cw) in iface.widgets.iter().enumerate() {
            if cw.context_menu != Some(menu_ref) {
                continue;
            }
            if cw.name.starts_with("preview_") {
                previews.push(ui::WidgetRef(c_idx));
            } else if cw.name.starts_with("mic_ind_") {
                mic_indicator = Some(ui::WidgetRef(c_idx));
            } else if cw.name.starts_with("bleed_ind_") {
                bleed_indicator = Some(ui::WidgetRef(c_idx));
            }
        }
        slots.push(SwapTraySlot {
            menu: menu_ref,
            preview_asset,
            previews,
            mic_indicator,
            bleed_indicator,
        });
    }
    slots
}

/// Drives SD3 animated filmstrip overlays (`pedal_*` from active MIDI hit notes
/// and `state_*` from continuous controller state such as CC4 hi-hat openness).
/// Returns widget indices whose strip value changed.
pub fn animate_kit(
    iface: &mut ui::Interface,
    active_notes: &[u8],
    cc4_openness: Option<f64>,
) -> Vec<usize> {
    if iface.source != ui::Source::Kit {
        return Vec::new();
    }
    let mut changed = Vec::new();
    for (idx, w) in iface.widgets.iter_mut().enumerate() {
        let is_strip = w
            .images
            .iter()
            .any(|i| i.role == ui::Role::Strip && i.strip_mode == ui::StripMode::Value);
        if !is_strip {
            continue;
        }
        if w.name.starts_with("pedal_") {
            let hit = w
                .source_id
                .and_then(|id| u8::try_from(id).ok())
                .is_some_and(|key| active_notes.contains(&key));
            let target = if hit { 1.0 } else { 0.0 };
            if w.value != Some(ui::Value::Real(target)) {
                w.value = Some(ui::Value::Real(target));
                changed.push(idx);
            }
        } else if let Some(suffix) = w.name.strip_prefix("state_")
            && {
                let low = suffix.to_ascii_lowercase();
                low.contains("hat") || low.contains("hh") || low.contains("pedal")
            }
            && let Some(openness) = cc4_openness
        {
            let target = openness.clamp(0.0, 1.0);
            let prev = match w.value {
                Some(ui::Value::Real(v)) => v,
                _ => w.initial_value,
            };
            if (prev - target).abs() > 1e-4 {
                w.value = Some(ui::Value::Real(target));
                changed.push(idx);
            }
        }
    }
    changed
}

/// Sets a smooth hit-decay envelope (`0.0..=1.0`) on a named SD3 `pedal_*`
/// animated strip widget, returning its widget index if updated.
pub fn set_hit_envelope(
    iface: &mut ui::Interface,
    widget_suffix: &str,
    amount: f64,
) -> Option<usize> {
    let target_name = format!("pedal_{widget_suffix}");
    let idx = iface.widgets.iter().position(|w| w.name == target_name)?;
    let w = iface.widgets.get_mut(idx)?;
    let clamped = amount.clamp(0.0, 1.0);
    let prev = match w.value {
        Some(ui::Value::Real(v)) => v,
        _ => w.initial_value,
    };
    if (prev - clamped).abs() <= 1e-4 {
        return None;
    }
    w.value = Some(ui::Value::Real(clamped));
    Some(idx)
}

fn velocity_from(vel: f32) -> ui::VelocityFrom {
    if vel > 0.0 && vel < 0.99 {
        ui::VelocityFrom::Fixed((vel * 127.0).round().clamp(1.0, 127.0) as u8)
    } else {
        ui::VelocityFrom::Center
    }
}

fn prefix_lib_path(lib_key: Option<&str>, rel: &str) -> Option<String> {
    match lib_key {
        Some(k) => Some(format!("ext/{k}/{rel}")),
        None => Some(rel.to_owned()),
    }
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
}

struct SecondaryZone {
    pad: String,
    label: String,
    hilite_path: String,
    offset: [i32; 2],
    w: u32,
    h: u32,
    key: u8,
    velocity: f32,
}

struct ArtPreview {
    pad: String,
    label: String,
    key: u8,
    velocity: f32,
}

struct LoadedDrumView<'a> {
    code: String,
    layout_drum: &'a LayoutDrum,
    pos_label: String,
    drum_title: String,
    main_path: String,
    main_frames: u32,
    frame_w: u32,
    frame_h: u32,
    stand: Option<(String, u32, u32)>,
    pedal_overlay: Option<(String, u32, u32, u32)>,
    state_overlay: Option<(String, u32, u32, u32)>,
    primary_key: Option<u8>,
    primary_velocity: f32,
    secondary_zones: Vec<SecondaryZone>,
    art_previews: Vec<ArtPreview>,
    close_mics: Vec<String>,
    bleed_mics: Vec<String>,
    adjust: Adjust,
}

struct ResolvedPosition<'a> {
    position: &'a LayoutPosition,
    gfx: &'a GraphicsIndex,
    lib_key: Option<String>,
    lib_label: Option<String>,
    xpad_index: Option<u32>,
    widget_suffix: String,
    coords: [i32; 2],
    loaded: Option<LoadedDrumView<'a>>,
}

fn position_label(lp: &LayoutPosition, up: &Position) -> String {
    up.description
        .as_deref()
        .filter(|s| !s.is_empty())
        .map_or_else(|| lp.name.clone(), str::to_owned)
}

fn resolve_primary_position<'a>(
    lp: &'a LayoutPosition,
    conf: &LibraryConf,
    kit: &Kit,
    gfx: &'a GraphicsIndex,
    png_size: &dyn Fn(&str) -> Option<(u32, u32)>,
    opaque: &dyn Fn(&str, u32) -> Option<u64>,
) -> ResolvedPosition<'a> {
    let found = kit
        .positions
        .iter()
        .enumerate()
        .find(|(_, p)| p.xpad_index.is_none() && p.name.eq_ignore_ascii_case(&lp.name));
    let Some((pos_idx, kit_pos)) = found else {
        return ResolvedPosition {
            position: lp,
            gfx,
            lib_key: None,
            lib_label: None,
            xpad_index: None,
            widget_suffix: lp.name.clone(),
            coords: lp.coords,
            loaded: None,
        };
    };
    let loaded = load_drum_view(lp, pos_idx, kit_pos, conf, kit, gfx, None, png_size, opaque);
    ResolvedPosition {
        position: lp,
        gfx,
        lib_key: None,
        lib_label: None,
        xpad_index: None,
        widget_suffix: lp.name.clone(),
        coords: lp.coords,
        loaded,
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_xdrum_positions<'a>(
    conf: &LibraryConf,
    kit: &Kit,
    layout: &'a KitLayout,
    gfx: &'a GraphicsIndex,
    extra_libs: &'a ExtraGraphics,
    occupied: &[[i32; 2]],
    png_size: &dyn Fn(&str) -> Option<(u32, u32)>,
    opaque: &dyn Fn(&str, u32) -> Option<u64>,
) -> Vec<ResolvedPosition<'a>> {
    let mut out = Vec::new();
    let mut used_coords = occupied.to_vec();
    for (pos_idx, kit_pos) in kit.positions.iter().enumerate() {
        let is_primary_matched = kit_pos.xpad_index.is_none()
            && layout
                .positions
                .iter()
                .any(|lp| lp.name.eq_ignore_ascii_case(&kit_pos.name));
        if is_primary_matched {
            continue;
        }
        let lib_key = kit_pos.soundlib.as_deref().map(str::to_ascii_lowercase);
        let (src_conf, src_layout, src_gfx, active_key, lib_label) = match lib_key
            .as_deref()
            .and_then(|k| extra_libs.get(k).map(|v| (k, v)))
        {
            Some((k, (etitle, ec, el, eg))) => (
                ec,
                el.as_ref().unwrap_or(layout),
                eg,
                Some(k.to_owned()),
                Some(if etitle.is_empty() {
                    k.to_ascii_uppercase()
                } else {
                    etitle.clone()
                }),
            ),
            None => (conf, layout, gfx, None, None),
        };
        let Some(lp) = src_layout
            .positions
            .iter()
            .find(|lp| lp.name.eq_ignore_ascii_case(&kit_pos.name))
            .or_else(|| layout.positions.first())
        else {
            continue;
        };
        let loaded = load_drum_view(
            lp,
            pos_idx,
            kit_pos,
            src_conf,
            kit,
            src_gfx,
            active_key.as_deref(),
            png_size,
            opaque,
        );
        let Some(loaded) = loaded else {
            continue;
        };
        let mut coords = lp.coords;
        let collides = |c: [i32; 2], list: &[[i32; 2]]| {
            list.iter()
                .any(|o| (o[0] - c[0]).abs() < 40 && (o[1] - c[1]).abs() < 40)
        };
        if collides(coords, &used_coords) {
            let slot_n = out.len() as i32;
            let sign = if slot_n % 2 == 0 { 1 } else { -1 };
            let step = (slot_n / 2) + 1;
            coords = [sign * (220 + step * 110), -90 + (step % 2) * 120];
        }
        used_coords.push(coords);
        let xp_id = kit_pos.xpad_index.unwrap_or(pos_idx as u32);
        let suffix = format!("x_{xp_id}_{}", kit_pos.name);
        out.push(ResolvedPosition {
            position: lp,
            gfx: src_gfx,
            lib_key: active_key,
            lib_label,
            xpad_index: Some(xp_id),
            widget_suffix: suffix,
            coords,
            loaded: Some(loaded),
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn load_drum_view<'a>(
    lp: &'a LayoutPosition,
    pos_idx: usize,
    kit_pos: &KitPosition,
    conf: &LibraryConf,
    kit: &Kit,
    gfx: &GraphicsIndex,
    lib_key: Option<&str>,
    png_size: &dyn Fn(&str) -> Option<(u32, u32)>,
    opaque: &dyn Fn(&str, u32) -> Option<u64>,
) -> Option<LoadedDrumView<'a>> {
    let layout_drum = lp
        .drum(&kit_pos.code)
        .or_else(|| lp.drums.iter().find(|d| !d.is_empty()))?;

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
        .map(|d| readable_title(&d.title))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| kit_pos.code.clone());

    let (main_rel, is_anim) = if let Some(bg) = &layout_drum.background
        && let Some(p) = gfx.resolve(bg, lp.angle, Some(&lp.kind))
    {
        (p.to_owned(), false)
    } else if let Some(anim) = layout_drum.animations.first()
        && let Some(p) = gfx.resolve(anim, lp.angle, Some(&lp.kind))
    {
        (p.to_owned(), true)
    } else {
        return None;
    };
    let main_path = prefix_lib_path(lib_key, &main_rel)?;

    let (img_w, img_h) = png_size(&main_path)?;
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
        .and_then(|s| gfx.resolve_stand(s, lp.angle, &lp.name))
        .and_then(|p| prefix_lib_path(lib_key, p))
        .and_then(|p| {
            let (sw, sh) = png_size(&p)?;
            Some((p, sw, sh))
        });

    let pedal_overlay = if !is_anim {
        layout_drum
            .animations
            .first()
            .and_then(|a| gfx.resolve(a, lp.angle, Some(&lp.kind)))
            .and_then(|p| prefix_lib_path(lib_key, p))
            .and_then(|p| {
                let (aw, ah) = png_size(&p)?;
                let frames = animation_frames(&lp.kind, aw, ah);
                Some((p, aw, ah, frames))
            })
    } else {
        None
    };

    let state_overlay = layout_drum
        .state_animation
        .as_deref()
        .and_then(|s| gfx.resolve(s, lp.angle, Some(&lp.kind)))
        .and_then(|p| prefix_lib_path(lib_key, p))
        .and_then(|p| {
            let (sw, sh) = png_size(&p)?;
            let frames = animation_frames(&lp.kind, sw, sh);
            Some((p, sw, sh, frames))
        });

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

    let primary_art = layout_drum.arts.first();
    let primary_key = layout_drum
        .arts
        .iter()
        .find_map(|a| pad_key(&a.pad))
        .or_else(|| pos_pads.iter().find_map(|p| pick_pad_key(p, &mainkeys)));
    let primary_velocity = primary_art.map_or(1.0, |a| a.velocity);

    // Emit a secondary articulation zone (ride bell, snare sidestick) only
    // when its highlight marks a focused part of the drum: fewer than half
    // the opaque pixels of one drum frame. A highlight that covers the whole
    // head would shadow the main hit. The hilite picture may be as large as
    // the drum frame, so its size says nothing; its alpha does.
    // Lazily decode `main_path` only when a drum actually has a candidate
    // secondary highlight, avoiding unnecessary PNG decodes for single-art drums.
    let mut drum_opaque: Option<Option<u64>> = None;
    let mut secondary_zones = Vec::new();
    for art in layout_drum.arts.iter().skip(1) {
        let Some(key) = pad_key(&art.pad) else {
            continue;
        };
        let Some(hi_stem) = &art.hilite else {
            continue;
        };
        let Some(hi_rel) = gfx.resolve(hi_stem, lp.angle, Some(&lp.kind)) else {
            continue;
        };
        let Some(hi_path) = prefix_lib_path(lib_key, hi_rel) else {
            continue;
        };
        let Some((hw, hh)) = png_size(&hi_path) else {
            continue;
        };
        let base_opaque = *drum_opaque.get_or_insert_with(|| opaque(&main_path, frame_h));
        let focused = base_opaque
            .zip(opaque(&hi_path, hh))
            .is_some_and(|(drum, hilite)| hilite > 0 && hilite * 2 < drum);
        if !focused {
            continue;
        }
        let offset = if art.hilite_coords != [0, 0] {
            art.hilite_coords
        } else {
            art.hit_area_coords
        };
        let label = articulation_label(up, &art.pad);
        secondary_zones.push(SecondaryZone {
            pad: art.pad.clone(),
            label,
            hilite_path: hi_path,
            offset,
            w: hw,
            h: hh,
            key,
            velocity: art.velocity,
        });
    }

    // Build per-articulation preview triggers for every sounding pad in this position.
    let mut art_previews = Vec::with_capacity(pos_pads.len());
    for pad in &pos_pads {
        let Some(key) = pick_pad_key(pad, &mainkeys) else {
            continue;
        };
        let vel = layout_drum
            .arts
            .iter()
            .find(|a| a.pad.eq_ignore_ascii_case(&pad.name))
            .map_or(1.0, |a| a.velocity);
        let label = articulation_label(up, &pad.name);
        art_previews.push(ArtPreview {
            pad: pad.name.clone(),
            label,
            key,
            velocity: vel,
        });
    }

    // Collect close mics and active bleed mics from usage + mixer channels.
    let mut close_set = BTreeSet::new();
    for m in &kit_pos.close {
        close_set.insert(m.clone());
    }
    for pad in &pos_pads {
        if let Some(cm) = &pad.laws.closemic {
            for m in cm {
                close_set.insert(m.clone());
            }
        }
    }
    let mut bleed_set = BTreeSet::new();
    for ch in &kit.mixer.channels {
        if close_set.iter().any(|c| c.eq_ignore_ascii_case(&ch.name)) {
            continue;
        }
        let used = kit_pos.usage.as_ref().is_none_or(|u| {
            u.uses_any(&[
                ch.name.as_str(),
                ch.name.strip_suffix('R').unwrap_or(ch.name.as_str()),
            ])
        });
        if used && !ch.nobleed && ch.leakvol > 0.0 && !ch.mute {
            bleed_set.insert(ch.name.clone());
        }
    }

    Some(LoadedDrumView {
        code: kit_pos.code.clone(),
        layout_drum,
        pos_label,
        drum_title,
        main_path,
        main_frames,
        frame_w,
        frame_h,
        stand,
        pedal_overlay,
        state_overlay,
        primary_key,
        primary_velocity,
        secondary_zones,
        art_previews,
        close_mics: close_set.into_iter().collect(),
        bleed_mics: bleed_set.into_iter().collect(),
        adjust: kit_pos.adjust,
    })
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

/// Computes the top-left Y coordinate of a secondary animation overlay drawn on
/// top of a static drum background.
///
/// For `Kick` positions (`SL-Avatar` `1822GMS`/`1424GMS`, `488×402` background
/// with 95 px transparent bottom margin and `164 px` / `200 px` pedal frames),
/// the pedal animation aligns flush with the bottom of the kick background
/// (`drum_y + dh - fh`), seating the hoop clamp squarely on the bottom rim.
fn pedal_overlay_y(kind: &str, drum_y: f64, dh: f64, fh: f64, anim_y: i32) -> f64 {
    if kind.eq_ignore_ascii_case("Kick") {
        drum_y + dh - fh
    } else {
        drum_y + (dh - fh) / 2.0 + f64::from(anim_y)
    }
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
        let px = f64::from(rp.coords[0]);
        let py = f64::from(rp.coords[1]);
        if let Some(loaded) = &rp.loaded {
            let (dw, dh) = (f64::from(loaded.frame_w), f64::from(loaded.frame_h));
            let (hw, hh) = (dw / 2.0, dh / 2.0);
            let drum_top = py - hh;
            min_x = min_x.min(px - hw);
            max_x = max_x.max(px + hw);
            min_y = min_y.min(drum_top);
            max_y = max_y.max(py + hh);
            if let Some((_, sw, sh)) = &loaded.stand {
                let sc = loaded
                    .layout_drum
                    .stand_coords
                    .unwrap_or(rp.position.stand_coords);
                let shw = f64::from(*sw) / 2.0;
                let st_top = drum_top + f64::from(sc[1]);
                min_x = min_x.min(px + f64::from(sc[0]) - shw);
                max_x = max_x.max(px + f64::from(sc[0]) + shw);
                min_y = min_y.min(st_top);
                max_y = max_y.max(st_top + f64::from(*sh));
            }
            if let Some((_, aw, ah, frames)) = &loaded.pedal_overlay {
                let fh = f64::from(*ah / (*frames).max(1));
                let ac = loaded.layout_drum.animation_coords;
                let ahw = f64::from(*aw) / 2.0;
                let ay = pedal_overlay_y(&rp.position.kind, drum_top, dh, fh, ac[1]);
                min_x = min_x.min(px + f64::from(ac[0]) - ahw);
                max_x = max_x.max(px + f64::from(ac[0]) + ahw);
                min_y = min_y.min(ay);
                max_y = max_y.max(ay + fh);
            }
            if let Some((_, sw, sh, frames)) = &loaded.state_overlay {
                let fh = f64::from(*sh / (*frames).max(1));
                let sac = loaded.layout_drum.state_anim_coords;
                let shw = f64::from(*sw) / 2.0;
                let sy = drum_top + f64::from(sac[1]);
                min_x = min_x.min(px + f64::from(sac[0]) - shw);
                max_x = max_x.max(px + f64::from(sac[0]) + shw);
                min_y = min_y.min(sy);
                max_y = max_y.max(sy + fh);
            }
        } else {
            min_x = min_x.min(px);
            max_x = max_x.max(px);
            min_y = min_y.min(py);
            max_y = max_y.max(py);
        }
    }

    // Each axis: the kit and its margin, centred on the kit, inside the picture.
    let span = |min: f64, max: f64, pad: f64, least: f64, size: f64| {
        let len = (max - min + 2.0 * pad).max(least).min(size);
        let from = ((min + max - len) / 2.0).clamp(0.0, size - len);
        (from.round(), len.round())
    };
    let (left, width) = span(cx + min_x, cx + max_x, PAD_X, MIN_VIEW_W, bg_w);
    let (top, height) = span(cy + min_y, cy + max_y, PAD_Y, MIN_VIEW_H, bg_h);
    (left, top, width, height)
}

fn populate_keybed(tree: &mut ui::Interface, kit: &Kit, conf: &LibraryConf) {
    let mut seen: HashMap<u8, String> = HashMap::new();
    for pad in &kit.pads {
        if pad.laws.nosound == Some(true) || pad.notes.is_empty() {
            continue;
        }
        let pos_name = kit
            .positions
            .get(pad.position)
            .map_or("", |p| p.name.as_str());
        let up = conf
            .uber
            .positions
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(pos_name));
        let drum = up
            .and_then(|u| u.description.as_deref())
            .filter(|d| !d.is_empty())
            .unwrap_or(pos_name);
        let label = articulation_label(up, &pad.name);
        for &note in &pad.notes {
            seen.entry(note)
                .or_insert_with(|| format!("{drum}: {label}"));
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

/// Reads width and height from raw PNG IHDR bytes without decoding pixels.
fn read_png_size_bytes(bytes: &[u8]) -> Option<(u32, u32)> {
    let hdr = bytes.get(..24)?;
    if hdr.get(..8) != Some(b"\x89PNG\r\n\x1a\n".as_slice())
        || hdr.get(12..16) != Some(b"IHDR".as_slice())
    {
        return None;
    }
    let w = u32::from_be_bytes([*hdr.get(16)?, *hdr.get(17)?, *hdr.get(18)?, *hdr.get(19)?]);
    let h = u32::from_be_bytes([*hdr.get(20)?, *hdr.get(21)?, *hdr.get(22)?, *hdr.get(23)?]);
    (w > 0 && h > 0).then_some((w, h))
}

/// Counts the pixels in the top `rows` rows of raw PNG bytes whose alpha is at
/// least [`SECONDARY_ALPHA`] (every pixel of a picture without alpha).
fn read_png_opaque_bytes(bytes: &[u8], rows: u32) -> Option<u64> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (color, _) = reader.output_color_type();
    let channels = color.samples();
    let alpha = match color {
        png::ColorType::Rgba | png::ColorType::GrayscaleAlpha => Some(channels - 1),
        _ => None,
    };
    let mut count = 0u64;
    for _ in 0..rows {
        let Ok(Some(row)) = reader.next_row() else {
            break;
        };
        let pixels = row.data().chunks_exact(channels);
        count += match alpha {
            Some(a) => pixels
                .filter(|p| p.get(a).is_some_and(|&v| v >= SECONDARY_ALPHA))
                .count() as u64,
            None => pixels.count() as u64,
        };
    }
    Some(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_format_toontrack::config::{self, Unknowns};
    use kontra_format_toontrack::layout;
    use kontra_format_toontrack::text::parse;

    fn synthetic_fixture() -> (LibraryConf, Kit, KitLayout, GraphicsIndex) {
        fixture_with(&[])
    }

    /// The synthetic kit, with extra snare articulations `(pad, note, hilite)`
    /// whose highlight pictures live at `GraphicsV3/Snare/<hilite>.png`.
    fn fixture_with(
        snare_arts: &[(&str, u8, &str)],
    ) -> (LibraryConf, Kit, KitLayout, GraphicsIndex) {
        let pads: String = snare_arts
            .iter()
            .map(|(pad, _, _)| format!("            {pad} FH_{pad} {pad}\n"))
            .collect();
        let aliases: String = snare_arts
            .iter()
            .map(|(pad, note, _)| format!("alias {pad} {note}\n"))
            .collect();
        let notes: String = snare_arts
            .iter()
            .map(|(_, note, _)| format!(" note {note}"))
            .collect();
        let arts: String = snare_arts
            .iter()
            .map(|(pad, _, hilite)| {
                format!("        Art {pad} {{\n            Hilite \"{hilite}\"\n            Velocity 1\n        }}\n")
            })
            .collect();
        let mut u = Unknowns::default();
        let uber = config::uber(
            &parse(
                &r#"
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
"#
                .replace(
                    "snareR FH_R Center\n",
                    &format!("snareR FH_R Center\n{pads}"),
                ),
            )
            .unwrap(),
            &mut u,
        );
        let padconf = config::padconf(
            &parse(&format!("alias kickR 36 35\nalias snareR 38 40\n{aliases}")).unwrap(),
            &mut u,
        );
        let instrument_groups = config::instrument_groups(
            &parse(
                &r#"
name "Kick" { mainkey 36 note 35 note 36 }
name "Snare" { mainkey 38 note 38 note 40 }
"#
                .replace("note 40", &format!("note 40{notes}")),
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
            &r#"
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
"#
            .replace(
                "GenerateHiliteValue 40\n            Velocity 1\n        }\n",
                &format!("GenerateHiliteValue 40\n            Velocity 1\n        }}\n{arts}"),
            ),
        )
        .unwrap();
        let paths: Vec<String> = [
            "GraphicsV3/Background.png",
            "GraphicsV3/Kick/Kick1_C.png",
            "GraphicsV3/Kick/KickHi_C.png",
            "GraphicsV3/Snare/Snare1.png",
            "GraphicsV3/Stand/SnareStand.png",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain(
            snare_arts
                .iter()
                .map(|(_, _, hilite)| format!("GraphicsV3/Snare/{hilite}.png")),
        )
        .collect();
        let gfx = GraphicsIndex::from_paths("GraphicsV3", paths.iter().map(String::as_str));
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
        let tree = build(&conf, &kit, &kl, &gfx, &size, &|_, _| None);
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
    fn titles_and_articulations_read_as_words() {
        for (raw, want) in [
            (
                "6.5x14^ Ludwig Black Beauty",
                "6.5\"×14\" Ludwig Black Beauty",
            ),
            ("18x22\" GMS", "18\"×22\" GMS"),
            ("21^ Sabian Dry Ride ><", "21\" Sabian Dry Ride (turned)"),
            ("Max Mix", "Max Mix"),
        ] {
            assert_eq!(readable_title(raw), want);
        }
        assert_eq!(spaced("FeltMallets"), "Felt Mallets");
        let (mut conf, ..) = synthetic_fixture();
        let snare = &mut conf.uber.positions[1];
        assert_eq!(articulation_label(Some(snare), "snareR"), "Center");
        snare.pads[0].title = None;
        snare.pads[0].art = Some("FO_L".into());
        assert_eq!(articulation_label(Some(snare), "snareR"), "Edge");
        assert_eq!(articulation_label(None, "snareR"), "snareR");
    }

    /// Each drum carries its numbers at the overrides in force, and its swap
    /// menu links the tools it can be played with.
    #[test]
    fn drums_carry_their_adjustments_and_tools() {
        let (mut conf, _, kl, gfx) = synthetic_fixture();
        conf.uber.sticks.push(("FeltMallets".into(), "FM".into()));
        let options = [
            ("tune.Snare", "-3"),
            ("bleed.Snare", "off"),
            ("env.Snare", "0.5"),
            ("bleed.global", "0.75"),
            ("sticks", "FeltMallets"),
        ];
        let options = options.map(|(k, v)| (k.to_owned(), v.to_owned())).into();
        let mut preset = config::preset(
            &parse("drums {\nsticks \"Drumsticks\"\nKick K1\nSnare S1\n}\n").unwrap(),
            &mut Unknowns::default(),
        );
        kontra_format_toontrack::kit::apply_overrides(&mut preset, &options);
        let kit = kontra_format_toontrack::kit::build(&conf, &preset);
        let size = |_: &str| Some((300, 240));
        let tree = build(&conf, &kit, &kl, &gfx, &size, &|_, _| None);
        tree.validate().unwrap();
        let named = |name: &str| tree.widgets.iter().find(|w| w.name == name).unwrap();
        for (name, want) in [
            ("adjust_tune_Snare", -3.0),
            ("adjust_bleed_Snare", 0.0),
            ("adjust_env_Snare", 0.5),
            ("adjust_tune_Kick", 0.0),
            ("adjust_bleed_all", 0.75),
        ] {
            assert_eq!(named(name).number(), want, "{name}");
            assert!(named(name).hidden);
        }
        let tool = named("swap_Snare").context_menu.unwrap();
        let sticks = &tree.widgets[tool.0];
        assert_eq!(sticks.name, "tool_sticks");
        assert_eq!(
            sticks.rebuild_values[sticks.number() as usize],
            "FeltMallets"
        );
        // One beater is no choice.
        assert_eq!(named("swap_Kick").context_menu, None);
    }

    #[test]
    fn secondary_articulations_get_zones_only_where_their_highlight_is_focused() {
        // Both highlights are full-frame pictures, as SD3 ships the snare
        // sidestick: only their opaque pixels tell a focused spot from a
        // highlight that covers the whole head.
        let arts = [("snareSL", 37, "SideHi"), ("snareRS", 39, "RimHi")];
        let (conf, kit, kl, gfx) = fixture_with(&arts);
        let frame = (300u32, 240u32);
        let size = |p: &str| match p {
            "GraphicsV3/Background.png" => Some((2000, 1379)),
            "GraphicsV3/Kick/Kick1_C.png" => Some((400, 320)),
            "GraphicsV3/Stand/SnareStand.png" => Some((200, 300)),
            p if p.starts_with("GraphicsV3/Snare/") => Some(frame),
            _ => None,
        };
        let drum = u64::from(frame.0) * u64::from(frame.1);
        // The sidestick lights a tenth of the drum, the rim shot all of it.
        let lit = |p: &str| match p {
            "GraphicsV3/Snare/SideHi.png" => Some(drum / 10),
            _ => Some(drum),
        };
        let opaque = |p: &str, rows: u32| lit(p).map(|n| n * u64::from(rows) / u64::from(frame.1));
        let tree = build(&conf, &kit, &kl, &gfx, &size, &opaque);
        tree.validate().unwrap();

        let zone = |pad: &str| {
            tree.widgets
                .iter()
                .find(|w| w.name == format!("art_Snare_{pad}"))
        };
        let side = zone("snareSL").expect("a focused sidestick highlight is clickable");
        assert_eq!(
            side.binding,
            ui::Binding::Note {
                key: arts[0].1,
                velocity: ui::VelocityFrom::Center,
            }
        );
        assert!(
            zone("snareRS").is_none(),
            "a highlight covering the whole head must not shadow the main hit"
        );
    }

    #[test]
    fn real_avatar_kit_view_maps_every_loaded_position_to_a_sounding_pad() {
        let Some(preset) = kontra_format_toontrack::format::installed_library("SL-Avatar")
            .map(|dir| dir.join("SampleProjs/EZDrummer.s20"))
            .filter(|p| p.is_file())
        else {
            // silent-skip-ok: installed SL-Avatar SDX library is not in CI
            return;
        };
        let preset = preset.as_path();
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
            .filter(|w| {
                matches!(&w.binding, ui::Binding::Rebuild { option, .. }
                    if option.starts_with(DRUM_OPTION_PREFIX))
            })
            .collect();
        assert_eq!(swaps.len(), 19, "all 19 Avatar positions get swap menus");
        for sw in &swaps {
            assert!(
                sw.value_text.is_some(),
                "swap menu {} missing value_text",
                sw.name
            );
        }
        assert!(
            tree.widgets.iter().any(|w| w.name.starts_with("preview_")),
            "Avatar kit must emit articulation preview triggers"
        );
        assert!(
            tree.widgets.iter().any(|w| w.name.starts_with("mic_ind_"))
                && tree
                    .widgets
                    .iter()
                    .any(|w| w.name.starts_with("bleed_ind_")),
            "Avatar kit must emit close/bleed mic indicator widgets"
        );
        // Real SL-Avatar geometry checks: kick pedal bottom-flush (ay_rel == 238),
        // hi-hat footboard at drum_y + 224, and Cowbell fallback stand resolved.
        let kick = tree.widgets.iter().find(|w| w.name == "drum_Kick").unwrap();
        let pedal = tree
            .widgets
            .iter()
            .find(|w| w.name == "pedal_Kick")
            .expect("Avatar kick pedal overlay");
        assert_eq!(pedal.rect.y - kick.rect.y, 238.0);
        let hats = tree.widgets.iter().find(|w| w.name == "drum_Hats").unwrap();
        let state = tree
            .widgets
            .iter()
            .find(|w| w.name == "state_Hats")
            .expect("Avatar hi-hat PedalAnimation overlay");
        assert_eq!(state.rect.y - hats.rect.y, 224.0);
        assert!(
            tree.widgets.iter().any(|w| w.name == "stand_Cowbell"),
            "Avatar Cowbell must resolve fallback stand Cowbell-Stativ.png"
        );
        let arts: Vec<&str> = tree
            .widgets
            .iter()
            .filter_map(|w| w.name.strip_prefix("art_"))
            .collect();
        assert!(
            arts.iter().any(|a| a.ends_with("snareSL")),
            "the snare sidestick is clickable: {arts:?}"
        );
    }

    #[test]
    fn kit_view_xdrum_swap_artwork_velocity_opacity_state_anim_and_bleed_parity() {
        let (mut conf, mut kit, mut layout_main, _gfx) =
            fixture_with(&[("snareSL", 37, "14LBB1-Rim")]);
        let gfx = GraphicsIndex::from_paths(
            "GraphicsV3",
            [
                "GraphicsV3/Background.png",
                "GraphicsV3/Kick/Kick1_C.png",
                "GraphicsV3/Kick/KickHi_C.png",
                "GraphicsV3/Snare/Snare1.png",
                "GraphicsV3/Snare/14LBB1-State.png",
                "GraphicsV3/Snare/14LBB1-Rim.png",
                "GraphicsV3/Stand/SnareStand.png",
            ],
        );
        layout_main.positions[1].opacity = 75;
        layout_main.positions[1].drums[0].state_animation = Some("14LBB1-State".into());
        layout_main.positions[1].drums[0].state_anim_coords = [4, 8];
        layout_main.positions[1].drums[0].arts[0].velocity = 0.5;

        // Add mixer channels to verify active bleed vs nobleed indicators.
        kit.mixer.channels = vec![
            kontra_format_toontrack::config::Channel {
                name: "Snare".into(),
                pan: 0.5,
                volume: 1.0,
                phasereverse: false,
                mute: false,
                solo: false,
                soloout: false,
                nobleed: false,
                leakvol: 1.0,
                xtrafade: 0.0,
                route: None,
                track: None,
                sidechain: None,
                effects: Vec::new(),
                sends: Vec::new(),
                other: Vec::new(),
            },
            kontra_format_toontrack::config::Channel {
                name: "Oh".into(),
                pan: 0.5,
                volume: 1.0,
                phasereverse: false,
                mute: false,
                solo: false,
                soloout: false,
                nobleed: false,
                leakvol: 0.4,
                xtrafade: 0.0,
                route: None,
                track: None,
                sidechain: None,
                effects: Vec::new(),
                sends: Vec::new(),
                other: Vec::new(),
            },
        ];

        // Add an X-drum slot sourced from an expansion SDX library (`sl-ext`).
        kit.positions.push(KitPosition {
            name: "Snare".into(),
            code: "14EXT".into(),
            drum: "SNEXT".into(),
            soundlib: Some("SL-EXT".into()),
            xpad_index: Some(0),
            close: vec!["SnareT".into()],
            adjust: Adjust::default(),
            laylim: None,
            usage: None,
        });
        let mut ext_conf = conf.clone();
        ext_conf.uber.positions[1]
            .drums
            .push(kontra_format_toontrack::config::DrumDef {
                code: "14EXT".into(),
                id: "SNEXT".into(),
                title: "Ext Brass Snare".into(),
                flags: Vec::new(),
            });
        let ext_layout = layout::parse(
            r#"
Position "Snare" 0 {
    Type "Snare"
    Coords 0 0
    Angle 2
    BackgroundZ 10
    Drum "14EXT" 0 {
        Background "14EXT-Clear_Background"
        Art snareR { Velocity 1 }
    }
}
"#,
        )
        .unwrap();
        let ext_gfx = GraphicsIndex::from_paths(
            "GraphicsV3",
            ["GraphicsV3/Snare/14EXT-Clear_Background_C.png"],
        );
        let mut extra_libs = BTreeMap::new();
        extra_libs.insert(
            "sl-ext".to_owned(),
            ("Custom SDX".to_owned(), ext_conf, Some(ext_layout), ext_gfx),
        );
        let _ = &mut conf;

        let tree = build_with_extras(
            &conf,
            &kit,
            &layout_main,
            &gfx,
            &extra_libs,
            &|p| {
                if p.contains("State") {
                    Some((40, 120))
                } else {
                    Some((200, 180))
                }
            },
            &|p, _| {
                if p.contains("Rim") {
                    Some(500)
                } else {
                    Some(10_000)
                }
            },
        );
        tree.validate().unwrap();

        // 1. Primary drum carries Pos.opacity (0.75) & Art.velocity Fixed(64) & StateAnimation overlay.
        let main_snare = tree
            .widgets
            .iter()
            .find(|w| w.name == "drum_Snare")
            .unwrap();
        assert!((main_snare.opacity - 0.75).abs() < 1e-4);
        assert!(matches!(
            main_snare.binding,
            ui::Binding::Note {
                velocity: ui::VelocityFrom::Fixed(64),
                ..
            }
        ));
        assert!(tree.widgets.iter().any(|w| w.name == "state_Snare"));

        // 2. Multi-SDX swap tray artwork & labels on primary + X-drum swap menus.
        let primary_swap = tree
            .widgets
            .iter()
            .find(|w| w.name == "swap_Snare")
            .unwrap();
        assert!(
            !primary_swap.images.is_empty(),
            "swap menu needs preview artwork"
        );
        assert!(primary_swap.value_text.is_some());

        let x_swap = tree
            .widgets
            .iter()
            .find(|w| w.name == "swap_x_0_Snare")
            .expect("X-drum swap menu missing");
        assert!(
            x_swap.text.contains("Custom SDX"),
            "X-drum swap menu must show library badge: {}",
            x_swap.text
        );
        assert_eq!(x_swap.value_text.as_deref(), Some("Ext Brass Snare"));
        assert!(!x_swap.images.is_empty());

        // 3. X-drum interactive pad emitted with non-colliding coords & [Custom SDX] tooltip.
        let x_drum = tree
            .widgets
            .iter()
            .find(|w| w.name == "drum_x_0_Snare")
            .expect("X-drum widget missing");
        assert!(x_drum.tooltip.contains("Custom SDX"));
        assert_ne!(x_drum.rect.x, main_snare.rect.x);

        // 4. Articulation audition preview + bleed/mic indicator widgets.
        assert!(
            tree.widgets
                .iter()
                .any(|w| w.name == "preview_Snare_snareR")
        );
        assert!(
            tree.widgets
                .iter()
                .any(|w| w.name == "preview_Snare_snareSL")
        );
        let mic_ind = tree
            .widgets
            .iter()
            .find(|w| w.name == "mic_ind_Snare")
            .unwrap();
        assert!(mic_ind.value_text.as_deref() == Some("1 close · 1 bleed"));
        let bleed_ind = tree
            .widgets
            .iter()
            .find(|w| w.name == "bleed_ind_Snare")
            .unwrap();
        assert_eq!(bleed_ind.value, Some(ui::Value::Integer(1)));
        assert_eq!(bleed_ind.value_text.as_deref(), Some("Oh"));
    }

    #[test]
    fn graphics_v2_and_ttfs_packed_layout_build_via_interface_with_roots() {
        // Construct a minimal valid PNG header + 1x1 RGBA chunk.
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 40, 40);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            let pixels = vec![255u8; 40 * 40 * 4];
            w.write_image_data(&pixels).unwrap();
        }
        let kit_layout = b"Position \"Kick\" 0 {\nType \"Kick\"\nCoords 0 0\nAngle 2\nBackgroundZ 5\nDrum \"22K\" 0 {\nBackground \"22K_BG\"\nArt kickR { Velocity 1 }\n}\n}\n";

        // Pack KitLayout + Kick/22K_BG_C.png + Background.png into a minimal ttfs archive named GraphicsV2!
        let members: Vec<(&str, &[u8])> = vec![
            ("KitLayout", kit_layout),
            ("Background.png", &png_bytes),
            ("Kick/22K_BG_C.png", &png_bytes),
        ];
        // Build flat ttfs binary: 4-byte "ttfs", 12 zero bytes, count u32 LE, entries(off u32, size u32, path\0), payloads.
        let hdr_size: usize = 16 + 4 + members.iter().map(|(n, _)| 8 + n.len() + 1).sum::<usize>();
        let mut ttfs_buf = Vec::new();
        ttfs_buf.extend_from_slice(b"ttfs");
        ttfs_buf.resize(16, 0);
        ttfs_buf.extend_from_slice(&(members.len() as u32).to_le_bytes());
        let mut cur = hdr_size as u32;
        for (name, body) in &members {
            ttfs_buf.extend_from_slice(&cur.to_le_bytes());
            ttfs_buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
            ttfs_buf.extend_from_slice(name.as_bytes());
            ttfs_buf.push(0);
            cur += body.len() as u32;
        }
        for (_, body) in &members {
            ttfs_buf.extend_from_slice(body);
        }

        let root = std::env::temp_dir().join(format!("kontra-gfxv2-ttfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let lib = root.join("SL-GV2");
        std::fs::create_dir_all(lib.join("Sounds")).unwrap();
        std::fs::create_dir_all(lib.join("SampleProjs")).unwrap();
        std::fs::write(lib.join("Name"), "\"GV2 Kit\" SL-GV2\n").unwrap();
        std::fs::write(
            lib.join("uberconf"),
            "sticks {\nDS DS\n}\npadconfigs {\nSDX GM-padconf\n}\n\
             positions {\nKick 01 {\nclose Kick\n22K KD01 \"22 Kick\"\npads {\nkickR FH_R Hit\n}\n}\n}\n",
        )
        .unwrap();
        std::fs::write(lib.join("micconf"), "mic {\nname Kick\n}\n").unwrap();
        std::fs::write(lib.join("GM-padconf"), "alias kickR 36\n").unwrap();
        std::fs::write(lib.join("Sounds/soundstats"), "\"Kick\"\n").unwrap();
        std::fs::write(lib.join("Sounds/soundb0.obw"), b"").unwrap();
        std::fs::write(lib.join("GraphicsV2"), &ttfs_buf).unwrap();
        let preset = lib.join("SampleProjs/Test.s20");
        std::fs::write(
            &preset,
            "#V 2.0\nHQ {\nsoundlib \"SL-GV2\"\n}\ndrums {\nsticks \"DS\"\n\"Kick\" \"22K\"\n}\n",
        )
        .unwrap();

        let tree = interface_with_roots(&preset, std::slice::from_ref(&root), &BTreeMap::new())
            .expect("GraphicsV2 ttfs archive must load into kit Interface");
        std::fs::remove_dir_all(&root).unwrap();

        let drum = tree.widgets.iter().find(|w| w.name == "drum_Kick").unwrap();
        assert_eq!(drum.rect.width, 40.0);
        assert!(tree.widgets.iter().any(|w| w.name == "kit_background"));
    }

    #[test]
    fn kick_pedal_aligns_bottom_flush_and_hihat_state_aligns_to_drum_top_edge() {
        let mut u = Unknowns::default();
        let uber = config::uber(
            &parse(
                r#"
sticks { Drumsticks DS }
kicktools { Felt FK }
positions {
    Kick 01 {
        kicktool
        close Kick
        1822GMS KD01 "18x22 GMS"
        pads { kickR FH_R Hit }
    }
    Hats 02 {
        close Hats
        14HHX HH01 "14 HHX"
        pads { hatsR FH_R Closed }
    }
    Cowbell 03 {
        close Perc
        Cowbell CB01 "Cowbell"
        pads { cbR FH_R Hit }
    }
}
"#,
            )
            .unwrap(),
            &mut u,
        );
        let padconf = config::padconf(
            &parse("alias kickR 36\nalias hatsR 42\nalias cbR 56\n").unwrap(),
            &mut u,
        );
        let instrument_groups = config::instrument_groups(
            &parse(
                "name \"Kick\" { mainkey 36 note 36 }\nname \"Hats\" { mainkey 42 note 42 }\nname \"Cowbell\" { mainkey 56 note 56 }\n",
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
            &parse(
                "HQ { soundlib \"SL-TEST\" }\ndrums {\nsticks Drumsticks\nkicktool Felt\nKick 1822GMS\nHats 14HHX\nCowbell Cowbell\n}\n",
            )
            .unwrap(),
            &mut u,
        );
        let kit = kontra_format_toontrack::kit::build(&conf, &preset);
        let kl = layout::parse(
            r#"
Position "Kick" 0 {
    Type Kick
    Coords -11 -94
    Angle 3
    BackgroundZ 50
    StandZ -1
    Drum 1822GMS 0 {
        Background "1822GMS-Clear_Background"
        Animation "FeltPedalAnimation_reflect"
        AnimationCoords 0 -37
        Art kickR { Velocity 1 }
    }
}
Position "Hats" 2 {
    Type Hihat
    Coords -198 -53
    StandCoords -6 -37
    Angle 3
    BackgroundZ 216
    StandZ 50
    Drum 14HHX 0 {
        Stand "HihatStand"
        StateAnimation "PedalAnimation"
        Animation "Sabian/HatsAnim1"
        StateAnimCoords 14 224
        Art hatsR { Velocity 1 }
    }
}
Position "Cowbell" 18 {
    Type Percussion
    Coords 189 -15
    StandCoords 11 1
    Angle 2
    BackgroundZ 150
    StandZ -1
    Drum Cowbell 0 {
        Background "Cowbell"
        Stand "PercussionStand_C"
        Art cbR { Velocity 1 }
    }
}
"#,
        )
        .unwrap();
        let gfx = GraphicsIndex::from_paths(
            "GraphicsV3",
            [
                "GraphicsV3/Background.png",
                "GraphicsV3/Kick/1822GMS-Clear_Background_R.png",
                "GraphicsV3/Kick/FeltPedalAnimation_reflect_R.png",
                "GraphicsV3/HiHat/Sabian/HatsAnim1.png",
                "GraphicsV3/HiHat/PedalAnimation.png",
                "GraphicsV3/Stand/HihatStand.png",
                "GraphicsV3/Percussion/Cowbell.png",
                "GraphicsV3/Stand/Cowbell-Stativ.png",
            ],
        );
        let size = |p: &str| match p {
            "GraphicsV3/Background.png" => Some((2000, 1379)),
            "GraphicsV3/Kick/1822GMS-Clear_Background_R.png" => Some((488, 402)),
            "GraphicsV3/Kick/FeltPedalAnimation_reflect_R.png" => Some((99, 1640)),
            "GraphicsV3/HiHat/Sabian/HatsAnim1.png" => Some((150, 1197)),
            "GraphicsV3/HiHat/PedalAnimation.png" => Some((153, 535)),
            "GraphicsV3/Stand/HihatStand.png" => Some((229, 388)),
            "GraphicsV3/Percussion/Cowbell.png" => Some((67, 81)),
            "GraphicsV3/Stand/Cowbell-Stativ.png" => Some((75, 108)),
            _ => None,
        };
        let opaque_calls = std::cell::Cell::new(0usize);
        let opaque = |_: &str, _: u32| {
            opaque_calls.set(opaque_calls.get() + 1);
            Some(1000)
        };
        let tree = build(&conf, &kit, &kl, &gfx, &size, &opaque);
        tree.validate().unwrap();

        // Single-articulation drums must never trigger synchronous PNG opaque decodes.
        assert_eq!(
            opaque_calls.get(),
            0,
            "opaque pixel scan must be skipped when no drum has secondary art highlights"
        );

        // Kick pedal aligns flush with the bottom of the 488x402 kick frame (ay_rel == 238, not 82).
        let kick = tree.widgets.iter().find(|w| w.name == "drum_Kick").unwrap();
        let pedal = tree
            .widgets
            .iter()
            .find(|w| w.name == "pedal_Kick")
            .unwrap();
        assert_eq!(pedal.rect.height, 164.0);
        assert_eq!(pedal.rect.y - kick.rect.y, 238.0);
        assert_eq!(
            pedal.rect.y + pedal.rect.height,
            kick.rect.y + kick.rect.height
        );

        // Hi-Hat StateAnimation footboard aligns relative to drum top edge (sy_rel == 224, not 237).
        let hats = tree.widgets.iter().find(|w| w.name == "drum_Hats").unwrap();
        let state = tree
            .widgets
            .iter()
            .find(|w| w.name == "state_Hats")
            .unwrap();
        assert_eq!(state.rect.height, 107.0);
        assert_eq!(state.rect.y - hats.rect.y, 224.0);

        // Cowbell resolves its fallback stand (Cowbell-Stativ.png) when PercussionStand_C is absent.
        let cowbell_stand = tree
            .widgets
            .iter()
            .find(|w| w.name == "stand_Cowbell")
            .expect("Cowbell fallback stand must be emitted");
        assert_eq!(cowbell_stand.rect.width, 75.0);
        assert_eq!(cowbell_stand.rect.height, 108.0);

        // Multi-frame pedal_Kick and state_Hats must animate via StripMode::Value & Role::Strip.
        let pedal = tree
            .widgets
            .iter()
            .find(|w| w.name == "pedal_Kick")
            .expect("pedal_Kick");
        assert_eq!(pedal.images[0].role, ui::Role::Strip);
        assert_eq!(pedal.images[0].strip_mode, ui::StripMode::Value);
        assert_eq!(pedal.images[0].frame, None);
        assert_eq!(state.images[0].role, ui::Role::Strip);
        assert_eq!(state.images[0].strip_mode, ui::StripMode::Value);
        assert_eq!(state.images[0].frame, None);

        // Driving animate_kit & set_hit_envelope updates strip values cleanly.
        let mut animated = tree.clone();
        let state_dirty = animate_kit(&mut animated, &[], Some(0.75));
        assert!(!state_dirty.is_empty());
        let st_after = animated
            .widgets
            .iter()
            .find(|w| w.name == "state_Hats")
            .unwrap();
        assert_eq!(st_after.value, Some(ui::Value::Real(0.75)));
        assert!(set_hit_envelope(&mut animated, "Kick", 0.5).is_some());
        let pedal_after = animated
            .widgets
            .iter()
            .find(|w| w.name == "pedal_Kick")
            .unwrap();
        assert_eq!(pedal_after.value, Some(ui::Value::Real(0.5)));

        // Swap tray slots aggregate preview_asset, previews, mic_ind, and bleed_ind cleanly.
        let slots = swap_tray_slots(&animated);
        assert!(!slots.is_empty());
        assert!(
            slots.iter().any(|s| s.preview_asset.is_some()
                && s.mic_indicator.is_some()
                && s.bleed_indicator.is_some()),
            "swap tray slots must surface preview_asset, mic_ind, and bleed_ind"
        );
    }
}
