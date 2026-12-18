//! A rendered `native_ui` tree laid out as SwiftUI stacks do and lowered
//! into widgets the renderer already draws. A node's modifiers wrap it from
//! the inside out; each component instance's root is recorded as a [`Slot`].

use std::sync::LazyLock;

use kontra_lua::nui::{Node, Prop};
use kontra_ui_model as ui;

use super::super::Builder;

/// What a node draws with, inherited from the modifiers around it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Env {
    font: f64,
    weight: Option<f32>,
    color: [f64; 4],
    opacity: f64,
    disabled: bool,
    text_align: Option<ui::Align>,
    line_limit: Option<usize>,
    tint: Option<[f64; 4]>,
    image_fit: ImageFit,
    resizable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ImageFit {
    Stretch,
    Fit(Option<f64>),
    Fill(Option<f64>),
}

type Size = (f64, f64);

const WEIGHTS: &[(&str, f32)] = &[
    ("thin", 100.0),
    ("ultralight", 200.0),
    ("extralight", 200.0),
    ("light", 300.0),
    ("medium", 500.0),
    ("semibold", 600.0),
    ("demibold", 600.0),
    ("bold", 700.0),
    ("heavy", 800.0),
    ("extrabold", 800.0),
    ("black", 900.0),
];

const VISUAL_MODS: &[&str] = &[
    "offset",
    "opacity",
    "hidden",
    "foreground_color",
    "font_size",
    "bold",
    "font_weight",
    "multiline_text_alignment",
    "line_limit",
    "tint",
    "color_multiply",
    "shadow",
    "blur",
    "border",
    "effect",
    "resizable",
    "scaled_to_fit",
    "scaled_to_fill",
    "aspect_ratio",
    "background",
    "overlay",
    "rotation",
    "on_hover_gesture",
    "on_tap_gesture",
    "on_drag_gesture",
    "disabled",
    "popover",
];

fn rect(x: f64, y: f64, width: f64, height: f64) -> ui::Rect {
    ui::Rect {
        x,
        y,
        width,
        height,
    }
}

pub(super) fn lower(root: &Node, size: ui::Size, bld: &mut Builder<'_>) {
    let env = Env {
        font: 12.,
        weight: None,
        color: [255., 255., 255., 1.],
        opacity: 1.,
        disabled: false,
        text_align: None,
        line_limit: None,
        tint: None,
        image_fit: ImageFit::Stretch,
        resizable: false,
    };
    place(
        root,
        root.mods.len(),
        rect(0., 0., size.width, size.height),
        env,
        bld,
    );
}

fn num(p: Option<&Prop>) -> Option<f64> {
    p.and_then(Prop::number)
}

fn text(p: Option<&Prop>) -> Option<&str> {
    match p {
        Some(Prop::Text(t)) => Some(t),
        _ => None,
    }
}

fn arg<'a>(args: &'a [Prop], f: &str) -> Option<&'a Prop> {
    args.first().and_then(|a| a.field(f))
}

fn pads(args: &[Prop]) -> [f64; 4] {
    if let Some(n) = num(args.first()) {
        return [n; 4];
    }
    let f = |k: &str| num(arg(args, k));
    let (h, v) = (f("horizontal").unwrap_or(0.), f("vertical").unwrap_or(0.));
    [
        f("left").unwrap_or(h),
        f("top").unwrap_or(v),
        f("right").unwrap_or(h),
        f("bottom").unwrap_or(v),
    ]
}

fn alignment(words: Option<&str>) -> Size {
    let w = words.unwrap_or("center").to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|k| w.contains(k));
    let x = if has(&["leading", "left"]) {
        0.
    } else if has(&["trailing", "right"]) {
        1.
    } else {
        0.5
    };
    let y = if has(&["top"]) {
        0.
    } else if has(&["bottom"]) {
        1.
    } else {
        0.5
    };
    (x, y)
}

fn aligned(r: ui::Rect, (w, h): Size, (ax, ay): Size) -> ui::Rect {
    rect(r.x + (r.width - w) * ax, r.y + (r.height - h) * ay, w, h)
}

fn text_align(words: Option<&str>) -> Option<ui::Align> {
    let w = words?.to_ascii_lowercase();
    if w.contains("leading") || w.contains("left") {
        Some(ui::Align::Left)
    } else if w.contains("trailing") || w.contains("right") {
        Some(ui::Align::Right)
    } else if w.contains("center") {
        Some(ui::Align::Center)
    } else {
        None
    }
}

fn font_weight(p: Option<&Prop>) -> Option<f32> {
    match p {
        Some(Prop::Number(n)) if n.is_finite() => Some((*n as f32).clamp(100.0, 900.0)),
        Some(Prop::Text(s)) => {
            let lower = s.to_ascii_lowercase();
            WEIGHTS.iter().find(|&&(k, _)| k == lower).map(|&(_, w)| w)
        }
        _ => None,
    }
}

fn aspect_ratio_fit(args: &[Prop]) -> ImageFit {
    let ratio = num(args.first())
        .or_else(|| num(arg(args, "ratio")))
        .or_else(|| num(arg(args, "aspect_ratio")))
        .filter(|r| r.is_finite() && *r > 0.0);
    let mode = text(args.get(1))
        .or_else(|| text(arg(args, "content_mode")))
        .or_else(|| text(arg(args, "mode")))
        .or_else(|| text(args.first()));
    if mode.is_some_and(|m| m.eq_ignore_ascii_case("fill")) {
        ImageFit::Fill(ratio)
    } else {
        ImageFit::Fit(ratio)
    }
}

fn env_in(mut env: Env, m: &str, args: &[Prop]) -> Env {
    match (m, args.first()) {
        ("font_size", Some(Prop::Number(n))) if n.is_finite() && *n > 0. => env.font = *n,
        ("bold", Some(Prop::Bool(false))) => env.weight = None,
        ("bold", Some(Prop::Bool(true)) | None) => env.weight = Some(700.0),
        ("font_weight", p) => env.weight = font_weight(p),
        ("foreground_color", Some(Prop::Color(c))) => env.color = *c,
        ("opacity", Some(Prop::Number(n))) if n.is_finite() => {
            env.opacity = (env.opacity * *n).clamp(0.0, 1.0);
        }
        ("disabled", p) => env.disabled |= matches!(p, Some(Prop::Bool(true)) | None),
        ("multiline_text_alignment", p) => env.text_align = text_align(text(p)).or(env.text_align),
        ("line_limit", Some(Prop::Number(n))) if n.is_finite() && *n >= 1.0 => {
            env.line_limit = Some(*n as usize);
        }
        ("line_limit", _) => env.line_limit = None,
        ("tint" | "color_multiply", Some(Prop::Color(c))) => env.tint = Some(*c),
        ("resizable", p) => env.resizable = !matches!(p, Some(Prop::Bool(false))),
        ("scaled_to_fit", _) => env.image_fit = ImageFit::Fit(None),
        ("scaled_to_fill", _) => env.image_fit = ImageFit::Fill(None),
        ("aspect_ratio", _) => env.image_fit = aspect_ratio_fit(args),
        ("effect", _) => return effect_env(env, args),
        _ => {}
    }
    env
}

fn effect_env(mut env: Env, args: &[Prop]) -> Env {
    if let Some(Prop::Number(n)) = arg(args, "opacity")
        && n.is_finite()
    {
        env.opacity = (env.opacity * *n).clamp(0.0, 1.0);
    }
    if let Some(Prop::Color(c)) = arg(args, "tint").or_else(|| arg(args, "color_multiply")) {
        env.tint = Some(*c);
    }
    let kind = text(arg(args, "kind")).or_else(|| text(arg(args, "type")));
    if kind
        .is_some_and(|k| k.eq_ignore_ascii_case("tint") || k.eq_ignore_ascii_case("color_multiply"))
        && let Some(Prop::Color(c)) = arg(args, "color")
    {
        env.tint = Some(*c);
    }
    if kind.is_some_and(|k| k.eq_ignore_ascii_case("opacity"))
        && let Some(Prop::Number(n)) = arg(args, "value").or_else(|| arg(args, "amount"))
        && n.is_finite()
    {
        env.opacity = (env.opacity * *n).clamp(0.0, 1.0);
    }
    env
}

fn flexible(args: &[Prop], room: Size, child: Size, plain: Size) -> [f64; 2] {
    let axis = |offered: f64, child: f64, plain: f64, min: &str, max: &str| {
        let (lo, hi) = (num(arg(args, min)), num(arg(args, max)));
        if lo.is_none() && hi.is_none() {
            return plain;
        }
        let hi = hi.unwrap_or(child).max(lo.unwrap_or(0.));
        match offered {
            o if o > 0. => o.clamp(lo.unwrap_or(child).min(hi), hi),
            _ if hi.is_finite() => hi,
            _ => 0.,
        }
    };
    [
        axis(room.0, child.0, plain.0, "min_width", "max_width"),
        axis(room.1, child.1, plain.1, "min_height", "max_height"),
    ]
}

fn children(n: &Node) -> Vec<&Node> {
    n.children
        .iter()
        .flat_map(|c| {
            if c.kind == "ForEach" {
                children(c)
            } else {
                vec![c]
            }
        })
        .collect()
}

fn has_position(n: &Node, k: usize) -> bool {
    n.mods
        .get(..k)
        .is_some_and(|ms| ms.iter().any(|(m, _)| m == "position"))
}

fn measure(bld: &mut Builder<'_>, n: &Node, k: usize, room: Size, env: Env) -> Size {
    let Some((m, args)) = k.checked_sub(1).and_then(|i| n.mods.get(i)) else {
        return primitive_size(bld, n, room, env);
    };
    let mut inner = |room| measure(bld, n, k - 1, room, env_in(env, m, args));
    match m.as_str() {
        "frame" => {
            if has_position(n, k - 1) {
                return (0., 0.);
            }
            let (w, h) = (num(arg(args, "width")), num(arg(args, "height")));
            let (iw, ih) = inner((w.unwrap_or(room.0), h.unwrap_or(room.1)));
            let [fw, fh] = flexible(args, room, (iw, ih), (iw, ih));
            (w.unwrap_or(fw), h.unwrap_or(fh))
        }
        "padding" => {
            let [l, t, r, b] = pads(args);
            let (iw, ih) = inner((room.0 - l - r, room.1 - t - b));
            (
                if iw > 0. { iw + l + r } else { 0. },
                if ih > 0. { ih + t + b } else { 0. },
            )
        }
        "align" | "position" => (0., 0.),
        _ => inner(room),
    }
}

const NOTO_SANS: &[u8] = include_bytes!("../../../../../assets/NotoSans.ttf");

struct NotoMetrics {
    upem: f64,
    num_hmetrics: usize,
    hmtx_off: usize,
    cmap_f4_off: Option<usize>,
    cmap_f12_off: Option<usize>,
    ascii: [f64; 128],
}

impl NotoMetrics {
    fn u16(data: &[u8], off: usize) -> Option<u16> {
        let bytes: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
        Some(u16::from_be_bytes(bytes))
    }

    fn i16(data: &[u8], off: usize) -> Option<i16> {
        let bytes: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
        Some(i16::from_be_bytes(bytes))
    }

    fn u32(data: &[u8], off: usize) -> Option<u32> {
        let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
        Some(u32::from_be_bytes(bytes))
    }

    fn parse(data: &[u8]) -> Option<Self> {
        let num_tables = usize::from(Self::u16(data, 4)?);
        let mut head = None;
        let mut hhea = None;
        let mut hmtx = None;
        let mut cmap = None;
        for i in 0..num_tables {
            let rec = 12 + i * 16;
            let tag = data.get(rec..rec + 4)?;
            let off = usize::try_from(Self::u32(data, rec + 8)?).ok()?;
            match tag {
                b"head" => head = Some(off),
                b"hhea" => hhea = Some(off),
                b"hmtx" => hmtx = Some(off),
                b"cmap" => cmap = Some(off),
                _ => {}
            }
        }
        let upem = f64::from(Self::u16(data, head? + 18)?);
        if upem <= 0.0 {
            return None;
        }
        let num_hmetrics = usize::from(Self::u16(data, hhea? + 34)?);
        if num_hmetrics == 0 {
            return None;
        }
        let hmtx_off = hmtx?;
        let cmap_off = cmap?;
        let nsub = usize::from(Self::u16(data, cmap_off + 2)?);
        let (mut cmap_f4_off, mut cmap_f12_off) = (None, None);
        for i in 0..nsub {
            let sub_rel = usize::try_from(Self::u32(data, cmap_off + 8 + i * 8)?).ok()?;
            let sub = cmap_off + sub_rel;
            match Self::u16(data, sub)? {
                4 if cmap_f4_off.is_none() => cmap_f4_off = Some(sub),
                12 if cmap_f12_off.is_none() => cmap_f12_off = Some(sub),
                _ => {}
            }
        }
        let mut metrics = Self {
            upem,
            num_hmetrics,
            hmtx_off,
            cmap_f4_off,
            cmap_f12_off,
            ascii: [0.56; 128],
        };
        let ascii = std::array::from_fn(|code| metrics.lookup_advance_em(code as u32));
        metrics.ascii = ascii;
        Some(metrics)
    }

    fn glyph_id_f4(&self, cp: u16) -> Option<u16> {
        let f4 = self.cmap_f4_off?;
        let seg_count = usize::from(Self::u16(NOTO_SANS, f4 + 6)?) / 2;
        let end_base = f4 + 14;
        let start_base = end_base + 2 * seg_count + 2;
        let delta_base = start_base + 2 * seg_count;
        let ro_base = delta_base + 2 * seg_count;
        // Binary search end_codes for the first segment with end_code >= cp.
        let (mut lo, mut hi) = (0usize, seg_count);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let end = Self::u16(NOTO_SANS, end_base + mid * 2)?;
            if end < cp {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo >= seg_count {
            return Some(0);
        }
        let start = Self::u16(NOTO_SANS, start_base + lo * 2)?;
        if cp < start {
            return Some(0);
        }
        let delta = Self::i16(NOTO_SANS, delta_base + lo * 2)?;
        let ro = usize::from(Self::u16(NOTO_SANS, ro_base + lo * 2)?);
        if ro == 0 {
            Some(cp.wrapping_add_signed(delta))
        } else {
            let addr = ro_base + lo * 2 + ro + usize::from(cp - start) * 2;
            let g = Self::u16(NOTO_SANS, addr)?;
            Some(if g == 0 {
                0
            } else {
                g.wrapping_add_signed(delta)
            })
        }
    }

    fn glyph_id_f12(&self, cp: u32) -> Option<u32> {
        let f12 = self.cmap_f12_off?;
        let n_groups = usize::try_from(Self::u32(NOTO_SANS, f12 + 12)?).ok()?;
        let base = f12 + 16;
        let (mut lo, mut hi) = (0usize, n_groups);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let end = Self::u32(NOTO_SANS, base + mid * 12 + 4)?;
            if end < cp {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        if lo >= n_groups {
            return Some(0);
        }
        let start = Self::u32(NOTO_SANS, base + lo * 12)?;
        if cp < start {
            return Some(0);
        }
        let start_gid = Self::u32(NOTO_SANS, base + lo * 12 + 8)?;
        Some(start_gid + (cp - start))
    }

    fn lookup_advance_em(&self, cp: u32) -> f64 {
        let gid = u16::try_from(cp)
            .ok()
            .and_then(|bmp| self.glyph_id_f4(bmp).map(u32::from))
            .or_else(|| self.glyph_id_f12(cp))
            .unwrap_or(0) as usize;
        let idx = gid.min(self.num_hmetrics - 1);
        let adv = Self::u16(NOTO_SANS, self.hmtx_off + idx * 4).unwrap_or(600);
        f64::from(adv) / self.upem
    }

    fn advance_em(&self, c: char) -> f64 {
        let cp = c as u32;
        if let Some(&w) = self.ascii.get(cp as usize) {
            w
        } else {
            self.lookup_advance_em(cp)
        }
    }
}

static NOTO_METRICS: LazyLock<Option<NotoMetrics>> =
    LazyLock::new(|| NotoMetrics::parse(NOTO_SANS));

fn char_advance_em(c: char) -> f64 {
    if let Some(m) = NOTO_METRICS.as_ref() {
        m.advance_em(c)
    } else if c.is_ascii() {
        0.56
    } else {
        0.65
    }
}

fn line_width(line: &str, env: Env) -> f64 {
    let bold_scale = if env.weight.is_some_and(|w| w >= 600.0) {
        1.06
    } else {
        1.0
    };
    line.chars()
        .map(|c| char_advance_em(c) * env.font * bold_scale)
        .sum()
}

fn layout_lines(text: &str, max_width: f64, env: Env) -> Vec<String> {
    let wrap = max_width > 0.0 && env.line_limit != Some(1);
    let mut lines: Vec<String> = Vec::new();
    for para in text.split('\n') {
        if !wrap || line_width(para, env) <= max_width {
            lines.push(para.to_owned());
            continue;
        }
        let mut current = String::new();
        for word in para.split_whitespace() {
            if current.is_empty() {
                current.push_str(word);
                continue;
            }
            let candidate = format!("{current} {word}");
            if line_width(&candidate, env) <= max_width {
                current = candidate;
            } else {
                lines.push(current);
                current = word.to_owned();
            }
        }
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    if let Some(limit) = env.line_limit
        && lines.len() > limit
    {
        lines.truncate(limit);
        if let Some(last) = lines.last_mut()
            && !last.ends_with('…')
        {
            last.push('…');
        }
    }
    lines
}

fn measure_text(text: &str, room_w: f64, env: Env) -> Size {
    let lines = layout_lines(text, room_w, env);
    let width = lines
        .iter()
        .map(|l| line_width(l, env))
        .fold(0.0_f64, f64::max);
    (width, (lines.len().max(1) as f64) * env.font * 1.25)
}

fn fit_image(intrinsic: Size, room: Size, fit: ImageFit) -> Size {
    let (iw, ih) = intrinsic;
    let ratio = match fit {
        ImageFit::Fit(Some(r)) | ImageFit::Fill(Some(r)) => r,
        _ if iw > 0.0 && ih > 0.0 => iw / ih,
        _ => return room,
    };
    if !ratio.is_finite() || ratio <= 0.0 {
        return intrinsic;
    }
    match (room.0 > 0.0, room.1 > 0.0) {
        (false, false) => intrinsic,
        (true, false) => (room.0, room.0 / ratio),
        (false, true) => (room.1 * ratio, room.1),
        (true, true) => match fit {
            ImageFit::Stretch => room,
            ImageFit::Fit(_) | ImageFit::Fill(_) => {
                let (by_w, by_h) = ((room.0, room.0 / ratio), (room.1 * ratio, room.1));
                let pick_w = if matches!(fit, ImageFit::Fit(_)) {
                    by_w.1 <= room.1
                } else {
                    by_w.1 >= room.1
                };
                if pick_w { by_w } else { by_h }
            }
        },
    }
}

fn image_is_resizable(n: &Node, env: Env) -> bool {
    env.resizable || matches!(n.prop("resizable"), Some(Prop::Bool(true)))
}

fn image_fit_mode(n: &Node, env: Env) -> ImageFit {
    if env.image_fit != ImageFit::Stretch {
        return env.image_fit;
    }
    let ratio = num(n.prop("aspect_ratio")).filter(|r| r.is_finite() && *r > 0.0);
    match text(n.prop("content_mode"))
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("fit") => ImageFit::Fit(ratio),
        Some("fill") => ImageFit::Fill(ratio),
        _ => ratio.map_or(ImageFit::Stretch, |r| ImageFit::Fit(Some(r))),
    }
}

fn primitive_size(bld: &mut Builder<'_>, n: &Node, room: Size, env: Env) -> Size {
    match n.kind.as_str() {
        "Spacer" => (0., 0.),
        "Text" => measure_text(&words(n), room.0, env),
        "TextInput" => {
            let sample = words(n);
            let display = if sample.is_empty() {
                text(n.prop("placeholder")).unwrap_or("")
            } else {
                &sample
            };
            let (tw, th) = measure_text(display, room.0, env);
            (tw + 8.0, (th + 4.0).max(env.font * 1.5))
        }
        "Image" => {
            let intrinsic = image(bld, n).and_then(|(_, s)| s);
            if !image_is_resizable(n, env) {
                return intrinsic.unwrap_or((0., 0.));
            }
            let fit = image_fit_mode(n, env);
            match (fit, intrinsic) {
                (ImageFit::Stretch, _) => (0., 0.),
                (ImageFit::Fill(_), _) if room.0 > 0. && room.1 > 0. => room,
                (fit, Some(size)) if room.0 > 0. || room.1 > 0. => fit_image(size, room, fit),
                (ImageFit::Fit(Some(r)) | ImageFit::Fill(Some(r)), None)
                    if room.0 > 0. || room.1 > 0. =>
                {
                    fit_image((r, 1.0), room, fit)
                }
                (_, Some(size)) => size,
                (_, None) => (0., 0.),
            }
        }
        "ZStack" | "ForEach" | "ScrollView" => {
            let mut flex = false;
            let size = children(n).iter().fold((0f64, 0f64), |(w, h), c| {
                let (cw, ch) = measure(bld, c, c.mods.len(), room, env);
                flex |= fills(c);
                (w.max(cw), h.max(ch))
            });
            if flex { (0., 0.) } else { size }
        }
        "HStack" => stack(bld, n, Axis::Across, room, env).1,
        "VStack" => stack(bld, n, Axis::Down, room, env).1,
        _ => (0., 0.),
    }
}

fn fills(n: &Node) -> bool {
    has_position(n, n.mods.len())
        || n.mods
            .iter()
            .rev()
            .map(|(m, _)| m.as_str())
            .find(|m| !VISUAL_MODS.contains(m))
            .is_some_and(|m| matches!(m, "align" | "position"))
}

fn words(n: &Node) -> String {
    match n.prop("text") {
        Some(Prop::Text(t)) => t.clone(),
        Some(Prop::Number(v)) => v.to_string(),
        _ => String::new(),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Across,
    Down,
}

impl Axis {
    fn along(self, s: Size) -> f64 {
        if self == Self::Across { s.0 } else { s.1 }
    }
    fn across(self, s: Size) -> f64 {
        if self == Self::Across { s.1 } else { s.0 }
    }
    fn size(self, along: f64, across: f64) -> Size {
        if self == Self::Across {
            (along, across)
        } else {
            (across, along)
        }
    }
}

fn stack(bld: &mut Builder<'_>, n: &Node, axis: Axis, room: Size, env: Env) -> (Vec<f64>, Size) {
    let kids = children(n);
    let spacing = num(n.prop("spacing")).unwrap_or(0.);
    let mut sizes: Vec<Size> = kids
        .iter()
        .map(|c| measure(bld, c, c.mods.len(), axis.size(0., axis.across(room)), env))
        .collect();
    let gaps = spacing * kids.len().saturating_sub(1) as f64;
    // In an HStack whose unwrapped text overflows `room.0`, re-measure the
    // oversized text children within the remaining width so multi-word labels
    // wrap instead of clipping off the right edge.
    if axis == Axis::Across && room.0 > 0. {
        let total: f64 = sizes.iter().map(|s| s.0).sum::<f64>() + gaps;
        if total > room.0 {
            let non_text: f64 = kids
                .iter()
                .zip(&sizes)
                .filter(|(c, _)| c.kind != "Text")
                .map(|(_, s)| s.0)
                .sum::<f64>()
                + gaps;
            let text_count = kids.iter().filter(|c| c.kind == "Text").count();
            if text_count > 0 {
                let avail = ((room.0 - non_text).max(0.) / text_count as f64).max(1.);
                for (c, s) in kids.iter().zip(&mut sizes) {
                    if c.kind == "Text" && s.0 > avail {
                        *s = measure(bld, c, c.mods.len(), (avail, room.1), env);
                    }
                }
            }
        }
    }
    let fills = kids
        .iter()
        .zip(&sizes)
        .any(|(c, s)| axis.along(*s) <= 0. && c.kind != "Spacer");
    let grows: Vec<bool> = kids
        .iter()
        .zip(&sizes)
        .map(|(c, s)| axis.along(*s) <= 0. && (!fills || c.kind != "Spacer"))
        .collect();
    let shares = grows.iter().filter(|g| **g).count();
    let fixed: f64 = sizes.iter().map(|s| axis.along(*s)).sum::<f64>() + gaps;
    let share = if shares == 0 {
        0.
    } else {
        (axis.along(room) - fixed).max(0.) / shares as f64
    };
    let lengths: Vec<f64> = sizes
        .iter()
        .zip(&grows)
        .map(|(s, &g)| if g { share } else { axis.along(*s).max(0.) })
        .collect();
    let thick = sizes.iter().map(|s| axis.across(*s)).fold(0., f64::max);
    let thick = if kids.iter().zip(&sizes).any(|(c, s)| {
        axis.across(*s) <= 0. && !matches!(c.kind.as_str(), "Spacer" | "Text" | "TextInput")
    }) {
        thick.max(axis.across(room))
    } else {
        thick
    };
    (
        lengths,
        axis.size(if shares > 0 { 0. } else { fixed }, thick),
    )
}

#[derive(Clone, Debug)]
pub(crate) struct Slot {
    pub(super) path: String,
    pub(super) rect: ui::Rect,
    pub(super) measured: Size,
    pub(super) env: Env,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) inner: usize,
    pub(super) reads: Vec<String>,
    pub(super) open: bool,
    pub(super) rebound: bool,
    z: i32,
    parent: Option<ui::WidgetRef>,
}

fn propagate_layer(
    bld: &mut Builder<'_>,
    w_start: usize,
    s_start: usize,
    min_z: Option<i32>,
    parent: Option<ui::WidgetRef>,
) {
    for w in bld.ui.widgets.iter_mut().skip(w_start) {
        if let Some(z) = min_z {
            w.z = w.z.max(z);
        }
        if w.parent.is_none() && parent.is_some() {
            w.parent = parent;
        }
    }
    for s in bld.nui.iter_mut().skip(s_start) {
        if let Some(z) = min_z {
            s.z = s.z.max(z);
        }
        if s.parent.is_none() && parent.is_some() {
            s.parent = parent;
        }
    }
}

pub(super) fn place(n: &Node, k: usize, r: ui::Rect, env: Env, bld: &mut Builder<'_>) {
    let Some(path) = n.instance.as_ref().filter(|_| k == n.mods.len()) else {
        return place_layer(n, k, r, env, bld);
    };
    let measured = measure(bld, n, n.mods.len(), (r.width, r.height), env);
    let (start, at) = (bld.ui.widgets.len(), bld.nui.len());
    bld.nui.push(Slot {
        path: path.clone(),
        rect: r,
        measured,
        env,
        start,
        end: start,
        inner: 0,
        reads: n.reads.clone(),
        open: true,
        rebound: false,
        z: 0,
        parent: None,
    });
    place_layer(n, k, r, env, bld);
    let (end, inner) = (bld.ui.widgets.len(), bld.nui.len() - at - 1);
    if let Some(s) = bld.nui.get_mut(at) {
        (s.end, s.inner, s.open) = (end, inner, false);
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Spliced {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) old_end: usize,
    pub(super) shift: isize,
    pub(super) z_changed: bool,
    pub(super) size_changed: bool,
}

pub(super) fn splice(
    bld: &mut Builder<'_>,
    first: usize,
    size: ui::Size,
    path: &str,
    node: Option<&Node>,
) -> Option<Spliced> {
    if path.is_empty() {
        let old_end = bld.ui.widgets.len();
        bld.ui.widgets.truncate(first);
        bld.nui.clear();
        if let Some(n) = node {
            lower(n, size, bld);
        }
        let end = bld.ui.widgets.len();
        return Some(Spliced {
            start: first,
            end,
            old_end,
            shift: end as isize - old_end as isize,
            z_changed: true,
            size_changed: false,
        });
    }
    let i = bld.nui.iter().position(|s| s.path == path)?;
    let old = bld.nui.get(i).cloned()?;
    let new_measured = node.map_or((0., 0.), |n| {
        measure(
            bld,
            n,
            n.mods.len(),
            (old.rect.width, old.rect.height),
            old.env,
        )
    });
    let size_changed = (new_measured.0 - old.measured.0).abs() > 0.5
        || (new_measured.1 - old.measured.1).abs() > 0.5;
    let old_zs: Vec<i32> = bld
        .ui
        .widgets
        .get(old.start..old.end)
        .unwrap_or_default()
        .iter()
        .map(|w| w.z)
        .collect();
    let tail = bld.ui.widgets.split_off(old.end);
    bld.ui.widgets.truncate(old.start);
    let after = bld.nui.split_off(i + 1 + old.inner);
    bld.nui.truncate(i);
    match node {
        Some(n) => {
            let set_open = |nui: &mut [Slot], open: bool| {
                for (j, s) in nui.iter_mut().enumerate().take(i) {
                    if j + s.inner >= i {
                        s.open = open;
                    }
                }
            };
            set_open(&mut bld.nui, true);
            place(n, n.mods.len(), old.rect, old.env, bld);
            set_open(&mut bld.nui, false);
            propagate_layer(bld, old.start, i, Some(old.z), old.parent);
        }
        None => bld.nui.push(Slot {
            end: old.start,
            inner: 0,
            ..old.clone()
        }),
    }
    let new_end = bld.ui.widgets.len();
    let (shift, shift_signed) = (
        new_end.wrapping_sub(old.end),
        new_end as isize - old.end as isize,
    );
    let z_changed = shift_signed != 0
        || bld
            .ui
            .widgets
            .get(old.start..new_end)
            .unwrap_or_default()
            .iter()
            .zip(&old_zs)
            .any(|(w, &z)| w.z != z);
    let grown = (bld.nui.len() - i - 1).wrapping_sub(old.inner);
    let shift_parent = |parent: Option<ui::WidgetRef>| {
        parent.map(|p| {
            if p.0 >= old.end {
                ui::WidgetRef(p.0.wrapping_add(shift))
            } else {
                p
            }
        })
    };
    bld.ui.widgets.extend(tail.into_iter().map(|mut w| {
        w.parent = shift_parent(w.parent);
        w
    }));
    bld.nui.extend(after.into_iter().map(|s| Slot {
        start: s.start.wrapping_add(shift),
        end: s.end.wrapping_add(shift),
        parent: shift_parent(s.parent),
        ..s
    }));
    for (j, s) in bld.nui.iter_mut().enumerate().take(i) {
        if j + s.inner >= i {
            s.end = s.end.wrapping_add(shift);
            s.inner = s.inner.wrapping_add(grown);
        }
    }
    Some(Spliced {
        start: old.start,
        end: new_end,
        old_end: old.end,
        shift: shift_signed,
        z_changed,
        size_changed,
    })
}

const MAX_SLOT_GESTURE_DEPTH: usize = 16;

fn subtree_has_drag_in_slot(node: &Node, max_mod: usize, depth: usize) -> bool {
    let mods = node.mods.get(..max_mod).unwrap_or(&node.mods);
    for (name, args) in mods.iter().rev() {
        match name.as_str() {
            "disabled" if !matches!(args.first(), Some(Prop::Bool(false))) => return false,
            "hidden" if matches!(args.first(), Some(Prop::Bool(true)) | None) => return false,
            "on_drag_gesture" => return true,
            _ => {}
        }
    }
    if depth == 0 {
        return false;
    }
    node.children
        .iter()
        .filter(|c| c.instance.is_none())
        .any(|c| subtree_has_drag_in_slot(c, c.mods.len(), depth - 1))
}

fn place_layer(n: &Node, k: usize, r: ui::Rect, env: Env, bld: &mut Builder<'_>) {
    let Some((m, args)) = k.checked_sub(1).and_then(|i| n.mods.get(i)) else {
        return primitive(n, r, env, bld);
    };
    let inner_env = env_in(env, m, args);
    let size = |bld: &mut Builder<'_>, r: ui::Rect| {
        or_room(measure(bld, n, k - 1, (r.width, r.height), inner_env), r)
    };
    let r = match m.as_str() {
        "hidden" if matches!(args.first(), Some(Prop::Bool(true)) | None) => return,
        "rotation" => {
            let start = bld.ui.widgets.len();
            place_layer(n, k - 1, r, inner_env, bld);
            let angle = num(args.first()).unwrap_or(0.);
            let (cx, cy) = (r.x + r.width / 2., r.y + r.height / 2.);
            let (sin, cos) = angle.to_radians().sin_cos();
            for w in bld.ui.widgets.iter_mut().skip(start) {
                let (dx, dy) = (
                    w.rect.x + w.rect.width / 2. - cx,
                    w.rect.y + w.rect.height / 2. - cy,
                );
                w.rect.x = cx + dx * cos - dy * sin - w.rect.width / 2.;
                w.rect.y = cy + dx * sin + dy * cos - w.rect.height / 2.;
                w.rotation += angle;
            }
            return;
        }
        "frame" => {
            let positioned = has_position(n, k - 1);
            let own = or_room(measure(bld, n, k - 1, (r.width, r.height), inner_env), r);
            let [fw, fh] = flexible(args, (r.width, r.height), own, (r.width, r.height));
            let room = aligned(
                r,
                (
                    num(arg(args, "width")).unwrap_or(fw),
                    num(arg(args, "height")).unwrap_or(fh),
                ),
                if positioned { (0.0, 0.0) } else { (0.5, 0.5) },
            );
            if positioned {
                room
            } else {
                aligned(
                    room,
                    size(bld, room),
                    alignment(text(arg(args, "alignment"))),
                )
            }
        }
        "padding" => {
            let [l, t, rr, b] = pads(args);
            rect(
                r.x + l,
                r.y + t,
                (r.width - l - rr).max(0.),
                (r.height - t - b).max(0.),
            )
        }
        "offset" => ui::Rect {
            x: r.x + num(arg(args, "x")).unwrap_or(0.),
            y: r.y + num(arg(args, "y")).unwrap_or(0.),
            ..r
        },
        "align" => aligned(r, size(bld, r), alignment(text(args.first()))),
        "position" => {
            let (w, h) = size(bld, r);
            rect(
                r.x + num(arg(args, "x")).unwrap_or(0.),
                r.y + num(arg(args, "y")).unwrap_or(0.),
                w,
                h,
            )
        }
        "popover" => {
            let first = bld.ui.widgets.len();
            place(n, k - 1, r, inner_env, bld);
            let anchor = bounds(bld.ui.widgets.iter().skip(first).map(|w| w.rect))
                .unwrap_or_else(|| aligned(r, size(bld, r), (0.5, 0.5)));
            popover(bld, args, anchor, env);
            return;
        }
        "clipped" => {
            if matches!(args.first(), Some(Prop::Bool(false))) {
                place_layer(n, k - 1, r, inner_env, bld);
            } else {
                wrap_clipped(bld, r, [0, 0], |bld| {
                    place_layer(n, k - 1, r, inner_env, bld);
                });
            }
            return;
        }
        "on_drag_gesture" | "on_tap_gesture" | "on_hover_gesture" | "on_wheel_gesture" => {
            if !inner_env.disabled {
                let slot_has_drag = m == "on_wheel_gesture"
                    && (n.mods.iter().any(|(name, _)| name == "on_drag_gesture")
                        || subtree_has_drag_in_slot(n, k - 1, MAX_SLOT_GESTURE_DEPTH));
                gesture(bld, m, args, r, slot_has_drag);
            }
            place_layer(n, k - 1, r, inner_env, bld);
            return;
        }
        "shadow" | "blur" | "border" | "effect" => {
            place_with_layers(
                n,
                k - 1,
                r,
                inner_env,
                bld,
                |b, body| match m.as_str() {
                    "shadow" => emit_shadow(b, body, args, inner_env),
                    "blur" => emit_blur(b, body, args, inner_env),
                    "effect" => emit_effect_under(b, body, args, inner_env),
                    _ => {}
                },
                |b, body| match m.as_str() {
                    "border" => emit_border(b, body, args, inner_env),
                    "effect" => emit_effect_over(b, body, args, inner_env),
                    _ => {}
                },
            );
            return;
        }
        "background" | "overlay" => {
            let child = match args.first() {
                Some(Prop::Node(b)) => Some(b.as_ref()),
                Some(Prop::Table(_)) => match arg(args, "1").or_else(|| arg(args, "content")) {
                    Some(Prop::Node(b)) => Some(b.as_ref()),
                    _ => None,
                },
                _ => None,
            };
            let align = alignment(text(arg(args, "alignment")).or_else(|| text(args.get(1))));
            let other = |bld: &mut Builder<'_>| {
                if let Some(b) = child {
                    // Suspend outer slots' `open` flag while placing an overlay/background so
                    // overlaid components (e.g. `ModulationControl` on a knob) do not steal
                    // the host control's ranged drag rebind.
                    let suspended: Vec<usize> = bld
                        .nui
                        .iter()
                        .enumerate()
                        .filter_map(|(i, s)| s.open.then_some(i))
                        .collect();
                    for &i in &suspended {
                        if let Some(s) = bld.nui.get_mut(i) {
                            s.open = false;
                        }
                    }
                    let own = measure(bld, b, b.mods.len(), (r.width, r.height), env);
                    place(
                        b,
                        b.mods.len(),
                        aligned(r, or_room(own, r), align),
                        env,
                        bld,
                    );
                    for &i in &suspended {
                        if let Some(s) = bld.nui.get_mut(i) {
                            s.open = true;
                        }
                    }
                }
            };
            if m == "background" {
                other(bld);
                place(n, k - 1, r, inner_env, bld);
            } else {
                place(n, k - 1, r, inner_env, bld);
                other(bld);
            }
            return;
        }
        _ => r,
    };
    place(n, k - 1, r, inner_env, bld);
}

fn popover(bld: &mut Builder<'_>, args: &[Prop], a: ui::Rect, env: Env) {
    let (Some(Prop::Bool(true)), Some(Prop::Node(content))) =
        (arg(args, "visible"), arg(args, "content"))
    else {
        return;
    };
    let page = bld
        .ui
        .pages
        .first()
        .map_or((970., 600.), |p| (p.size.width, p.size.height));
    let (start, slots) = (bld.ui.widgets.len(), bld.nui.len());
    let (full_w, full_h) = or_room(
        measure(bld, content, content.mods.len(), page, env),
        rect(0., 0., a.width, a.height),
    );
    let (w, h) = (full_w.min(page.0), full_h.min(page.1));
    let overflows = full_w > page.0 + 0.5 || full_h > page.1 + 0.5;
    let gap = num(arg(args, "spacing")).unwrap_or(0.);
    let (ax, ay) = alignment(text(arg(args, "alignment")));
    let (along_x, along_y) = (a.x + (a.width - w) * ax, a.y + (a.height - h) * ay);
    let (x, y) = match text(arg(args, "direction")).unwrap_or("up") {
        "down" => (along_x, a.y + a.height + gap),
        "left" => (a.x - gap - w, along_y),
        "right" => (a.x + a.width + gap, along_y),
        _ => (along_x, a.y - gap - h),
    };
    let c = rect(x.min(page.0 - w).max(0.), y.min(page.1 - h).max(0.), w, h);
    if text(arg(args, "auto_close_when")) != Some("never")
        && let Some(Prop::Callback(close)) = arg(args, "on_auto_close")
    {
        for r in outside(page, [a, c]) {
            let mut w = ui::Widget::new(
                format!("{} {close} 0", super::TAP),
                ui::PageRef(0),
                r,
                ui::Kind::Button { momentary: true },
            );
            w.opacity = 0.;
            bld.ui.widgets.push(w);
        }
    }
    if overflows {
        let vp = ui::WidgetRef(bld.ui.widgets.len());
        let mut panel = ui::Widget::new("native_ui popover", ui::PageRef(0), c, ui::Kind::Panel);
        panel.viewport = Some([0, 0]);
        bld.ui.widgets.push(panel);
        let (body_start, body_slots) = (bld.ui.widgets.len(), bld.nui.len());
        place(
            content,
            content.mods.len(),
            rect(0., 0., full_w, full_h),
            env,
            bld,
        );
        propagate_layer(bld, body_start, body_slots, None, Some(vp));
    } else {
        place(content, content.mods.len(), c, env, bld);
    }
    for w in bld.ui.widgets.iter_mut().skip(start) {
        w.z = 1;
    }
    for s in bld.nui.iter_mut().skip(slots) {
        s.z = 1;
    }
}

fn bounds(rects: impl Iterator<Item = ui::Rect>) -> Option<ui::Rect> {
    rects
        .filter(|r| r.width > 0. && r.height > 0.)
        .map(|r| (r.x, r.y, r.x + r.width, r.y + r.height))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
        .map(|(x0, y0, x1, y1)| rect(x0, y0, x1 - x0, y1 - y0))
}

fn outside(size: (f64, f64), holes: [ui::Rect; 2]) -> Vec<ui::Rect> {
    let cuts = |edges: [f64; 4], end: f64| {
        let mut v: Vec<f64> = [0., end]
            .into_iter()
            .chain(edges.into_iter().map(|e| e.clamp(0., end)))
            .collect();
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    };
    let [p, q] = holes;
    let xs = cuts([p.x, p.x + p.width, q.x, q.x + q.width], size.0);
    let ys = cuts([p.y, p.y + p.height, q.y, q.y + q.height], size.1);
    let inside = |r: &ui::Rect, x: f64, y: f64| {
        (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y)
    };
    let mut out = Vec::new();
    for row in ys.windows(2) {
        let &[y0, y1] = row else { continue };
        let mut run: Option<f64> = None;
        for col in xs.windows(2) {
            let &[x0, x1] = col else { continue };
            let free = !holes
                .iter()
                .any(|h| inside(h, (x0 + x1) / 2., (y0 + y1) / 2.));
            match (free, run) {
                (true, None) => run = Some(x0),
                (false, Some(from)) => {
                    out.push(rect(from, y0, x0 - from, y1 - y0));
                    run = None;
                }
                _ => {}
            }
        }
        if let (Some(from), Some(&end)) = (run, xs.last()) {
            out.push(rect(from, y0, end - from, y1 - y0));
        }
    }
    out
}

fn text_input_control(bld: &Builder<'_>, n: &Node) -> Option<ui::Widget> {
    let matches_id = |w: &ui::Widget, id: &str| {
        w.hidden && super::id(&w.name) == id && matches!(w.kind, ui::Kind::TextEdit)
    };
    if let Some(id) = text(n.prop("parameter"))
        && let Some(w) = bld.ui.widgets.iter().find(|w| matches_id(w, id))
    {
        return Some(w.clone());
    }
    bld.nui
        .iter()
        .rev()
        .filter(|s| s.open)
        .flat_map(|s| &s.reads)
        .find_map(|id| bld.ui.widgets.iter().find(|w| matches_id(w, id)))
        .cloned()
}

fn place_with_layers(
    n: &Node,
    k: usize,
    r: ui::Rect,
    env: Env,
    bld: &mut Builder<'_>,
    under: impl FnOnce(&mut Builder<'_>, ui::Rect),
    over: impl FnOnce(&mut Builder<'_>, ui::Rect),
) {
    let (w_before, n_before) = (bld.ui.widgets.len(), bld.nui.len());
    place_layer(n, k, r, env, bld);
    let w_after_body = bld.ui.widgets.len();
    let body = bld
        .ui
        .widgets
        .get(w_before..w_after_body)
        .and_then(union_rect)
        .unwrap_or(r);
    under(bld, body);
    let added_under = bld.ui.widgets.len() - w_after_body;
    if added_under > 0 {
        if let Some(slice) = bld.ui.widgets.get_mut(w_before..) {
            slice.rotate_right(added_under);
        }
        for s in bld.nui.iter_mut().skip(n_before) {
            s.start += added_under;
            s.end += added_under;
        }
    }
    over(bld, body);
}

mod emit;
use emit::*;

#[cfg(test)]
mod tests {
    use super::*;

    fn node(kind: &str, mods: Vec<(&str, Vec<Prop>)>, children: Vec<Node>) -> Node {
        Node {
            kind: kind.into(),
            props: vec![("color".into(), Prop::Color([255., 0., 0., 1.]))],
            mods: mods.into_iter().map(|(m, a)| (m.into(), a)).collect(),
            children,
            instance: None,
            reads: Vec::new(),
        }
    }

    #[test]
    fn an_aligned_child_fills_its_room_and_sits_where_it_says() {
        let size = |w: f64, h: f64| {
            let named = vec![
                ("width".into(), Prop::Number(w)),
                ("height".into(), Prop::Number(h)),
            ];
            ("frame", vec![Prop::Table(named)])
        };
        let at = |words: &str| ("align", vec![Prop::Text(words.into())]);
        let panel = |words| node("Rectangle", vec![size(30., 20.), at(words)], Vec::new());
        // A page framed at its top centre, as a whole panel is.
        let framed = vec![
            ("width".into(), Prop::Number(300.)),
            ("height".into(), Prop::Number(200.)),
            ("alignment".into(), Prop::Text("top center".into())),
        ];
        let page = node(
            "ZStack",
            vec![("frame", vec![Prop::Table(framed)])],
            vec![panel("top left"), panel("bottom right")],
        );
        let picture = |_: &str| None;
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        lower(
            &page,
            ui::Size {
                width: 600.,
                height: 400.,
            },
            &mut bld,
        );
        let at: Vec<_> = bld
            .ui
            .widgets
            .iter()
            .map(|w| (w.rect.x, w.rect.y))
            .collect();
        assert_eq!(at, [(150., 100.), (420., 280.)]);
    }

    /// Conflux's module slot: a framed VStack of a header text, content
    /// that is a ZStack of aligned panels, and a spacer under it.
    #[test]
    fn a_framed_slot_gives_its_aligned_content_its_whole_width_and_the_leftover() {
        let num = |k: &str, v: f64| (k.to_owned(), Prop::Number(v));
        let at = |words: &str| ("align", vec![Prop::Text(words.into())]);
        let small = (
            "frame",
            vec![Prop::Table(vec![num("width", 30.), num("height", 20.)])],
        );
        let panel = |words| node("Rectangle", vec![small.clone(), at(words)], Vec::new());
        let mut header = node("Text", Vec::new(), Vec::new());
        header.props = vec![("text".into(), Prop::Text("FX".into()))];
        let content = node(
            "ZStack",
            Vec::new(),
            vec![panel("top left"), panel("bottom right")],
        );
        let slot = node(
            "VStack",
            vec![(
                "frame",
                vec![Prop::Table(vec![num("width", 228.), num("height", 208.)])],
            )],
            vec![header, content, node("Spacer", Vec::new(), Vec::new())],
        );
        let picture = |_: &str| None;
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let room = ui::Size {
            width: 228.,
            height: 208.,
        };
        lower(&slot, room, &mut bld);
        let panels: Vec<_> = (bld.ui.widgets.iter())
            .filter(|w| matches!(w.kind, ui::Kind::Shape(_)))
            .map(|w| (w.rect.x, w.rect.y + w.rect.height))
            .collect();
        // Left and right edges of the frame, and the content takes all the
        // height under the header: the spacer gets none.
        assert_eq!(panels, [(0., panels[0].1), (198., 208.)]);
    }

    /// An open popover draws its content beside its anchor over the page
    /// (`z` 1), with a press outside both closing it; a shut one draws none.
    #[test]
    fn an_open_popover_sits_under_its_anchor_over_the_page() {
        let num = |k: &str, v: f64| (k.to_owned(), Prop::Number(v));
        let frame = |w, h| {
            (
                "frame",
                vec![Prop::Table(vec![num("width", w), num("height", h)])],
            )
        };
        let content = node("Rectangle", vec![frame(40., 30.)], Vec::new());
        let popover = |open| {
            let args = vec![
                ("visible".to_owned(), Prop::Bool(open)),
                ("content".to_owned(), Prop::Node(Box::new(content.clone()))),
                ("direction".to_owned(), Prop::Text("down".into())),
                num("spacing", 2.),
                ("on_auto_close".to_owned(), Prop::Callback(9)),
            ];
            node(
                "Rectangle",
                vec![frame(20., 10.), ("popover", vec![Prop::Table(args)])],
                Vec::new(),
            )
        };
        let picture = |_: &str| None;
        let lowered = |n: &Node| {
            let mut bld = Builder {
                ui: ui::Interface::default(),
                assets: std::collections::HashMap::new(),
                styles: std::collections::HashMap::new(),
                picture: &picture,
                nui: Vec::new(),
            };
            let room = ui::Size {
                width: 100.,
                height: 100.,
            };
            lower(n, room, &mut bld);
            bld.ui.widgets
        };
        assert_eq!(lowered(&popover(false)).len(), 1);
        let open = lowered(&popover(true));
        let shown: Vec<_> = open
            .iter()
            .filter(|w| w.z == 1)
            .map(|w| (w.name.as_str(), w.rect))
            .collect();
        // The anchor (20 by 10) is centred at 40,45: its popover 2 under it.
        assert!(
            shown
                .iter()
                .any(|(n, r)| *n == "Rectangle" && (r.x, r.y, r.width) == (30., 57., 40.))
        );
        // The close areas cover the page but the anchor and the content:
        // a press on either never closes it.
        let content = ui::Rect::new(30, 57, 40, 30);
        let anchor = ui::Rect::new(40, 45, 20, 10);
        let strips: Vec<_> = (shown.iter())
            .filter(|(n, _)| n.ends_with(" 9 0"))
            .map(|(_, r)| *r)
            .collect();
        let overlaps = |a: &ui::Rect, b: &ui::Rect| {
            a.x < b.x + b.width
                && b.x < a.x + a.width
                && a.y < b.y + b.height
                && b.y < a.y + a.height
        };
        assert!(
            !strips
                .iter()
                .any(|s| overlaps(s, &content) || overlaps(s, &anchor))
        );
        let area: f64 = strips.iter().map(|r| r.width * r.height).sum();
        assert!((area + 40. * 30. + 20. * 10. - 970. * 600.).abs() < 1e-6);
        // An instance on the page (layer 0) rebuilt into an open popover:
        // the popover keeps its layer over the page.
        let mut shut = popover(false);
        shut.instance = Some("p".into());
        let mut opened = popover(true);
        opened.instance = Some("p".into());
        let room = ui::Size {
            width: 100.,
            height: 100.,
        };
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        lower(&shut, room, &mut bld);
        splice(&mut bld, 0, room, "p", Some(&opened));
        let over = bld.ui.widgets.iter().filter(|w| w.z == 1).count();
        assert_eq!(over, shown.len(), "a rebuild keeps the popover's layer");
    }

    /// Conflux's Random meter: a framed ZStack of a track rectangle and a
    /// faded cloud of positioned dots; the track fills the frame.
    #[test]
    fn a_framed_track_under_a_faded_dot_cloud_fills_its_frame() {
        let num = |k: &str, v: f64| (k.to_owned(), Prop::Number(v));
        let frame = |w, h| {
            (
                "frame",
                vec![Prop::Table(vec![num("width", w), num("height", h)])],
            )
        };
        let dot = node(
            "Rectangle",
            vec![
                frame(2., 2.),
                (
                    "position",
                    vec![Prop::Table(vec![num("x", 1.), num("y", 30.)])],
                ),
            ],
            Vec::new(),
        );
        let mut cloud = node(
            "ZStack",
            vec![("opacity", vec![Prop::Number(0.)])],
            vec![node("ForEach", Vec::new(), vec![dot])],
        );
        cloud.props = vec![("alignment".into(), Prop::Text("center".into()))];
        let track = node("Rectangle", Vec::new(), Vec::new());
        let meter = node("ZStack", vec![frame(4., 40.)], vec![track, cloud]);
        let picture = |_: &str| None;
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let room = ui::Size {
            width: 100.,
            height: 100.,
        };
        lower(&meter, room, &mut bld);
        let shapes: Vec<_> = (bld.ui.widgets.iter())
            .map(|w| (w.rect.width, w.rect.height, w.colors.background))
            .collect();
        assert_eq!(
            shapes.first().map(|s| (s.0, s.1)),
            Some((4., 40.)),
            "{shapes:?}"
        );
    }

    #[test]
    fn text_modifiers_font_metrics_line_limit_and_alignment_work() {
        let mut narrow = node("Text", Vec::new(), Vec::new());
        narrow.props = vec![("text".into(), Prop::Text("iiii".into()))];
        let mut wide = node("Text", vec![("bold", Vec::new())], Vec::new());
        wide.props = vec![("text".into(), Prop::Text("MMMM".into()))];
        let mut multi = node(
            "Text",
            vec![
                ("font_size", vec![Prop::Number(14.)]),
                ("bold", vec![Prop::Bool(true)]),
                (
                    "multiline_text_alignment",
                    vec![Prop::Text("leading".into())],
                ),
                ("line_limit", vec![Prop::Number(2.)]),
                ("disabled", vec![Prop::Bool(true)]),
            ],
            Vec::new(),
        );
        multi.props = vec![("text".into(), Prop::Text("one\ntwo\nthree".into()))];

        let picture = |_: &str| None;
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let env = Env {
            font: 12.,
            weight: None,
            color: [255., 255., 255., 1.],
            opacity: 1.,
            disabled: false,
            text_align: None,
            line_limit: None,
            tint: None,
            image_fit: ImageFit::Stretch,
            resizable: false,
        };
        let nw = measure(&mut bld, &narrow, narrow.mods.len(), (200., 100.), env).0;
        let ww = measure(&mut bld, &wide, wide.mods.len(), (200., 100.), env).0;
        assert!(
            ww > nw * 2.5,
            "proportional metrics expected: wide={ww} narrow={nw}"
        );

        lower(
            &multi,
            ui::Size {
                width: 120.,
                height: 60.,
            },
            &mut bld,
        );
        let w = bld.ui.widgets.first();
        assert!(w.is_some());
        if let Some(w) = w {
            assert_eq!(w.text, "one\ntwo…");
            assert!(w.opacity < 0.5, "disabled text dims opacity: {}", w.opacity);
            assert_eq!(w.rect.x, 0.0, "leading-aligned text stays flush left");
            let style = w.style.and_then(|s| bld.ui.styles.get(s.0));
            assert_eq!(style.and_then(|s| s.weight), Some(700.0));
            assert_eq!(style.and_then(|s| s.inset), Some([0.0, 0.0]));
            assert_eq!(style.map(|s| s.align), Some(ui::Align::Left));
        }
    }

    #[test]
    fn image_aspect_ratio_fit_fill_and_non_resizable_sizing() {
        let picture = |path: &str| {
            path.ends_with("banner.png").then(|| ui::ImageMeta {
                size: Some(ui::Size {
                    width: 200.,
                    height: 100.,
                }),
                ..ui::ImageMeta::default()
            })
        };
        let run = |mods: Vec<(&str, Vec<Prop>)>, resizable_prop: bool| {
            let mut img = node("Image", mods, Vec::new());
            img.props = vec![
                ("file".into(), Prop::Text("banner.png".into())),
                ("resizable".into(), Prop::Bool(resizable_prop)),
            ];
            let mut bld = Builder {
                ui: ui::Interface::default(),
                assets: std::collections::HashMap::new(),
                styles: std::collections::HashMap::new(),
                picture: &picture,
                nui: Vec::new(),
            };
            lower(
                &img,
                ui::Size {
                    width: 100.,
                    height: 100.,
                },
                &mut bld,
            );
            bld.ui
                .widgets
                .iter()
                .find(|w| matches!(w.kind, ui::Kind::Image))
                .map(|w| w.rect)
        };
        // Non-resizable keeps intrinsic 200x100 centered inside 100x100.
        let non_res = run(Vec::new(), false);
        assert_eq!(
            non_res,
            Some(ui::Rect {
                x: -50.,
                y: 0.,
                width: 200.,
                height: 100.,
            })
        );
        // Resizable + scaled_to_fit preserves 2:1 aspect inside 100x100 -> 100x50 centered.
        let fitted = run(vec![("scaled_to_fit", Vec::new())], true);
        assert_eq!(
            fitted,
            Some(ui::Rect {
                x: 0.,
                y: 25.,
                width: 100.,
                height: 50.,
            })
        );
        // Resizable via modifier + scaled_to_fill covers 100x100 at 2:1 -> 200x100 centered.
        let filled = run(
            vec![("resizable", Vec::new()), ("scaled_to_fill", Vec::new())],
            false,
        );
        assert_eq!(
            filled,
            Some(ui::Rect {
                x: -50.,
                y: 0.,
                width: 200.,
                height: 100.,
            })
        );
        // Explicit aspect_ratio(0.5, "fit") inside 100x100 -> 50x100 centered.
        let explicit = run(
            vec![(
                "aspect_ratio",
                vec![Prop::Number(0.5), Prop::Text("fit".into())],
            )],
            true,
        );
        assert_eq!(
            explicit,
            Some(ui::Rect {
                x: 25.,
                y: 0.,
                width: 50.,
                height: 100.,
            })
        );
    }

    #[test]
    fn text_input_lowers_to_text_edit_binds_ksp_and_respects_disabled() {
        let picture = |_: &str| None;
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let mut hidden_edit = ui::Widget::new(
            "@macro_name",
            ui::PageRef(0),
            ui::Rect::new(0, 0, 10, 10),
            ui::Kind::TextEdit,
        );
        hidden_edit.hidden = true;
        hidden_edit.source_id = Some(42);
        hidden_edit.text = "Macro 1".into();
        bld.ui.widgets.push(hidden_edit);

        let mut input = node("TextInput", Vec::new(), Vec::new());
        input.props = vec![("placeholder".into(), Prop::Text("Name".into()))];
        input.instance = Some("macro/0".into());
        input.reads = vec!["macro_name".into()];

        lower(
            &input,
            ui::Size {
                width: 120.,
                height: 24.,
            },
            &mut bld,
        );
        let emitted = bld.ui.widgets.get(1);
        assert!(emitted.is_some());
        if let Some(w) = emitted {
            assert_eq!(w.kind, ui::Kind::TextEdit);
            assert_eq!(w.source_id, Some(42));
            assert_eq!(w.text, "Macro 1");
            assert!(w.enabled && w.intercepts_mouse);
        }

        // Disabled TextInput disables editing and mouse interception.
        input.mods.push(("disabled".into(), vec![Prop::Bool(true)]));
        let before = bld.ui.widgets.len();
        lower(
            &input,
            ui::Size {
                width: 120.,
                height: 24.,
            },
            &mut bld,
        );
        if let Some(w) = bld.ui.widgets.get(before) {
            assert_eq!(w.kind, ui::Kind::TextEdit);
            assert!(!w.enabled && !w.intercepts_mouse);
        }
    }

    #[test]
    fn visual_effect_modifiers_emit_shadow_blur_border_and_tint() {
        let picture = |_: &str| None;
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let effect_arg = Prop::Table(vec![
            (
                "shadow".into(),
                Prop::Table(vec![
                    ("color".into(), Prop::Color([0., 0., 0., 0.5])),
                    ("radius".into(), Prop::Number(4.)),
                    ("x".into(), Prop::Number(1.)),
                    ("y".into(), Prop::Number(2.)),
                ]),
            ),
            ("blur".into(), Prop::Number(6.)),
            (
                "border".into(),
                Prop::Table(vec![
                    ("color".into(), Prop::Color([255., 255., 255., 1.])),
                    ("width".into(), Prop::Number(2.)),
                ]),
            ),
            ("tint".into(), Prop::Color([128., 255., 255., 1.])),
        ]);
        let rect = node(
            "Rectangle",
            vec![
                (
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(80.)),
                        ("height".into(), Prop::Number(40.)),
                    ])],
                ),
                ("effect", vec![effect_arg]),
            ],
            Vec::new(),
        );
        lower(
            &rect,
            ui::Size {
                width: 100.,
                height: 60.,
            },
            &mut bld,
        );
        assert!(bld.ui.widgets.iter().any(|w| w.name == "native_ui shadow"));
        assert!(bld.ui.widgets.iter().any(|w| w.name == "native_ui blur"));
        assert!(
            bld.ui
                .widgets
                .iter()
                .any(|w| w.name == "native_ui border" && matches!(w.kind, ui::Kind::Canvas(_)))
        );
        let body = bld.ui.widgets.iter().find(|w| w.name == "Rectangle");
        assert!(body.is_some());
        if let Some(body) = body {
            assert_eq!(
                body.rect,
                ui::Rect {
                    x: 10.,
                    y: 10.,
                    width: 80.,
                    height: 40.,
                }
            );
            // Red [255, 0, 0] tinted by [128, 255, 255] -> ~128 red.
            assert!(
                body.colors
                    .background
                    .is_some_and(|c| c.r >= 127 && c.r <= 129 && c.g == 0 && c.b == 0)
            );
        }
        // Border wraps the inner body rect (10, 10, 80, 40), not the 100x60 outer room,
        // and sits after the body while shadow/blur sit before it.
        let body_idx = bld
            .ui
            .widgets
            .iter()
            .position(|w| w.name == "Rectangle")
            .unwrap_or(0);
        let shadow_idx = bld
            .ui
            .widgets
            .iter()
            .position(|w| w.name == "native_ui shadow")
            .unwrap_or(usize::MAX);
        let blur_idx = bld
            .ui
            .widgets
            .iter()
            .position(|w| w.name == "native_ui blur")
            .unwrap_or(usize::MAX);
        let border_idx = bld
            .ui
            .widgets
            .iter()
            .position(|w| w.name == "native_ui border")
            .unwrap_or(0);
        assert!(shadow_idx < body_idx && blur_idx < body_idx && border_idx > body_idx);

        // Nested: `.shadow(...)` then `.border(...)` — the border wraps the
        // body, not the body grown by the inner shadow's widgets.
        let mut nested = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let shadowed = node(
            "Rectangle",
            vec![
                (
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(80.)),
                        ("height".into(), Prop::Number(40.)),
                    ])],
                ),
                (
                    "shadow",
                    vec![Prop::Table(vec![
                        ("color".into(), Prop::Color([0., 0., 0., 0.5])),
                        ("radius".into(), Prop::Number(4.)),
                        ("x".into(), Prop::Number(0.)),
                        ("y".into(), Prop::Number(2.)),
                    ])],
                ),
                (
                    "border",
                    vec![Prop::Table(vec![
                        ("color".into(), Prop::Color([255., 255., 255., 1.])),
                        ("width".into(), Prop::Number(2.)),
                    ])],
                ),
            ],
            Vec::new(),
        );
        lower(
            &shadowed,
            ui::Size {
                width: 100.,
                height: 60.,
            },
            &mut nested,
        );
        assert!(
            nested
                .ui
                .widgets
                .iter()
                .any(|w| w.name == "native_ui shadow")
        );
        assert_eq!(
            nested
                .ui
                .widgets
                .iter()
                .find(|w| w.name == "native_ui border")
                .map(|w| w.rect),
            Some(ui::Rect {
                x: 10.,
                y: 10.,
                width: 80.,
                height: 40.,
            })
        );
        assert_eq!(
            bld.ui.widgets.get(border_idx).map(|w| w.rect),
            Some(ui::Rect {
                x: 10.,
                y: 10.,
                width: 80.,
                height: 40.,
            })
        );
    }

    #[test]
    fn vstack_fits_single_axis_constrained_image_and_empty_text_input_keeps_placeholder_separate() {
        let picture = |name: &str| {
            (name == "native_ui/wide.png").then_some(ui::ImageMeta {
                size: Some(ui::Size {
                    width: 200.,
                    height: 100.,
                }),
                ..ui::ImageMeta::default()
            })
        };
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let mut img = node(
            "Image",
            vec![("resizable", vec![]), ("scaled_to_fit", vec![])],
            Vec::new(),
        );
        img.props = vec![("file".into(), Prop::Text("wide.png".into()))];
        let vstack = node("VStack", Vec::new(), vec![img]);
        lower(
            &vstack,
            ui::Size {
                width: 100.,
                height: 100.,
            },
            &mut bld,
        );
        let placed = bld.ui.widgets.iter().find(|w| w.kind == ui::Kind::Image);
        assert_eq!(
            placed.map(|w| (w.rect.width, w.rect.height)),
            Some((100., 50.))
        );

        // Empty bound TextInput keeps `w.text` empty and preserves ancestor binding across splice.
        let mut hidden_edit = ui::Widget::new(
            "@macro_name",
            ui::PageRef(0),
            ui::Rect::new(0, 0, 10, 10),
            ui::Kind::TextEdit,
        );
        hidden_edit.hidden = true;
        hidden_edit.source_id = Some(99);
        bld.ui.widgets.clear();
        bld.nui.clear();
        bld.ui.widgets.push(hidden_edit);

        let mut child = node("TextInput", Vec::new(), Vec::new());
        child.props = vec![("placeholder".into(), Prop::Text("Hint".into()))];
        child.instance = Some("parent/child".into());
        let mut parent = node("VStack", Vec::new(), vec![child.clone()]);
        parent.instance = Some("parent".into());
        parent.reads = vec!["macro_name".into()];

        let size = ui::Size {
            width: 120.,
            height: 24.,
        };
        lower(&parent, size, &mut bld);
        splice(&mut bld, 1, size, "parent/child", Some(&child));
        let edit = bld
            .ui
            .widgets
            .iter()
            .skip(1)
            .find(|w| w.kind == ui::Kind::TextEdit);
        assert_eq!(edit.and_then(|w| w.source_id), Some(99));
        assert_eq!(edit.map(|w| w.text.as_str()), Some(""));
        assert!(
            bld.ui
                .widgets
                .iter()
                .any(|w| w.name == "native_ui placeholder"
                    && w.text == "Hint"
                    && !w.intercepts_mouse)
        );
    }

    #[test]
    fn oversized_popover_scrolls_inside_viewport_and_preserves_parent_across_splice() {
        let picture = |_: &str| None;
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let page = ui::Size {
            width: 300.,
            height: 200.,
        };
        bld.ui.pages.push(ui::Page {
            size: page,
            ..ui::Page::default()
        });
        let make_row = |i: usize| {
            let mut row = node(
                "Text",
                vec![(
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(160.)),
                        ("height".into(), Prop::Number(30.)),
                    ])],
                )],
                Vec::new(),
            );
            row.props = vec![("text".into(), Prop::Text(format!("Item {i}")))];
            if i == 0 {
                row.instance = Some("pop/first".into());
            }
            row
        };
        let rows: Vec<Node> = (0..12).map(make_row).collect();
        let list = node("VStack", Vec::new(), rows);
        let anchor = node(
            "Rectangle",
            vec![
                (
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(80.)),
                        ("height".into(), Prop::Number(24.)),
                    ])],
                ),
                (
                    "popover",
                    vec![Prop::Table(vec![
                        ("visible".into(), Prop::Bool(true)),
                        ("content".into(), Prop::Node(Box::new(list))),
                        ("direction".into(), Prop::Text("down".into())),
                    ])],
                ),
            ],
            Vec::new(),
        );
        lower(&anchor, page, &mut bld);
        let vp_idx = bld.ui.widgets.iter().position(|w| w.viewport.is_some());
        assert!(
            vp_idx.is_some(),
            "oversized popover must emit a scrolling viewport"
        );
        let Some(vp_idx) = vp_idx else {
            return;
        };
        let vp = ui::WidgetRef(vp_idx);
        assert_eq!(bld.ui.widgets[vp_idx].z, 1);
        assert!(bld.ui.widgets[vp_idx].rect.height <= page.height + 0.5);
        assert!(
            bld.ui.content(vp).height > page.height,
            "viewport content height must retain full tall popover height: {:?}",
            bld.ui.content(vp)
        );
        let child_count = bld
            .ui
            .widgets
            .iter()
            .filter(|w| w.parent == Some(vp) && w.z == 1)
            .count();
        assert_eq!(child_count, 12);

        // Splicing an instance inside the popover keeps its widgets parented to the viewport.
        let mut updated = make_row(0);
        updated.props = vec![("text".into(), Prop::Text("Updated 0".into()))];
        splice(&mut bld, 0, page, "pop/first", Some(&updated));
        let spliced = bld.ui.widgets.iter().find(|w| w.text == "Updated 0");
        assert!(spliced.is_some(), "spliced row present");
        if let Some(spliced) = spliced {
            assert_eq!(spliced.parent, Some(vp));
            assert_eq!(spliced.z, 1);
        }
    }

    #[test]
    fn splice_flags_size_change_on_dynamic_growth_and_hstack_wraps_text() {
        let picture = |_: &str| None;
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let room = ui::Size {
            width: 200.,
            height: 200.,
        };
        let box_node = |h: f64| {
            let mut n = node(
                "Rectangle",
                vec![(
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(100.)),
                        ("height".into(), Prop::Number(h)),
                    ])],
                )],
                Vec::new(),
            );
            n.instance = Some("child".into());
            n
        };
        let sib = node(
            "Rectangle",
            vec![(
                "frame",
                vec![Prop::Table(vec![
                    ("width".into(), Prop::Number(100.)),
                    ("height".into(), Prop::Number(20.)),
                ])],
            )],
            Vec::new(),
        );
        let root = node("VStack", Vec::new(), vec![box_node(20.), sib]);
        lower(&root, room, &mut bld);
        // Same-size splice keeps fast path (`size_changed == false`).
        let same = splice(&mut bld, 0, room, "child", Some(&box_node(20.))).unwrap();
        assert!(!same.size_changed);
        // Grown child flags `size_changed == true` so Shown::apply_updates relayouts siblings.
        let grown = splice(&mut bld, 0, room, "child", Some(&box_node(80.))).unwrap();
        assert!(grown.size_changed);

        // Long Text inside HStack wraps instead of overflowing room.width.
        let mut bld2 = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        let mut long_text = node("Text", Vec::new(), Vec::new());
        long_text.props = vec![(
            "text".into(),
            Prop::Text("One Two Three Four Five Six Seven Eight Nine Ten".into()),
        )];
        let icon = node(
            "Rectangle",
            vec![(
                "frame",
                vec![Prop::Table(vec![
                    ("width".into(), Prop::Number(40.)),
                    ("height".into(), Prop::Number(20.)),
                ])],
            )],
            Vec::new(),
        );
        let row = node("HStack", Vec::new(), vec![icon, long_text]);
        lower(
            &row,
            ui::Size {
                width: 120.,
                height: 100.,
            },
            &mut bld2,
        );
        let text_w = bld2
            .ui
            .widgets
            .iter()
            .find(|w| matches!(w.kind, ui::Kind::Label))
            .expect("wrapped text widget");
        assert!(
            text_w.text.contains('\n'),
            "long text in narrow HStack must wrap: {:?}",
            text_w.text
        );
        assert!(
            text_w.rect.x + text_w.rect.width <= 128.,
            "wrapped text should stay near HStack room width: {:?}",
            text_w.rect
        );
    }

    #[test]
    fn nui_scrollview_circle_clipped_wheel_gesture_and_image_fill_clipping() {
        let picture = |path: &str| {
            path.ends_with("wide.png").then(|| ui::ImageMeta {
                size: Some(ui::Size {
                    width: 200.,
                    height: 100.,
                }),
                ..ui::ImageMeta::default()
            })
        };
        let mut bld = Builder {
            ui: ui::Interface::default(),
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };

        // 1. Circle primitive produces full-radius rounded rect shape using foreground_color.
        let circle = node(
            "Circle",
            vec![
                ("foreground_color", vec![Prop::Color([255., 128., 0., 1.])]),
                (
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(40.)),
                        ("height".into(), Prop::Number(40.)),
                    ])],
                ),
            ],
            Vec::new(),
        );
        // 2. ScrollView emits a clipping viewport Panel with child items parented to it.
        let mut item1 = node("Text", Vec::new(), Vec::new());
        item1.props = vec![("text".into(), Prop::Text("Row 1".into()))];
        let mut scroll = node(
            "ScrollView",
            vec![(
                "frame",
                vec![Prop::Table(vec![
                    ("width".into(), Prop::Number(120.)),
                    ("height".into(), Prop::Number(60.)),
                ])],
            )],
            vec![item1],
        );
        scroll.props = vec![("scroll_y".into(), Prop::Number(12.))];
        // 3. `clipped` modifier wraps its child inside a clipping viewport Panel.
        let clipped_rect = node(
            "Rectangle",
            vec![
                ("clipped", Vec::new()),
                (
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(50.)),
                        ("height".into(), Prop::Number(50.)),
                    ])],
                ),
            ],
            Vec::new(),
        );
        // 4. `on_wheel_gesture` emits an interactive gesture area.
        let wheel_box = node(
            "Rectangle",
            vec![
                (
                    "on_wheel_gesture",
                    vec![Prop::Table(vec![("update".into(), Prop::Callback(7))])],
                ),
                (
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(60.)),
                        ("height".into(), Prop::Number(60.)),
                    ])],
                ),
            ],
            Vec::new(),
        );
        // 5. Image with scaled_to_fill wraps overflowing image in a clipping Panel.
        let mut fill_img = node(
            "Image",
            vec![
                ("resizable", Vec::new()),
                ("scaled_to_fill", Vec::new()),
                (
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(100.)),
                        ("height".into(), Prop::Number(100.)),
                    ])],
                ),
            ],
            Vec::new(),
        );
        fill_img.props = vec![("file".into(), Prop::Text("wide.png".into()))];

        // 6. Image with scaled_to_fit and unknown intrinsic dimensions does NOT force stretch.
        let mut fit_unknown = node(
            "Image",
            vec![
                ("resizable", Vec::new()),
                ("scaled_to_fit", Vec::new()),
                (
                    "frame",
                    vec![Prop::Table(vec![
                        ("width".into(), Prop::Number(80.)),
                        ("height".into(), Prop::Number(80.)),
                    ])],
                ),
            ],
            Vec::new(),
        );
        fit_unknown.props = vec![("file".into(), Prop::Text("unknown.png".into()))];

        let root = node(
            "ZStack",
            Vec::new(),
            vec![
                circle,
                scroll,
                clipped_rect,
                wheel_box,
                fill_img,
                fit_unknown,
            ],
        );
        lower(
            &root,
            ui::Size {
                width: 400.,
                height: 300.,
            },
            &mut bld,
        );

        assert!(bld.ui.widgets.iter().any(|w| {
            matches!(w.kind, ui::Kind::Shape(ui::Shape::Rect { radius }) if (radius - 20.0).abs() < 1e-6)
        }));
        assert!(
            bld.ui
                .widgets
                .iter()
                .any(|w| { matches!(w.kind, ui::Kind::Panel) && w.viewport == Some([0, 12]) })
        );
        assert!(
            bld.ui
                .widgets
                .iter()
                .any(|w| { w.name.starts_with(super::super::WHEEL) && w.name.contains(" 7 ") })
        );
        // Overflowing ImageFit::Fill image is parented to a clipping viewport Panel.
        let fill_w = bld
            .ui
            .widgets
            .iter()
            .find(|w| matches!(w.kind, ui::Kind::Image) && (w.rect.width - 200.0).abs() < 1e-6)
            .expect("filled image");
        let clip_parent = fill_w
            .parent
            .expect("ImageFit::Fill must have clipping parent");
        assert!(matches!(
            bld.ui.widgets[clip_parent.0].kind,
            ui::Kind::Panel
        ));
        assert_eq!(bld.ui.widgets[clip_parent.0].viewport, Some([0, 0]));

        // ImageFit::Fit with unknown intrinsic size must not set stretch = [true, true].
        let unknown_asset = bld
            .ui
            .assets
            .iter()
            .find(|a| a.path.ends_with("unknown.png"))
            .expect("unknown.png asset");
        let ui::AssetKind::Image(unknown_meta) = unknown_asset.kind else {
            panic!("image asset");
        };
        assert_eq!(unknown_meta.stretch, [false, false]);

        // `nui::order()` places interactive gesture widgets above decorative overlays at z=0.
        let ordered = super::super::order(&bld, 0);
        let drag_pos = ordered
            .iter()
            .position(|r| bld.ui.widgets[r.0].name.starts_with(super::super::WHEEL))
            .expect("wheel gesture in paint order");
        let last_visual_pos = ordered
            .iter()
            .rposition(|r| {
                matches!(
                    bld.ui.widgets[r.0].kind,
                    ui::Kind::Image | ui::Kind::Shape(_)
                )
            })
            .expect("visual layer in paint order");
        assert!(
            drag_pos > last_visual_pos,
            "interactive gesture ({drag_pos}) must sit above decorative overlays ({last_visual_pos})"
        );
    }

    #[test]
    fn drag_and_wheel_on_ranged_slot_emit_one_knob_and_child_switch_never_steals_it() {
        let mut ui = ui::Interface::default();
        let mut cutoff = ui::Widget::new(
            "$Cutoff",
            ui::PageRef(0),
            ui::Rect::new(0, 0, 50, 50),
            ui::Kind::Knob {
                range: ui::Range {
                    min: 0.0,
                    max: 100.0,
                    step: Some(1.0),
                    default: 0.0,
                },
                display: ui::Display::default(),
            },
        );
        cutoff.hidden = true;
        cutoff.source_id = Some(10);

        let mut bypass = ui::Widget::new(
            "$Bypass",
            ui::PageRef(0),
            ui::Rect::new(0, 0, 20, 20),
            ui::Kind::Switch,
        );
        bypass.hidden = true;
        bypass.source_id = Some(11);
        ui.widgets.extend([cutoff, bypass]);

        let frame_mod = |w: f64, h: f64| {
            (
                "frame",
                vec![Prop::Table(vec![
                    ("width".into(), Prop::Number(w)),
                    ("height".into(), Prop::Number(h)),
                ])],
            )
        };
        let mut knob_body = node(
            "Rectangle",
            vec![
                (
                    "on_drag_gesture",
                    vec![Prop::Table(vec![("update".into(), Prop::Callback(2))])],
                ),
                (
                    "on_wheel_gesture",
                    vec![Prop::Table(vec![("update".into(), Prop::Callback(3))])],
                ),
                (
                    "on_tap_gesture",
                    vec![Prop::Table(vec![("double".into(), Prop::Callback(4))])],
                ),
                frame_mod(48.0, 48.0),
            ],
            Vec::new(),
        );
        knob_body.instance = Some("0.knob".into());
        knob_body.reads = vec!["Cutoff".into()];

        // Child switch inside an outer ranged slot must NOT climb up and steal Cutoff.
        let mut inner_switch = node(
            "Rectangle",
            vec![
                (
                    "on_drag_gesture",
                    vec![Prop::Table(vec![("update".into(), Prop::Callback(8))])],
                ),
                frame_mod(24.0, 24.0),
            ],
            Vec::new(),
        );
        inner_switch.instance = Some("0.switch".into());
        inner_switch.reads = vec!["Bypass".into()];

        let mut root = node(
            "HStack",
            vec![frame_mod(120.0, 60.0)],
            vec![knob_body, inner_switch],
        );
        root.instance = Some("0".into());
        root.reads = vec!["Cutoff".into()];

        let picture = |_: &str| None;
        let mut bld = Builder {
            ui,
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        lower(
            &root,
            ui::Size {
                width: 120.0,
                height: 60.0,
            },
            &mut bld,
        );

        let visible_knobs: Vec<_> = bld
            .ui
            .widgets
            .iter()
            .filter(|w| !w.hidden && matches!(w.kind, ui::Kind::Knob { .. }))
            .collect();
        assert_eq!(
            visible_knobs.len(),
            1,
            "RotarySlider with drag + wheel must emit exactly one rebound Knob, got {}",
            visible_knobs.len()
        );
        assert_eq!(visible_knobs[0].source_id, Some(10));
        assert!(
            !bld.ui
                .widgets
                .iter()
                .any(|w| w.name.starts_with(super::super::WHEEL)),
            "ranged control with drag + wheel must not emit a duplicate blocking wheel button"
        );
        assert!(
            bld.ui
                .widgets
                .iter()
                .any(|w| w.name.starts_with(super::super::DRAG) && w.name.contains(" 8 ")),
            "inner switch slot must keep its own Lua drag callback instead of stealing Cutoff"
        );
    }

    #[test]
    fn outer_wheel_container_does_not_steal_ranged_slot_from_inner_drag_child() {
        let mut ui = ui::Interface::default();
        let mut cutoff = ui::Widget::new(
            "$Cutoff",
            ui::PageRef(0),
            ui::Rect::new(0, 0, 48, 48),
            ui::Kind::Knob {
                range: ui::Range {
                    min: 0.0,
                    max: 100.0,
                    step: Some(1.0),
                    default: 50.0,
                },
                display: ui::Display::default(),
            },
        );
        cutoff.hidden = true;
        cutoff.source_id = Some(10);
        ui.widgets.push(cutoff);

        let frame_mod = |w: f64, h: f64| {
            (
                "frame",
                vec![Prop::Table(vec![
                    ("width".into(), Prop::Number(w)),
                    ("height".into(), Prop::Number(h)),
                ])],
            )
        };
        let inner_drag = node(
            "Rectangle",
            vec![
                (
                    "on_drag_gesture",
                    vec![Prop::Table(vec![("update".into(), Prop::Callback(2))])],
                ),
                frame_mod(48.0, 48.0),
            ],
            Vec::new(),
        );
        let mut outer_wheel = node(
            "VStack",
            vec![
                (
                    "on_wheel_gesture",
                    vec![Prop::Table(vec![("update".into(), Prop::Callback(1))])],
                ),
                frame_mod(120.0, 60.0),
            ],
            vec![inner_drag],
        );
        outer_wheel.instance = Some("0".into());
        outer_wheel.reads = vec!["Cutoff".into()];

        let picture = |_: &str| None;
        let mut bld = Builder {
            ui,
            assets: std::collections::HashMap::new(),
            styles: std::collections::HashMap::new(),
            picture: &picture,
            nui: Vec::new(),
        };
        lower(
            &outer_wheel,
            ui::Size {
                width: 120.0,
                height: 60.0,
            },
            &mut bld,
        );

        let visible_knobs: Vec<_> = bld
            .ui
            .widgets
            .iter()
            .filter(|w| !w.hidden && matches!(w.kind, ui::Kind::Knob { .. }))
            .collect();
        assert_eq!(visible_knobs.len(), 1);
        assert_eq!(
            (visible_knobs[0].rect.width, visible_knobs[0].rect.height),
            (48.0, 48.0),
            "descendant on_drag_gesture must own RangedSlot instead of outer 120x60 wheel container"
        );
    }
}
