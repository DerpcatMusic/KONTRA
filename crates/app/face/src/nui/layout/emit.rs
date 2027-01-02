use super::*;

fn visible(r: ui::Rect, env: Env) -> bool {
    r.width > 0. && r.height > 0. && env.opacity > 0.
}

fn expanded(r: ui::Rect, ox: f64, oy: f64, spread: f64) -> ui::Rect {
    ui::Rect {
        x: r.x + ox - spread,
        y: r.y + oy - spread,
        width: r.width + 2.0 * spread,
        height: r.height + 2.0 * spread,
    }
}

fn color_arg(args: &[Prop], default: [f64; 4]) -> [f64; 4] {
    match arg(args, "color").or_else(|| args.first()) {
        Some(Prop::Color(c)) => *c,
        _ => default,
    }
}

fn effect_kind(args: &[Prop]) -> Option<&str> {
    text(arg(args, "kind")).or_else(|| text(arg(args, "type")))
}

fn rebind_widget(base: ui::Widget, rect: ui::Rect) -> ui::Widget {
    ui::Widget {
        rect,
        auto_size: false,
        default_axes: [false; 2],
        hidden: false,
        parent: None,
        images: Vec::new(),
        z: 0,
        ..base
    }
}

fn push_text_style(
    bld: &mut Builder<'_>,
    env: Env,
    inset: [f32; 2],
    align: ui::Align,
) -> ui::StyleRef {
    let style = ui::TextStyle {
        font: ui::Font::Default,
        size: Some(env.font as f32),
        weight: env.weight,
        inset: Some(inset),
        color: rgba(apply_tint(env.color, env.tint), 1.),
        align,
    };
    let at = bld.ui.styles.iter().position(|s| *s == style);
    ui::StyleRef(at.unwrap_or_else(|| {
        bld.ui.styles.push(style);
        bld.ui.styles.len() - 1
    }))
}

/// Bounds of placed body widgets, skipping visual decorations.
pub(super) fn union_rect(widgets: &[ui::Widget]) -> Option<ui::Rect> {
    const DECOR: &[&str] = &["native_ui shadow", "native_ui blur", "native_ui border"];
    let mut iter = widgets
        .iter()
        .filter(|w| !DECOR.contains(&w.name.as_str()))
        .map(|w| w.rect);
    let first = iter.next()?;
    let (mut x0, mut y0, mut x1, mut y1) = (
        first.x,
        first.y,
        first.x + first.width,
        first.y + first.height,
    );
    for rect in iter {
        x0 = x0.min(rect.x);
        y0 = y0.min(rect.y);
        x1 = x1.max(rect.x + rect.width);
        y1 = y1.max(rect.y + rect.height);
    }
    Some(ui::Rect {
        x: x0,
        y: y0,
        width: (x1 - x0).max(0.0),
        height: (y1 - y0).max(0.0),
    })
}

/// Emits layered translucent shadow rectangles behind `r` for `.shadow(...)`.
pub(super) fn emit_shadow(bld: &mut Builder<'_>, r: ui::Rect, args: &[Prop], env: Env) {
    if !visible(r, env) {
        return;
    }
    let color = color_arg(args, [0., 0., 0., 0.35]);
    let radius = num(arg(args, "radius"))
        .or_else(|| num(args.get(1)))
        .unwrap_or(4.0)
        .max(0.0);
    let ox = num(arg(args, "x"))
        .or_else(|| num(args.get(2)))
        .unwrap_or(0.0);
    let oy = num(arg(args, "y"))
        .or_else(|| num(args.get(3)))
        .unwrap_or(2.0);
    let layers: &[f64] = if radius > 1.0 { &[1.0, 0.5] } else { &[0.0] };
    let alpha_share = 1.0 / layers.len() as f64;
    for &frac in layers {
        let spread = radius * frac;
        let mut w = ui::Widget::new(
            "native_ui shadow",
            ui::PageRef(0),
            expanded(r, ox, oy, spread),
            ui::Kind::Shape(ui::Shape::Rect { radius: spread }),
        );
        w.opacity = effective_opacity(env) as f32;
        w.colors.background = Some(rgba(color, alpha_share));
        bld.ui.widgets.push(w);
    }
}

/// Emits a soft translucent halo behind `r` for `.blur(radius)`.
pub(super) fn emit_blur(bld: &mut Builder<'_>, r: ui::Rect, args: &[Prop], env: Env) {
    let radius = num(args.first())
        .or_else(|| num(arg(args, "radius")))
        .unwrap_or(0.0);
    if radius <= 0.0 || !visible(r, env) {
        return;
    }
    let spread = (radius * 0.5).min(16.0);
    let mut w = ui::Widget::new(
        "native_ui blur",
        ui::PageRef(0),
        expanded(r, 0., 0., spread),
        ui::Kind::Shape(ui::Shape::Rect { radius: spread }),
    );
    w.opacity = (effective_opacity(env) * 0.18) as f32;
    w.colors.background = Some(rgba(apply_tint(env.color, env.tint), 1.0));
    bld.ui.widgets.push(w);
}

/// Emits a crisp vector stroke rectangle over `r` for `.border(...)`.
pub(super) fn emit_border(bld: &mut Builder<'_>, r: ui::Rect, args: &[Prop], env: Env) {
    let width = num(arg(args, "width"))
        .or_else(|| num(args.get(1)))
        .unwrap_or(1.0);
    if width <= 0.0 || !visible(r, env) {
        return;
    }
    let color = color_arg(args, env.color);
    let inset = width * 0.5;
    let (x1, y1) = ((r.width - inset).max(inset), (r.height - inset).max(inset));
    let paint = ui::Paint {
        path: vec![
            ui::Seg::Move([inset, inset]),
            ui::Seg::Line([x1, inset]),
            ui::Seg::Line([x1, y1]),
            ui::Seg::Line([inset, y1]),
            ui::Seg::Close,
        ],
        fill: None,
        stroke: Some((rgba(apply_tint(color, env.tint), 1.0), width)),
    };
    let mut w = ui::Widget::new(
        "native_ui border",
        ui::PageRef(0),
        r,
        ui::Kind::Canvas(vec![paint]),
    );
    w.opacity = effective_opacity(env) as f32;
    bld.ui.widgets.push(w);
}

/// Under-node visual layers from `.effect(...)` (shadow, blur).
pub(super) fn emit_effect_under(bld: &mut Builder<'_>, r: ui::Rect, args: &[Prop], env: Env) {
    match effect_kind(args) {
        Some(k) if k.eq_ignore_ascii_case("shadow") || k.eq_ignore_ascii_case("drop_shadow") => {
            emit_shadow(bld, r, args, env);
        }
        Some(k) if k.eq_ignore_ascii_case("blur") => emit_blur(bld, r, args, env),
        _ => {
            if let Some(sub) = arg(args, "shadow").or_else(|| arg(args, "drop_shadow")) {
                emit_shadow(bld, r, std::slice::from_ref(sub), env);
            }
            if let Some(sub) = arg(args, "blur") {
                emit_blur(bld, r, std::slice::from_ref(sub), env);
            }
        }
    }
}

/// Over-node visual layers from `.effect(...)` (border).
pub(super) fn emit_effect_over(bld: &mut Builder<'_>, r: ui::Rect, args: &[Prop], env: Env) {
    if effect_kind(args).is_some_and(|k| k.eq_ignore_ascii_case("border")) {
        emit_border(bld, r, args, env);
    } else if let Some(sub) = arg(args, "border") {
        emit_border(bld, r, std::slice::from_ref(sub), env);
    }
}

pub(super) fn effective_opacity(env: Env) -> f64 {
    if env.disabled {
        env.opacity * 0.45
    } else {
        env.opacity
    }
}

pub(super) fn apply_tint(c: [f64; 4], tint: Option<[f64; 4]>) -> [f64; 4] {
    match tint {
        Some(t) => [
            c[0] * (t[0] / 255.0).clamp(0.0, 1.0),
            c[1] * (t[1] / 255.0).clamp(0.0, 1.0),
            c[2] * (t[2] / 255.0).clamp(0.0, 1.0),
            c[3] * t[3].clamp(0.0, 1.0),
        ],
        None => c,
    }
}

#[derive(Clone, Copy)]
enum RangedSlot {
    Available(usize, usize),
    AlreadyRebound,
    Blocked,
}

/// Inspects the innermost control-owning open slot for a single hidden ranged control.
/// Stops at any open slot that binds its own non-ranged KSP controls (`ui_switch`,
/// `ui_button`, `ui_menu`, `ui_table`) or multiple ranged controls (`Equalizer3BP`,
/// `VelocityCurve`), preventing child/sibling components from stealing an outer slot's
/// knob and preventing duplicate ranged emissions within the same slot.
fn inspect_ranged_slot(bld: &Builder<'_>) -> Option<RangedSlot> {
    for (slot_idx, slot) in bld.nui.iter().enumerate().rev().filter(|(_, s)| s.open) {
        if slot.rebound {
            return Some(RangedSlot::AlreadyRebound);
        }
        let mut ranged_idx: Option<usize> = None;
        let mut ranged_count = 0usize;
        let mut reads_table = false;
        let mut owns_control = false;
        for id in &slot.reads {
            if let Some((w_idx, w)) = bld
                .ui
                .widgets
                .iter()
                .enumerate()
                .find(|(_, w)| w.hidden && super::super::id(&w.name) == id)
            {
                owns_control = true;
                match w.kind {
                    ui::Kind::Knob { .. }
                    | ui::Kind::Slider { .. }
                    | ui::Kind::ValueEdit { .. } => {
                        if ranged_idx.is_none() {
                            ranged_idx = Some(w_idx);
                        }
                        ranged_count += 1;
                    }
                    ui::Kind::Table { .. } => reads_table = true,
                    _ => {}
                }
            }
        }
        if ranged_count == 1 && !reads_table {
            return ranged_idx.map(|widget_idx| RangedSlot::Available(slot_idx, widget_idx));
        }
        if ranged_count > 1 || reads_table || owns_control {
            return Some(RangedSlot::Blocked);
        }
    }
    None
}

fn claim_ranged_control(bld: &mut Builder<'_>) -> Option<ui::Widget> {
    match inspect_ranged_slot(bld) {
        Some(RangedSlot::Available(slot_idx, widget_idx)) => {
            let w = bld.ui.widgets.get(widget_idx)?.clone();
            if let Some(slot) = bld.nui.get_mut(slot_idx) {
                slot.rebound = true;
            }
            Some(w)
        }
        _ => None,
    }
}

/// Invisible gesture area for drag, tap, hover, or wheel modifiers.
pub(super) fn gesture(
    bld: &mut Builder<'_>,
    m: &str,
    args: &[Prop],
    r: ui::Rect,
    slot_has_drag: bool,
) {
    if r.width <= 0. || r.height <= 0. {
        return;
    }
    let hover = m == "on_hover_gesture";
    let wheel = m == "on_wheel_gesture";
    let cb = |k: &str| match arg(args, k) {
        Some(Prop::Callback(n)) => *n,
        _ => 0,
    };
    let (start, update, complete, double) = if hover {
        (cb("enter"), 0, cb("exit"), 0)
    } else if wheel {
        let first_cb = args
            .iter()
            .find_map(|p| match p {
                Prop::Callback(n) => Some(*n),
                _ => None,
            })
            .unwrap_or(0);
        let upd = cb("update")
            .max(cb("change"))
            .max(cb("changed"))
            .max(cb("scroll"))
            .max(first_cb);
        (cb("start"), upd, cb("complete"), 0)
    } else {
        (
            cb("start"),
            cb("update").max(cb("change")),
            cb("complete"),
            cb("double"),
        )
    };
    let w = match m {
        "on_wheel_gesture" => match inspect_ranged_slot(bld) {
            // When `on_drag_gesture` exists on this node or an inner node in the same
            // slot (or the slot's single ranged control is already rebound), let the
            // inner drag claim the rebound `Knob`/`Slider`/`ValueEdit` at its own rect.
            Some(RangedSlot::AlreadyRebound) => None,
            Some(RangedSlot::Available(..)) if slot_has_drag => None,
            Some(RangedSlot::Available(..)) => {
                claim_ranged_control(bld).map(|w| rebind_widget(w, r))
            }
            Some(RangedSlot::Blocked) | None => (start + update + complete > 0).then(|| {
                ui::Widget::new(
                    format!("{} {start} {update} {complete}", super::super::WHEEL),
                    ui::PageRef(0),
                    r,
                    ui::Kind::Button { momentary: true },
                )
            }),
        },
        "on_drag_gesture" => claim_ranged_control(bld)
            .map(|w| rebind_widget(w, r))
            .or_else(|| {
                (start + update + complete > 0).then(|| {
                    ui::Widget::new(
                        format!("{} {start} {update} {complete}", super::super::DRAG),
                        ui::PageRef(0),
                        r,
                        ui::Kind::Button { momentary: true },
                    )
                })
            }),
        _ if start + complete + double > 0 => {
            let name = if double > 0 {
                format!("{} {start} {complete} {double}", super::super::TAP)
            } else {
                format!("{} {start} {complete}", super::super::TAP)
            };
            Some(ui::Widget {
                intercepts_mouse: !hover,
                ..ui::Widget::new(
                    name,
                    ui::PageRef(0),
                    r,
                    ui::Kind::Button { momentary: true },
                )
            })
        }
        _ => None,
    };
    if let Some(mut w) = w {
        w.opacity = 0.;
        bld.ui.widgets.push(w);
    }
}

/// Emits a clipping viewport [`ui::Kind::Panel`] at `r` and re-parents every
/// top-level widget emitted by `f` into `r`'s local coordinate space.
pub(super) fn wrap_clipped(
    bld: &mut Builder<'_>,
    r: ui::Rect,
    viewport: [i32; 2],
    f: impl FnOnce(&mut Builder<'_>),
) {
    if r.width <= 0. || r.height <= 0. {
        return;
    }
    let panel_ref = ui::WidgetRef(bld.ui.widgets.len());
    let mut panel = ui::Widget::new("native_ui clip", ui::PageRef(0), r, ui::Kind::Panel);
    panel.viewport = Some(viewport);
    panel.intercepts_mouse = false;
    bld.ui.widgets.push(panel);
    let first_child = bld.ui.widgets.len();
    f(bld);
    for w in bld.ui.widgets.iter_mut().skip(first_child) {
        if w.parent.is_none() {
            w.parent = Some(panel_ref);
            w.rect.x -= r.x;
            w.rect.y -= r.y;
        }
    }
}

pub(super) fn or_room((w, h): Size, r: ui::Rect) -> Size {
    (
        if w > 0. { w } else { r.width },
        if h > 0. { h } else { r.height },
    )
}

pub(super) fn image(bld: &mut Builder<'_>, n: &Node) -> Option<(ui::AssetRef, Option<Size>)> {
    let file = text(n.prop("file"))?;
    let path = match bld.tool {
        Some(tool) => format!("@tool/{tool}/native_ui/{file}"),
        None => format!("native_ui/{file}"),
    };
    let asset = bld.file_asset(path);
    let ui::AssetKind::Image(meta) = &mut bld.ui.assets.get_mut(asset.0)?.kind else {
        return None;
    };
    // Keep intrinsic size metadata intact; caller decides whether to stretch
    // based on `ImageFit` and whether intrinsic dimensions are known.
    Some((asset, meta.size.map(|s| (s.width, s.height))))
}

pub(super) fn rgba(c: [f64; 4], opacity: f64) -> ui::Rgba {
    let ch = |v: f64| v.clamp(0., 255.) as u8;
    ui::Rgba {
        r: ch(c[0]),
        g: ch(c[1]),
        b: ch(c[2]),
        a: ch(c[3] * opacity * 255.),
    }
}

/// Places a primitive: a stack's children, or one leaf widget.
pub(super) fn primitive(n: &Node, r: ui::Rect, env: Env, bld: &mut Builder<'_>) {
    let kind = match n.kind.as_str() {
        "Rectangle" | "RoundedRectangle" => ui::Kind::Shape(ui::Shape::Rect {
            radius: num(n.prop("corner_radius")).unwrap_or(0.),
        }),
        "Circle" => ui::Kind::Shape(ui::Shape::Rect {
            radius: r.width.min(r.height) * 0.5,
        }),
        "Ring" => {
            let sweep = num(n.prop("angle")).unwrap_or(360.);
            if sweep.abs() < 0.5 {
                return;
            }
            ui::Kind::Shape(ui::Shape::Ring {
                thickness: num(n.prop("thickness")).unwrap_or(1.),
                start: num(n.prop("start_angle")).unwrap_or(0.),
                sweep,
            })
        }
        "Text" => ui::Kind::Label,
        "TextInput" => ui::Kind::TextEdit,
        "Image" => ui::Kind::Image,
        "Canvas" => ui::Kind::Canvas(Vec::new()),
        "ScrollView" => {
            let horiz = text(n.prop("axes"))
                .or_else(|| text(n.prop("axis")))
                .is_some_and(|a| a.eq_ignore_ascii_case("horizontal"));
            let vx = num(n.prop("scroll_x"))
                .or_else(|| num(n.prop("offset_x")))
                .unwrap_or(0.0)
                .round() as i32;
            let vy = num(n.prop("scroll_y"))
                .or_else(|| num(n.prop("offset_y")))
                .unwrap_or(0.0)
                .round() as i32;
            let a = alignment(text(n.prop("alignment")));
            let kids = children(n);
            wrap_clipped(bld, r, [vx, vy], |bld| {
                let mut at = 0.0;
                for c in kids {
                    let avail = if horiz {
                        (0.0, r.height)
                    } else {
                        (r.width, 0.0)
                    };
                    let measured = measure(bld, c, c.mods.len(), avail, env);
                    let child_size = (
                        if measured.0 > 0. { measured.0 } else { r.width },
                        if measured.1 > 0. {
                            measured.1
                        } else {
                            r.height
                        },
                    );
                    let slot = if horiz {
                        ui::Rect {
                            x: r.x + at,
                            y: r.y,
                            width: child_size.0,
                            height: r.height,
                        }
                    } else {
                        ui::Rect {
                            x: r.x,
                            y: r.y + at,
                            width: r.width,
                            height: child_size.1,
                        }
                    };
                    let placed = aligned(slot, child_size, a);
                    place(c, c.mods.len(), placed, env, bld);
                    at += if horiz { child_size.0 } else { child_size.1 };
                }
            });
            return;
        }
        "ZStack" | "ForEach" => {
            let a = alignment(text(n.prop("alignment")));
            for c in children(n) {
                let size = or_room(measure(bld, c, c.mods.len(), (r.width, r.height), env), r);
                place(c, c.mods.len(), aligned(r, size, a), env, bld);
            }
            return;
        }
        "HStack" | "VStack" => {
            let axis = if n.kind == "HStack" {
                Axis::Across
            } else {
                Axis::Down
            };
            let a = alignment(text(n.prop("alignment")));
            let cross_align = if axis == Axis::Across {
                (0., a.1)
            } else {
                (a.0, 0.)
            };
            let (lengths, _) = stack(bld, n, axis, (r.width, r.height), env);
            let spacing = num(n.prop("spacing")).unwrap_or(0.);
            let mut at = 0.;
            for (c, len) in children(n).into_iter().zip(lengths) {
                let slot = match axis {
                    Axis::Across => ui::Rect {
                        x: r.x + at,
                        width: len,
                        ..r
                    },
                    Axis::Down => ui::Rect {
                        y: r.y + at,
                        height: len,
                        ..r
                    },
                };
                let m = axis.across(measure(
                    bld,
                    c,
                    c.mods.len(),
                    (slot.width, slot.height),
                    env,
                ));
                let thick = if m > 0. {
                    m
                } else {
                    axis.across((r.width, r.height))
                };
                place(
                    c,
                    c.mods.len(),
                    aligned(slot, axis.size(len, thick), cross_align),
                    env,
                    bld,
                );
                at += len + spacing;
            }
            return;
        }
        _ => return,
    };
    if !visible(r, env) {
        return;
    }
    let align_of = |default: ui::Align| env.text_align.unwrap_or(default);
    let text_lines = (n.kind == "Text").then(|| layout_lines(&words(n), r.width, env));
    let (r, img_asset) = match n.kind.as_str() {
        "Text" => {
            let lines = text_lines.as_deref().unwrap_or(&[]);
            let measured_w = lines
                .iter()
                .map(|l| line_width(l, env))
                .fold(0.0_f64, f64::max);
            let measured_h = (lines.len().max(1) as f64) * env.font * 1.25;
            let ax = match align_of(ui::Align::Center) {
                ui::Align::Left => 0.0,
                ui::Align::Center => 0.5,
                ui::Align::Right => 1.0,
            };
            (
                aligned(
                    r,
                    (
                        (measured_w + env.font * 0.25).max(r.width),
                        measured_h.max(r.height),
                    ),
                    (ax, 0.5),
                ),
                None,
            )
        }
        "Image" => {
            let Some((asset, intrinsic)) = image(bld, n) else {
                return;
            };
            let fit_mode = image_fit_mode(n, env);
            let resizable = image_is_resizable(n, env);
            let should_stretch = resizable
                && (matches!(fit_mode, ImageFit::Stretch)
                    || intrinsic.is_some()
                    || matches!(fit_mode, ImageFit::Fit(Some(_)) | ImageFit::Fill(Some(_))));
            if let Some(ui::Asset {
                kind: ui::AssetKind::Image(meta),
                ..
            }) = bld.ui.assets.get_mut(asset.0)
            {
                meta.stretch = [should_stretch; 2];
            }
            let fitted = if !resizable {
                intrinsic.map_or(r, |sz| aligned(r, sz, (0.5, 0.5)))
            } else {
                let sz = match (fit_mode, intrinsic) {
                    (ImageFit::Stretch, _) => (r.width, r.height),
                    (fit, Some(int)) => fit_image(int, (r.width, r.height), fit),
                    (fit @ (ImageFit::Fit(Some(ratio)) | ImageFit::Fill(Some(ratio))), None) => {
                        fit_image((ratio, 1.0), (r.width, r.height), fit)
                    }
                    (_, None) => (r.width, r.height),
                };
                aligned(r, sz, (0.5, 0.5))
            };
            let overflows = matches!(fit_mode, ImageFit::Fill(_))
                && (fitted.width > r.width + 0.5 || fitted.height > r.height + 0.5);
            if overflows {
                wrap_clipped(bld, r, [0, 0], |bld| {
                    let mut img =
                        ui::Widget::new(n.kind.clone(), ui::PageRef(0), fitted, ui::Kind::Image);
                    img.opacity = effective_opacity(env) as f32;
                    img.intercepts_mouse = false;
                    img.images
                        .push(ui::ImageUse::new(asset, ui::Role::Background));
                    bld.ui.widgets.push(img);
                });
                return;
            }
            (fitted, Some(asset))
        }
        _ => (r, None),
    };
    let mut w = if n.kind == "TextInput"
        && let Some(bound) = text_input_control(bld, n)
    {
        rebind_widget(bound, r)
    } else {
        ui::Widget::new(n.kind.clone(), ui::PageRef(0), r, kind)
    };
    w.opacity = effective_opacity(env) as f32;
    w.colors.background = match n.prop("color") {
        Some(Prop::Color(c)) => Some(rgba(apply_tint(*c, env.tint), 1.)),
        _ if matches!(n.kind.as_str(), "Circle" | "RoundedRectangle") && env.color[3] > 0.0 => {
            Some(rgba(apply_tint(env.color, env.tint), 1.))
        }
        _ => None,
    };
    if matches!(
        n.kind.as_str(),
        "Rectangle" | "RoundedRectangle" | "Circle" | "Ring" | "Text" | "Image" | "Canvas"
    ) {
        w.intercepts_mouse = false;
    }
    match n.kind.as_str() {
        "Text" => {
            w.text = text_lines.map_or_else(|| words(n), |lines| lines.join("\n"));
            w.colors.background = None;
            w.style = Some(push_text_style(
                bld,
                env,
                [0.0, 0.0],
                align_of(ui::Align::Center),
            ));
        }
        "TextInput" => {
            let explicit = words(n);
            if !explicit.is_empty() {
                w.text = explicit;
            }
            w.enabled = !env.disabled;
            w.intercepts_mouse = !env.disabled;
            let style = push_text_style(bld, env, [2.0, 2.0], align_of(ui::Align::Left));
            w.style = Some(style);
            if w.text.is_empty()
                && let Some(ph) = text(n.prop("placeholder")).filter(|s| !s.is_empty())
            {
                let mut hint =
                    ui::Widget::new("native_ui placeholder", ui::PageRef(0), r, ui::Kind::Label);
                hint.text = ph.to_owned();
                hint.intercepts_mouse = false;
                hint.opacity = (effective_opacity(env) * 0.5) as f32;
                hint.style = Some(style);
                bld.ui.widgets.push(w);
                bld.ui.widgets.push(hint);
                return;
            }
        }
        "Image" => {
            let Some(asset) = img_asset else { return };
            w.images
                .push(ui::ImageUse::new(asset, ui::Role::Background));
        }
        "Canvas" => match n.prop("paint") {
            Some(Prop::Callback(c)) => w.name = format!("{} {c}", super::super::CANVAS),
            _ => return,
        },
        _ if w.colors.background.is_none() => return,
        _ => {}
    }
    bld.ui.widgets.push(w);
}
