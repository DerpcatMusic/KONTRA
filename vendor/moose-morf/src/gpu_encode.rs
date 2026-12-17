#![forbid(unsafe_code)]
//! Reusable [`ResolvedScene`] -> `(GpuPrimitive, GpuStyle, ColorRampAtlas)` encoder for `MorfEditor`.
//! Vector draws become path tiles (`PrimitiveKind::Path`: exact-area fills, capsule-SDF strokes) and column spans,
//! tiled once per geometry, scale and clip and re-emitted from that cache on later frames. Welds and inexact quads
//! (per-corner radii, squircles, wide borders, any gradient) become SDF shapes (`PrimitiveKind::Shape`), evaluated
//! per pixel as the CPU compositor does. Text is glyph outlines (`PrimitiveKind::Glyph`) read from the
//! [`GlyphCurves`] texture, which holds each glyph's curves once; the faceless fallback font is whole-pixel quads.
//! Nothing is rasterized on the CPU for the GPU. Clip rects ride in the style buffer (`clip_id` = style index + 1),
//! as do tile records.

use core::f32::consts::{PI, TAU};
use core::ops::Range;
use morf::font::{FontFace, Segment, hint_ppem_for_px};
use morf::geometry::Point;
use morf::geometry::vector::{Border, BorderAlign, Cap, Draw, FillRule, Gradient, Paint, Path, PathCmd, detect_circular_arc};
use morf::gpu::path::{PathTile, PathTiles};
use morf::gpu::stroke::{StrokeRun, StrokeScratch, clipped_stroke_rect};
use morf::gpu::glyph::{Curve, CurvesFull, GlyphCurveKey, GlyphCurves, GlyphSlot};
use morf::gpu::{BlendMode, ColorMatrix, ColorRampAtlas, ColorStop, EffectOp, GpuPrimitive, GpuStyle, PathTileMode, PrimitiveKind, WIDE_COUNT, backdrop_blur_region, backdrop_effect_region, fold_effects, wide_header};
use morf::text::{quantize_subpixel_x, wrap_lines};
use morf::theme::LinearRgba;
use morf::image::{Image, ImageFilter, ImageFormat, ImageStyle, fit_rect, resolve_nine_slice};
use morf::{PaintCmd, Rect, ResolvedScene, TextAlign};
use morf_hal_native::{GpuBackdrop, GpuEffectOp, GpuFrameEffects, GpuLayer, RecordArena, Split};

use crate::images::{DATA_TEXTURE_SIDE, DataSlots, ImageSlots};

/// Why a frame could not be drawn by the GPU primitives alone (the CPU pixmap is presented instead).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fallback {
    /// The frame's own glyphs do not fit the glyph curve texture, even emptied.
    GlyphCurves,
    /// The frame's own images do not fit the image texture, even emptied.
    Images,
    /// A CPU-only blend mode (such as `BlendMode::Overlay`) appeared in the frame.
    BlendMode,
    /// The frame's own shader data buffers do not fit the R32F data texture, even emptied.
    ShaderData,
    /// The frame names more than 256 distinct custom fill shaders (the primitive slot is a byte).
    Shaders,
}

impl Fallback {
    /// Every reason, in [`Self::index`] order.
    pub const ALL: [Self; 5] = [Self::GlyphCurves, Self::Images, Self::BlendMode, Self::ShaderData, Self::Shaders];
    #[must_use] pub const fn index(self) -> usize { self as usize }
}

/// Reusable encoder translating a `morf::ResolvedScene` into 32-byte `GpuPrimitive`s,
/// 48-byte `GpuStyle`s, and deduplicated OKLab `ColorRampAtlas` rows without per-frame reallocations.
type ClipEntry = ([f32; 4], u32, u32);
type SavedLayerClips = (u32, Vec<ClipEntry>);

#[derive(Debug, Default)]
pub struct GpuSceneEncoder {
    prims: Vec<GpuPrimitive>,
    styles: Vec<GpuStyle>,
    /// The scene's opaque whole-viewport background, cleared to rather than drawn (see [`Self::cover`]).
    cover: Option<[f32; 4]>,
    ramps: ColorRampAtlas,
    /// Device-px clip bbox, its `clip_id` (style index + 1), and nearest non-rect ancestor `clip_id` (`0` = rect-only).
    clip_stack: Vec<ClipEntry>,
    /// Active compositing blend mode for subsequent primitives.
    blend: BlendMode,
    stop_buf: Vec<ColorStop>,
    /// Set once the last [`Self::encode`] met a command the GPU primitives cannot draw.
    fallback: Option<Fallback>,
    /// Glyph outlines (font units) the GPU reads; uploaded by row as glyphs are added.
    curves: GlyphCurves,
    /// The curve texture filled during this encode (its earlier glyph prims are stale).
    curves_full: bool,
    curve_buf: Vec<Curve>,
    /// Plates of the shape being encoded: device-px rect and corner radii (reused, no per-frame allocation).
    plates: Vec<([f32; 4], [f32; 4])>,
    /// Device-px damage rects outside which [`Self::encode`] emits nothing (`cull_len == 0` encodes all).
    cull: [[f32; 4]; 16],
    cull_len: usize,
    tiler: PathTiles,
    strokes: StrokeScratch,
    /// Local-origin cached vector draws (fills & strokes) in a stable slab indexed by `by_geom` / `by_drawing`.
    cached: Vec<Option<CachedGeo>>,
    free_cached: Vec<usize>,
    by_geom: std::collections::HashMap<u64, Vec<usize>, std::hash::BuildHasherDefault<WordHasher>>,
    by_drawing: std::collections::HashMap<(u64, u32, u32), usize, std::hash::BuildHasherDefault<WordHasher>>,
    record_arena: RecordArena,
    persistent_records: bool,
    frame: u64,
    images: ImageSlots,
    /// Last encoded device-px screen bounds per image ID (used for targeted tile damage on compute updates).
    image_rects: Vec<(u64, [u32; 4])>,
    /// An image did not fit the image texture during this encode.
    images_full: bool,
    /// A single image could not fit even an empty atlas (retrying cannot help).
    images_unfit: bool,
    data: DataSlots,
    /// A shader data buffer did not fit the R32F data texture during this encode, or any atlas reset on last encode.
    data_full: bool, data_unfit: bool, atlas_reset: bool,
    /// The custom fill shaders this encode drew, by slot (`GpuPrimitive::shader`): id + SPIR-V/MSL/HLSL.
    shaders: Vec<morf_hal_native::GpuShader<'static>>,
    /// Custom effect shaders (`post.vert` + user SPIR-V) by slot (`GpuEffectOp::Custom::slot`).
    effect_shaders: Vec<morf_hal_native::GpuShader<'static>>,
    effect_ops: Vec<GpuEffectOp>,
    layers: Vec<GpuLayer>,
    layer_splits: Vec<Split>,
    backdrops: Vec<GpuBackdrop>,
    /// Active layer stack during encoding: `(layer_id, saved_clip_stack)`.
    layer_stack: Vec<SavedLayerClips>, culled_layer_depth: u32,
    /// Shaped lines by content hash, so a steady frame shapes (and allocates for) only text it has not drawn
    /// recently. Entries unused for [`SHAPE_KEEP_FRAMES`] frames are dropped.
    shapes: std::collections::HashMap<u64, Vec<ShapeEntry>>,
    /// Each keyed drawing's cull extent ([`ResolvedScene::keyed`]), so a culled encode skips a drawing it has seen
    /// in one rect test. Entries unused for [`SHAPE_KEEP_FRAMES`] frames are dropped.
    drawn: std::collections::HashMap<u64, DrawnExtent, std::hash::BuildHasherDefault<WordHasher>>,
    /// This encode's skipped runs: first command (after any cover) and count, in order.
    skips: Vec<(usize, usize)>,
    /// How many times the last encode ran `detect_circular_arc` (only on draws that survived clip and cull).
    arc_detects: usize,
}

/// A keyed drawing's device-px extent at one scale: `Some(rect)` holds every rect its draws are culled by
/// (`None` inside: it draws nothing); `None` when a command is not a vector draw, so it is never skipped.
#[derive(Debug, Clone, Copy)]
struct DrawnExtent { scale_bits: u32, extent: Option<Option<[f32; 4]>>, used: u64 }

/// Hashes a drawing id (a counter) in one folded multiply.
#[derive(Debug, Default)]
struct WordHasher(u64);
impl std::hash::Hasher for WordHasher {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, bytes: &[u8]) { for &b in bytes { self.write_u64(u64::from(b)); } }
    #[inline] fn write_u32(&mut self, x: u32) { self.write_u64(u64::from(x)); }
    #[inline] fn write_u64(&mut self, x: u64) { let m = u128::from(self.0 ^ x) * 0x9e37_79b9_7f4a_7c15; self.0 = (m as u64) ^ ((m >> 64) as u64); }
}

/// A shaped line and what it was shaped from: face, size, axes and text.
#[derive(Debug)]
struct ShapeEntry { face: u64, size: u32, axes: u64, text: Box<str>, used: u64, glyphs: std::sync::Arc<[(usize, morf::font::ShapedGlyph)]> }
/// Frames a shaped line stays cached after it was last drawn.
const SHAPE_KEEP_FRAMES: u64 = 600;
/// Maximum unclipped local fill extent (device px) tiled at local origin; larger fills tile viewport-clipped.
const MAX_LOCAL_FILL_EXTENT: f32 = 4096.0;

#[derive(Debug)]
enum CachedKind {
    Fill { tiles: Vec<PathTile>, mode: PathTileMode },
    Stroke { runs: Vec<StrokeRun> },
}

/// One local-origin vector draw's encoded tiles or stroke runs for one scale.
#[derive(Debug)]
struct CachedGeo {
    draw: Draw,
    norm: [f32; 2],
    scale_bits: u32,
    hash: u64,
    kind: CachedKind,
    records: Vec<GpuStyle>,
    arena_range: Option<Range<u32>>,
    used: u64,
}

impl GpuSceneEncoder {
    #[must_use] pub fn new() -> Self { Self::default() }
    /// Replaces the image atlas slots with `side` texels (before first use).
    pub fn set_image_side(&mut self, side: u32) { self.images = ImageSlots::new_side(side); }
    /// Routes cached path/stroke records through the persistent `DEVICE_LOCAL` `Records` SSBO (binding 6).
    /// Callers with `true` must pass `record_arena().pending_uploads()` to `GpuPresenter::submit_frame_records`
    /// and call [`Self::records_sent`] once dispatched.
    pub fn set_persistent_records(&mut self, on: bool) {
        if self.persistent_records == on { return; }
        self.cached.clear(); self.free_cached.clear(); self.by_geom.clear(); self.by_drawing.clear();
        self.record_arena.clear(); self.persistent_records = on;
    }
    #[inline] #[must_use] pub const fn persistent_records(&self) -> bool { self.persistent_records }
    #[inline] #[must_use] pub const fn record_arena(&self) -> &RecordArena { &self.record_arena }
    #[inline] pub fn records_sent(&mut self) { self.record_arena.mark_sent(); }
    /// Whether the last [`Self::encode`] drew every visible command. When `false`, present the CPU pixmap.
    #[inline] #[must_use] pub const fn is_complete(&self) -> bool { self.fallback.is_none() }
    /// Total internal `encode_once` passes executed over the encoder's lifetime.
    #[inline] #[must_use] pub const fn encode_passes(&self) -> u64 { self.frame }
    /// Why the last [`Self::encode`] was incomplete.
    #[inline] #[must_use] pub const fn fallback(&self) -> Option<Fallback> { self.fallback }
    /// Whether the last [`Self::encode`] reset any GPU atlas (promoting partial damage to a full frame).
    #[inline] #[must_use] pub const fn atlas_reset(&self) -> bool { self.atlas_reset }
    #[inline] #[must_use] pub const fn glyph_curves(&self) -> &GlyphCurves { &self.curves }
    #[inline] #[must_use] pub const fn glyph_curves_mut(&mut self) -> &mut GlyphCurves { &mut self.curves }
    #[inline] #[must_use] pub fn prims(&self) -> &[GpuPrimitive] { &self.prims }
    /// How many commands the last encode passed over without looking at them: keyed drawings outside the cull.
    #[inline] #[must_use] pub fn skipped_commands(&self) -> usize { self.skips.iter().map(|r| r.1).sum() }
    /// How many draws reached `detect_circular_arc` during the last encode.
    #[inline] #[must_use] pub const fn arc_detect_calls(&self) -> usize { self.arc_detects }
    /// The last encode's opaque whole-viewport background, folded into the clear instead of drawn.
    #[inline] #[must_use] pub const fn cover(&self) -> Option<[f32; 4]> { self.cover }
    #[inline] #[must_use] pub fn styles(&self) -> &[GpuStyle] { &self.styles }
    /// The custom fill shaders the last encode's `Shader` primitives name, by slot (pass as `GpuFrame::shaders`).
    #[inline] #[must_use] pub fn shaders(&self) -> &[morf_hal_native::GpuShader<'static>] { &self.shaders }
    /// Layer, backdrop, and custom effect-shader tables for [`morf_hal_native::GpuPresenter::submit_frame_effects`].
    #[inline] #[must_use] pub fn effects(&self) -> GpuFrameEffects<'_> {
        GpuFrameEffects { effect_shaders: &self.effect_shaders, effect_ops: &self.effect_ops, layers: &self.layers, layer_splits: &self.layer_splits, backdrops: &self.backdrops }
    }
    #[inline] #[must_use] pub const fn ramp_atlas(&self) -> &ColorRampAtlas { &self.ramps }
    #[inline] #[must_use] pub const fn ramp_atlas_mut(&mut self) -> &mut ColorRampAtlas { &mut self.ramps }
    /// The image texture's slots and staged uploads.
    #[inline] #[must_use] pub const fn images_mut(&mut self) -> &mut ImageSlots { &mut self.images }
    #[inline] #[must_use] pub const fn images(&self) -> &ImageSlots { &self.images }
    /// Last encoded device-px screen rect `[x, y, w, h]` for `image_id`, if visible in the scene.
    #[must_use] pub fn image_screen_rect(&self, image_id: u64) -> Option<[u32; 4]> {
        let mut out: Option<[u32; 4]> = None;
        for &(id, r) in &self.image_rects {
            if id != image_id { continue; }
            out = Some(match out {
                None => r,
                Some(b) => {
                    let x = b[0].min(r[0]);
                    let y = b[1].min(r[1]);
                    let x1 = b[0].saturating_add(b[2]).max(r[0].saturating_add(r[2]));
                    let y1 = b[1].saturating_add(b[3]).max(r[1].saturating_add(r[3]));
                    [x, y, x1 - x, y1 - y]
                }
            });
        }
        out
    }
    #[inline] #[must_use] pub const fn data_mut(&mut self) -> &mut DataSlots { &mut self.data }
    #[inline] #[must_use] pub const fn data(&self) -> &DataSlots { &self.data }

    /// Limits the next [`Self::encode`] calls to commands that overlap `rect` (device px), so a partial-damage
    /// frame encodes and uploads only what its tiles can show. `None` encodes everything.
    pub fn set_cull(&mut self, rect: Option<[f32; 4]>) {
        if let Some(r) = rect { self.cull[0] = r; self.cull_len = 1; } else { self.cull_len = 0; }
    }
    /// Limits the next [`Self::encode`] calls to commands overlapping at least one rect in `rects` (device px),
    /// preserving exact L-shaped / disjoint tile culling without inflating to a full-screen bounding box.
    pub fn set_cull_rects(&mut self, rects: &[[f32; 4]]) {
        if rects.is_empty() { self.cull_len = 0; }
        else if rects.len() <= self.cull.len() { self.cull[..rects.len()].copy_from_slice(rects); self.cull_len = rects.len(); }
        else { self.cull[0] = rects.iter().copied().reduce(union).unwrap_or([0.0; 4]); self.cull_len = 1; }
    }
    #[inline] fn overlaps_cull(&self, r: [f32; 4]) -> bool { self.cull_len == 0 || self.cull[..self.cull_len].iter().any(|&c| overlaps(r, c)) }
    #[inline] fn culled(&self, r: [f32; 4]) -> bool { self.layer_stack.is_empty() && !self.overlaps_cull(r) }

    /// Clears encoded primitives, styles, and active clips while retaining backing capacities.
    pub fn clear(&mut self) {
        self.prims.clear(); self.styles.clear(); self.clip_stack.clear();
        self.shaders.clear(); self.effect_shaders.clear(); self.effect_ops.clear();
        self.layers.clear(); self.layer_splits.clear(); self.backdrops.clear();
        self.layer_stack.clear(); self.culled_layer_depth = 0; self.blend = BlendMode::SrcOver;
    }

    /// Emits an SDF arc / rotary knob ring primitive with HDR-capable linear RGBA fill (`RGB > 1.0` preserved).
    pub fn push_arc(&mut self, rect_px: [f32; 4], start_rad: f32, sweep_rad: f32, thickness_px: f32, round_caps: bool, linear_rgba: [f32; 4]) {
        if !rect_px.iter().all(|v| v.is_finite()) || rect_px[2] <= 0.0 || rect_px[3] <= 0.0 { return; }
        if !thickness_px.is_finite() || thickness_px <= 0.0 || !sweep_rad.is_finite() || sweep_rad.abs() <= 1e-6 { return; }
        let sid = self.push_solid(linear_rgba);
        self.push_prim(GpuPrimitive::arc(rect_px, normalize_start_rad(start_rad), sweep_rad, thickness_px, round_caps, sid, 0));
    }

    /// Emits an HDR-capable emissive solid rounded quad (`hdr_rgb_a` RGB channels may exceed `1.0` for Visage bloom).
    pub fn encode_emissive_quad(&mut self, rect_px: [f32; 4], radius_px: f32, hdr_rgb_a: [f32; 4]) {
        if !rect_px.iter().all(|v| v.is_finite()) || rect_px[2] <= 0.0 || rect_px[3] <= 0.0 { return; }
        let r_q8 = (if radius_px.is_finite() { radius_px.clamp(0.0, 255.996) } else { 0.0 } * 256.0).round() as u32;
        let sid = self.push_solid(hdr_rgb_a);
        self.push_prim(GpuPrimitive { rect_px, kind_flags_radius: (PrimitiveKind::Quad as u32) | (r_q8 << 16), style_id: sid, clip_id: 0, payload: 0.0 });
    }

    /// Emits an HDR oscilloscope / audio visualizer polyline (round-capped oriented segment quads) from physical pixel points.
    pub fn push_audio_scope(&mut self, points_px: &[[f32; 2]], thickness_px: f32, hdr_rgba: [f32; 4]) {
        if !thickness_px.is_finite() || thickness_px <= 0.0 { return; }
        let sid = self.push_solid(hdr_rgba);
        let clip_id = self.current_clip_blend();
        let area = self.cull[..self.cull_len].iter().copied().reduce(union).unwrap_or([-1e7, -1e7, 2e7, 2e7]);
        self.strokes.encode_points_px(points_px, thickness_px, Cap::Round, area, sid, clip_id, &mut self.styles, &mut self.prims);
    }

    /// Encodes `scene` at physical `scale` into reusable primitive/style buffers.
    /// Pass `prepend_clear` on partial-damage tile passes (`LOAD_OP_LOAD`) so damaged tiles reset background cleanly.
    pub fn encode(&mut self, scene: &ResolvedScene, scale: f32, viewport: [u32; 2], prepend_clear: Option<[f32; 4]>) {
        // Uploads no frame carried (CPU presents) that grew past a whole texture: send the visible images/data whole instead.
        let mut reset = false;
        let image_side = self.images.side();
        if self.images.pending_bytes() > (image_side * image_side * 4) as usize { self.images.reset(); reset = true; }
        if self.data.pending_bytes() > (DATA_TEXTURE_SIDE * DATA_TEXTURE_SIDE * 4) as usize { self.data.reset(); reset = true; }
        let mut clear = prepend_clear;
        if reset && self.cull_len > 0 { self.set_cull(None); clear = None; }
        let (images_was_empty, data_was_empty) = (self.images.is_empty(), self.data.is_empty());
        self.encode_once(scene, scale, viewport, clear);
        let images_hopeless = self.images_full && (self.images_unfit || images_was_empty);
        let data_hopeless = self.data_full && (self.data_unfit || data_was_empty);
        if images_hopeless || data_hopeless {
            if self.images_full { self.images.reset(); reset = true; }
            if self.data_full { self.data.reset(); reset = true; }
            if self.fallback.is_none() {
                self.fallback = Some(if images_hopeless { Fallback::Images } else { Fallback::ShaderData });
            }
        } else if self.curves_full || self.images_full || self.data_full {
            // Start a full texture over with only this frame's glyphs, images or shader data (sent again whole).
            reset = true;
            if self.curves_full { self.curves.reset(); }
            if self.images_full { self.images.reset(); }
            if self.data_full { self.data.reset(); }
            if self.cull_len > 0 { self.set_cull(None); clear = None; }
            self.encode_once(scene, scale, viewport, clear);
            if self.curves_full { self.fallback = Some(Fallback::GlyphCurves); }
            else if self.images_full { self.images.reset(); self.fallback = Some(Fallback::Images); }
            else if self.data_full { self.data.reset(); self.fallback = Some(Fallback::ShaderData); }
        }
        self.atlas_reset = reset;
    }

    fn encode_once(&mut self, scene: &ResolvedScene, scale: f32, viewport: [u32; 2], prepend_clear: Option<[f32; 4]>) {
        self.clear();
        self.images.begin_pass();
        if self.cull_len == 0 { self.image_rects.clear(); }
        (self.fallback, self.curves_full, self.images_full, self.images_unfit, self.data_full, self.data_unfit, self.arc_detects) = (None, false, false, false, false, false, 0);
        self.images.begin_encode();
        self.data.begin_encode();
        self.frame += 1;
        let frame = self.frame;
        self.record_arena.reclaim(frame);
        if frame.is_multiple_of(SHAPE_KEEP_FRAMES) {
            self.evict_cached(frame);
            self.shapes.retain(|_, v| { v.retain(|e| frame - e.used < SHAPE_KEEP_FRAMES); !v.is_empty() });
            self.drawn.retain(|_, d| frame - d.used < SHAPE_KEEP_FRAMES);
        }
        let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let vp = [0.0, 0.0, viewport[0] as f32, viewport[1] as f32];
        // A leading opaque, square-cornered solid quad over the whole viewport is the frame's clear colour: the
        // render pass clears to it (a full frame) or the tile clear paints it, and it is not drawn again.
        let mut cmds = scene.commands.as_slice();
        self.cover = None;
        if let Some(PaintCmd::Quad { rect, radius: [0.0, 0.0, 0.0, 0.0], fill: Some(Paint::Solid(c)), stroke: None, .. }) = cmds.first()
            && c[3] >= 1.0 && rect.x * s <= 0.0 && rect.y * s <= 0.0 && (rect.x + rect.w) * s >= vp[2] && (rect.y + rect.h) * s >= vp[3] {
            (self.cover, cmds) = (Some(*c), &cmds[1..]);
        }
        if let Some(cc) = prepend_clear.map(|cc| self.cover.unwrap_or(cc)) && cc[3] > 0.0 && vp[2] > 0.0 && vp[3] > 0.0 {
            let sid = self.push_solid(cc);
            self.push_prim(GpuPrimitive { rect_px: vp, kind_flags_radius: PrimitiveKind::Quad as u32, style_id: sid, clip_id: 0, payload: 0.0 });
        }
        let first = scene.commands.len() - cmds.len();
        self.plan_skips(scene, first, s);
        let skips = std::mem::take(&mut self.skips);
        let (mut i, mut ki, mut next) = (0, 0usize, skips.iter().peekable());
        while let Some(cmd) = cmds.get(i) {
            if let Some(&(at, len)) = next.next_if(|r| r.0 == i) && self.layer_stack.is_empty() { i = at + len; continue; }
            i += 1;
            if self.culled_layer_depth > 0 {
                match cmd { PaintCmd::PushLayer { .. } => self.culled_layer_depth += 1, PaintCmd::PopLayer => self.culled_layer_depth -= 1, _ => {} }
                continue;
            }
            match cmd {
                PaintCmd::SetBlend(m) => if m.gpu_supported() { self.blend = *m; } else { self.fallback = Some(Fallback::BlendMode); }
                PaintCmd::PushClip(r) => self.push_clip(scaled_rect(*r, s), vp),
                PaintCmd::PushRoundedClip { rect, radius, squircle_n } => self.push_rounded_clip(scaled_rect(*rect, s), radius.map(|v| v * s), *squircle_n, vp),
                PaintCmd::PushPathClip { path, rule } => self.push_path_clip(&path.transform(s, s, 0.0, 0.0), *rule, vp),
                PaintCmd::PopClip => { self.clip_stack.pop(); }
                PaintCmd::Quad { rect, radius, squircle_n, fill, stroke } => {
                    let sr = scaled_rect(*rect, s);
                    if sr[2] <= 0.0 || sr[3] <= 0.0 { continue; }
                    let clip = self.clip(vp);
                    let padded = pad_rect(sr, 1.0 + stroke.as_ref().map_or(0.0, |b| (b.width * s).max(0.0)));
                    if !overlaps(padded, clip) || self.culled(padded) { continue; }
                    if fill.is_none() && stroke.as_ref().is_none_or(|b| b.width <= 0.0) { continue; }
                    if !quad_exact(*rect, *radius, *squircle_n, fill.as_ref(), stroke.as_ref(), s) {
                        let n = if squircle_n.is_finite() { squircle_n.clamp(2.0, 8.0) } else { 2.0 };
                        self.plates.clear();
                        self.plates.push((sr, clamp_radii(*radius, sr[2], sr[3], s)));
                        self.push_shape(0.0, n, fill.as_ref().unwrap_or(&CLEAR), stroke.as_ref(), s, clip);
                        continue;
                    }
                    let avg_r = radius[0].max(0.0) * s;
                    let (border, bw_q4) = stroke.as_ref().filter(|b| b.width > 0.0).map_or(([0.0; 4], 0u32), |b| match b.paint {
                        Paint::Solid(c) => (c, ((b.width * s).clamp(0.0, 15.9375) * 16.0).round() as u32),
                        Paint::Gradient(_) => ([0.0; 4], 0),
                    });
                    let (fill_linear, payload) = match fill {
                        Some(Paint::Solid(lin)) => (*lin, 0.0),
                        None if border[3] > 0.0 => ([0.0; 4], 0.0),
                        None => continue,
                        Some(Paint::Gradient(grad)) => {
                            let (stops, dir) = match grad {
                                // `quad_exact` let through only edge-to-edge horizontal (dir 0) or vertical (dir 1) ramps.
                                Gradient::Linear { start, end, stops } => (stops.as_slice(), u32::from(start.x == end.x)),
                                Gradient::Radial { stops, .. } | Gradient::Conic { stops, .. } | Gradient::LinearEx { stops, .. }
                                | Gradient::FocalRadial { stops, .. } | Gradient::ConicEx { stops, .. }
                                | Gradient::BoxLinear { stops, .. } | Gradient::BoxRadial { stops, .. } => (stops.as_slice(), 3u32),
                            };
                            (gradient_peak_rgba(stops), (self.bake_stops(stops) * 4 + dir + 1) as f32)
                        }
                    };
                    let r_q8 = (avg_r.clamp(0.0, 255.996) * 256.0).round() as u32;
                    let sid = self.push_style(GpuStyle { fill_linear, border_linear: border, specular_linear: [0.0; 4] });
                    self.push_prim(GpuPrimitive { rect_px: sr, kind_flags_radius: (PrimitiveKind::Quad as u32) | ((bw_q4 & 0xff) << 8) | (r_q8 << 16), style_id: sid, clip_id: 0, payload });
                }
                PaintCmd::TopSpecular { rect, radius, color } => {
                    let sr = scaled_rect(*rect, s);
                    if sr[2] <= 0.0 || sr[3] <= 0.0 || !overlaps(sr, self.clip(vp)) || self.culled(sr) { continue; }
                    let r_q8 = (((radius[0] + radius[1] + radius[2] + radius[3]) * 0.25 * s).clamp(0.0, 255.996) * 256.0).round() as u32;
                    let sid = self.push_style(GpuStyle { fill_linear: [0.0; 4], border_linear: [0.0; 4], specular_linear: color.to_linear_rgba().to_array() });
                    self.push_prim(GpuPrimitive { rect_px: sr, kind_flags_radius: (PrimitiveKind::Quad as u32) | (r_q8 << 16), style_id: sid, clip_id: 0, payload: 0.0 });
                }
                PaintCmd::Shadow { rect, radius, offset, blur, spread, color, inset } => {
                    let lin = color.to_linear_rgba().to_array();
                    if !lin[3].is_finite() || lin[3] <= 0.0 { continue; }
                    let Some(g) = morf::gpu::ShadowGeom::new(scaled_rect(*rect, s), radius.map(|r| r * s), [offset[0] * s, offset[1] * s], *blur * s, *spread * s, *inset) else { continue; };
                    let padded = pad_rect(g.bounds, 1.0);
                    if !overlaps(padded, self.clip(vp)) || self.culled(padded) { continue; }
                    let sid = self.push_style(GpuStyle { fill_linear: lin, border_linear: g.box_ch, specular_linear: g.box_radii });
                    if *inset { self.styles.push(GpuStyle { fill_linear: g.elem_radii, ..GpuStyle::default() }); }
                    self.push_prim(GpuPrimitive::shadow(g.bounds, g.sigma, *inset, sid, 0));
                }
                PaintCmd::Draw(draw) => self.encode_draw(draw, [0.0, 0.0], None, false, s, vp),
                PaintCmd::Draws { draws, offset } => {
                    let cmd_idx = first + i - 1;
                    while scene.keyed.get(ki).is_some_and(|k| k.start < cmd_idx) { ki += 1; }
                    let drawing = scene.keyed.get(ki).filter(|k| k.start == cmd_idx && k.len == 1).map(|k| k.drawing);
                    for (draw_idx, draw) in draws.iter().enumerate() {
                        self.encode_draw(draw, *offset, drawing.map(|d| (d, draw_idx as u32)), true, s, vp);
                    }
                }
                PaintCmd::Shader { rect, radii, shader, params, time, pointer, hovered, data, image, ramp } => {
                    let sr = scaled_rect(*rect, s);
                    let padded = pad_rect(sr, 1.0);
                    if sr[2] <= 0.0 || sr[3] <= 0.0 || !overlaps(padded, self.clip(vp)) || self.culled(padded) { continue; }
                    let slot = shader_slot(&mut self.shaders, shader.id, shader.spirv, shader.msl, shader.hlsl);
                    // The slot is a byte: a frame of more than 256 distinct shaders cannot be complete.
                    let Ok(slot) = u8::try_from(slot) else {
                        self.shaders.pop();
                        self.fallback = Some(Fallback::Shaders);
                        continue;
                    };
                    let (mut data_rect, mut img_rect, mut ramp_info) = ([0.0f32; 4], [0.0f32; 4], [0.0f32; 4]);
                    if shader.extended {
                        if let Some(d) = data && let [dw, dh] = d.size() && dw > 0 && dh > 0 {
                            if dw > DATA_TEXTURE_SIDE || dh > DATA_TEXTURE_SIDE { (self.data_full, self.data_unfit) = (true, true); }
                            else if !self.data_full {
                                if let Some(at) = self.data.place(d) { data_rect = [at[0] as f32, at[1] as f32, dw as f32, dh as f32]; } else { self.data_full = true; }
                            }
                        }
                        if let Some(img) = image {
                            let t = img.texels();
                            if t.format() == ImageFormat::Rgba8 {
                                let [iw, ih] = t.size();
                                if iw > 0 && ih > 0 {
                                    if iw > self.images.side() || ih > self.images.side() { (self.images_full, self.images_unfit) = (true, true); }
                                    else if !self.images_full {
                                        if let Some(at) = self.images.place(&t) { img_rect = [at[0] as f32, at[1] as f32, iw as f32, ih as f32]; } else { self.images_full = true; }
                                    }
                                }
                            }
                        }
                        if let Some(stops) = ramp && !stops.is_empty() { ramp_info = [self.bake_stops(stops) as f32, 1.0, 0.0, 0.0]; }
                    }
                    let header = self.styles.len() as u32;
                    let ext_hdr = [[pointer[0] * s, pointer[1] * s, f32::from(u8::from(*hovered)), s], radii.map(|v| v * s), data_rect, img_rect, ramp_info];
                    let compact_hdr = [[0.0, 0.0, 0.0, s]];
                    let hdr: &[[f32; 4]] = if shader.extended { &ext_hdr } else { &compact_hdr };
                    self.push_vec4s(hdr.iter().copied().chain(pack_f32_vec4s(params)));
                    self.push_prim(GpuPrimitive::shader(sr, radii[0] * s, slot, header, 0, *time));
                }
                PaintCmd::Image { rect, image, style } => self.encode_image([rect.x, rect.y, rect.w, rect.h], image, style, s, vp),
                PaintCmd::Weld { plates, k, fill, stroke } => {
                    if !k.is_finite() { continue; }
                    let clip = self.clip(vp);
                    self.plates.clear();
                    self.plates.extend(plates.iter().filter(|(r, rad)| r.w > 0.0 && r.h > 0.0 && rad.is_finite()).map(|(r, rad)| {
                        let sr = scaled_rect(*r, s);
                        (sr, [(rad * s).clamp(0.0, sr[2].min(sr[3]) * 0.5); 4])
                    }));
                    self.push_shape((k * s).max(0.0), 2.0, &Paint::Solid(fill.to_linear_rgba().to_array()), stroke.as_ref(), s, clip);
                }
                PaintCmd::Text { rect, text, size_px, color, font, weight, axes, align, max_lines, wrap } => {
                    let (clip, srect, ssz) = (self.clip(vp), scaled_rect(*rect, s), (*size_px * s).max(1.0));
                    let col = color.to_linear_rgba().to_array();
                    if let Some(face) = font {
                        if face.units_per_em == 0 { continue; }
                        let (mut axis_buf, mut axis_len) = ([("", 0.0f32); 4], 0usize);
                        for (tag, val) in axes { if axis_len < 4 && let Ok(t) = core::str::from_utf8(tag) { axis_buf[axis_len] = (t, *val); axis_len += 1; } }
                        if *weight != 400 && axis_len < 4 && !axis_buf[..axis_len].iter().any(|(t, _)| *t == "wght") { axis_buf[axis_len] = ("wght", f32::from(*weight)); axis_len += 1; }
                        let axis_pairs = &axis_buf[..axis_len];
                        let (axes_hash, face_hash, sc) = (hash_axes(axis_pairs), face.content_hash(), ssz / f32::from(face.units_per_em));
                        let hint_ppem = hint_ppem_for_px(ssz);
                        let glyph_h = (f32::from(face.ascent) - f32::from(face.descent)) * sc;
                        let line_h = ((f32::from(face.ascent) - f32::from(face.descent) + f32::from(face.line_gap.max(0))) * sc).max(ssz * 1.15);
                        let sid = self.push_style(GpuStyle { fill_linear: col, border_linear: [sc, 0.0, 0.0, 0.0], specular_linear: [0.0; 4] });
                        for_each_text_line(text, srect, *wrap, *max_lines, ssz, line_h, Some(glyph_h), clip, |l| face.measure_text_width(l, ssz, axis_pairs), |line, line_y| {
                            let shaped = self.shaped(face, face_hash, axes_hash, line, ssz, axis_pairs);
                            let lx = align_x(srect, *align, shaped.last().map_or(0.0, |(_, g)| g.x_offset + g.x_advance));
                            let by = (line_y + f32::from(face.ascent.max(0)) * sc).round() as i32;
                            for (fi, sg) in shaped.iter() {
                                let gx = lx + sg.x_offset;
                                if gx + sg.x_advance + ssz < clip[0] || gx - ssz > clip[0] + clip[2] { continue; }
                                let (px_x, subpx_x) = quantize_subpixel_x(gx, ssz);
                                let gface = face.face_at(*fi);
                                if gface.units_per_em == 0 { continue; }
                                let ghash = if *fi == 0 { face_hash } else { gface.content_hash() };
                                let (gsc, gsid) = if *fi == 0 || gface.units_per_em == face.units_per_em {
                                    (sc, sid)
                                } else {
                                    let s2 = ssz / f32::from(gface.units_per_em);
                                    (s2, self.push_style(GpuStyle { fill_linear: col, border_linear: [s2, 0.0, 0.0, 0.0], specular_linear: [0.0; 4] }))
                                };
                                let key = GlyphCurveKey { font_hash: ghash, axes_hash, glyph_id: sg.glyph_id, hint_ppem };
                                let Some(GlyphSlot::At(base)) = self.curves.get(key).or_else(|| self.add_glyph(gface, key, axis_pairs)) else { continue };
                                let bb = self.curves.texels()[base as usize];
                                let o = [px_x as f32 + f32::from(subpx_x) * 0.25, by as f32];
                                let gr = [o[0] + bb[0] * gsc - 0.5, o[1] - bb[3] * gsc - 0.5, (bb[2] - bb[0]) * gsc + 1.0, (bb[3] - bb[1]) * gsc + 1.0];
                                if overlaps(gr, clip) && !self.culled(gr) { self.push_prim(GpuPrimitive::glyph(gr, base, gsid, 0)); }
                            }
                        });
                    } else {
                        let width = |l: &str| l.chars().count() as f32 * ssz * 0.56;
                        let sid = self.push_solid(col);
                        for_each_text_line(text, srect, *wrap, *max_lines, ssz, ssz * 1.25, None, clip, width, |line, line_y| {
                            self.push_fallback_line(line, align_x(srect, *align, width(line)), line_y, ssz, sid, clip);
                        });
                    }
                }
                PaintCmd::BackdropBlur { rect, radius, blur_px, tint } => {
                    let sigma = (*blur_px * s).max(0.0);
                    let op = [EffectOp::Blur { radius: sigma }];
                    self.encode_backdrop_cmd(*rect, *radius, *tint, s, viewport, if sigma > 0.0 { &op[..] } else { &[] }, Some(sigma), 0.0);
                }
                PaintCmd::BackdropEffect { rect, radius, effects, tint } => {
                    let ops = effects.to_ops(s);
                    self.encode_backdrop_cmd(*rect, *radius, *tint, s, viewport, &ops, None, effects.reach_px(s));
                }
                PaintCmd::PushLayer { bounds, opacity, blend, mask, effects } => {
                    let (reach, sb) = (effects.reach_px(s), scaled_rect(*bounds, s));
                    if self.culled(pad_rect(sb, reach)) { self.culled_layer_depth = 1; continue; }
                    let rect = clamp_u32_rect(pad_rect(sb, reach), viewport);
                    let ops = effects.to_ops(s);
                    let (effects_start, effects_len, tail_matrix_vec4) = self.pack_effect_ops(&ops);
                    let mask_vec4 = mask.as_ref().map(|m| {
                        let sm = if (s - 1.0).abs() > 1e-6 { m.transform(s, s, 0.0, 0.0) } else { m.clone() };
                        self.pack_alpha_mask(&sm, sb, [rect[0] as f32, rect[1] as f32])
                    });
                    let clip = self.clip_stack.last().map(|&(c, _, _)| clamp_u32_rect(c, viewport));
                    let layer_id = self.layers.len() as u32;
                    self.layers.push(GpuLayer { rect, opacity: opacity.clamp(0.0, 1.0), blend: *blend, tail_matrix_vec4, mask_vec4, effects_start, effects_len, clip });
                    self.layer_splits.push(Split::PushLayer { prim: self.prims.len() as u32, layer: layer_id });
                    let saved = core::mem::take(&mut self.clip_stack);
                    self.layer_stack.push((layer_id, saved));
                }
                PaintCmd::PopLayer => {
                    if let Some((layer_id, saved_clips)) = self.layer_stack.pop() {
                        self.clip_stack = saved_clips;
                        self.layer_splits.push(Split::PopLayer { prim: self.prims.len() as u32, layer: layer_id });
                    }
                }
            }
        }
        self.skips = skips;
    }

    /// Fills `skips` with container groups (zgui `Pass::descends`, `c41886b`) and keyed drawings outside `cull`,
    /// so a culled encode passes over whole subtrees without touching per-leaf maps or commands.
    fn plan_skips(&mut self, scene: &ResolvedScene, first: usize, s: f32) {
        self.skips.clear();
        if self.cull_len == 0 { return; }
        let mut skip_until = first;
        for g in &scene.groups {
            if g.len == 0 || g.start < skip_until { continue; }
            let b = g.bounds;
            if !self.overlaps_cull([b.x * s - 2.0, b.y * s - 2.0, b.w * s + 4.0, b.h * s + 4.0])
                && let Some(end) = g.start.checked_add(g.len).filter(|&e| e <= scene.commands.len())
            {
                self.skips.push((g.start - first, g.len));
                skip_until = end;
            }
        }
        let (group_skips, sb, frame) = (self.skips.len(), s.to_bits(), self.frame);
        let mut gi = 0usize;
        for k in &scene.keyed {
            let Some(at) = k.start.checked_sub(first) else { continue };
            if gi > 0 && at < self.skips[gi - 1].0 { gi = 0; }
            while gi < group_skips && self.skips[gi].0 + self.skips[gi].1 <= at { gi += 1; }
            if gi < group_skips && at >= self.skips[gi].0 && at + k.len <= self.skips[gi].0 + self.skips[gi].1 { continue; }
            let Some(cmds) = k.start.checked_add(k.len).and_then(|end| scene.commands.get(k.start..end)) else { continue };
            let offset = match cmds { [PaintCmd::Draws { offset, .. }] => *offset, _ => [0.0, 0.0] };
            let d = self.drawn.entry(k.drawing).or_insert(DrawnExtent { scale_bits: !sb, extent: None, used: frame });
            if d.scale_bits != sb { (d.scale_bits, d.extent) = (sb, span_extent(cmds, s)); }
            d.used = frame;
            if let Some(extent) = d.extent && extent.is_none_or(|r| !self.overlaps_cull([r[0] + offset[0] * s, r[1] + offset[1] * s, r[2], r[3]])) {
                self.skips.push((at, k.len));
            }
        }
        if self.skips.len() > group_skips { self.skips.sort_unstable_by_key(|r| r.0); }
    }

    fn encode_clipped(&mut self, ops: &[Draw], offset: [f32; 2], is_local: bool, s: f32, vp: [f32; 4], push: impl FnOnce(&mut Self)) {
        let (prims, styles) = (self.prims.len(), self.styles.len());
        push(self);
        let cr = self.clip(vp);
        if cr[2] > 0.0 && cr[3] > 0.0 && !self.culled(cr) {
            for op in ops { self.encode_draw(op, offset, None, is_local, s, vp); }
        }
        self.clip_stack.pop();
        // Nothing inside drew (culled, empty): drop the clip's style too, so no primitive-less style uploads.
        if self.prims.len() == prims { self.styles.truncate(styles); }
    }

    fn encode_draw(&mut self, draw: &Draw, offset: [f32; 2], keyed: Option<(u64, u32)>, is_local: bool, s: f32, vp: [f32; 4]) {
        let (ox, oy) = (offset[0] * s, offset[1] * s);
        match draw {
            Draw::Clip { rect, ops } => {
                let raw = geo_rect(*rect, s, [ox, oy]);
                self.encode_clipped(ops, offset, is_local, s, vp, |this| this.push_clip(raw, vp));
            }
            Draw::ClipRounded { rect, radii, squircle_n, ops } => {
                let raw = geo_rect(*rect, s, [ox, oy]);
                self.encode_clipped(ops, offset, is_local, s, vp, |this| this.push_rounded_clip(raw, radii.map(|v| v * s), *squircle_n, vp));
            }
            Draw::ClipPath { path, rule, ops } => {
                let scaled = path.transform(s, s, ox, oy);
                self.encode_clipped(ops, offset, is_local, s, vp, |this| this.push_path_clip(&scaled, *rule, vp));
            }
            Draw::Fill { paint, .. } | Draw::Stroke { paint, .. } | Draw::Polyline { paint, .. } => {
                let Some(local_db) = draw_extent(draw, s) else { return; };
                let (clip, db) = (self.clip(vp), shift_rect(local_db, [ox, oy]));
                if !db.iter().all(|v| v.is_finite()) || !overlaps(db, clip) || self.culled(db) { return; }
                if let Draw::Stroke { path, paint, style } = draw && style.dash.is_empty() && style.cap != Cap::Square {
                    self.arc_detects += 1;
                    if let Some((cx, cy, r, start, sweep)) = detect_circular_arc(path) {
                        let thick = style.width * s;
                        let outer = r * s + thick.max(1.0) * 0.5;
                        let sr = [cx * s + ox - outer, cy * s + oy - outer, outer * 2.0, outer * 2.0];
                        if thick.is_finite() && thick > 0.0 && sweep.is_finite() && sweep.abs() > 1e-6 && overlaps(sr, clip) && !self.culled(sr) {
                            let sid = self.path_style_shifted(paint, [ox, oy], [0.0, 0.0], s);
                            self.push_prim(GpuPrimitive::arc_paint(sr, normalize_start_rad(start), sweep, thick, style.cap == Cap::Round, matches!(paint, Paint::Gradient(_)), sid, 0));
                        }
                        return;
                    }
                }
                if let Draw::Fill { path, rule, .. } = draw && (local_db[2] > MAX_LOCAL_FILL_EXTENT || local_db[3] > MAX_LOCAL_FILL_EXTENT) {
                    self.tiler.clear();
                    self.tiler.fill(&path.transform(s, s, ox, oy), *rule, clip);
                    if self.tiler.tiles.is_empty() { return; }
                    let (sid, clip_id) = (self.path_style_shifted(paint, [ox, oy], [0.0, 0.0], s), self.current_clip_blend());
                    emit_tiles(&mut self.styles, &mut self.prims, if self.layer_stack.is_empty() { &self.cull[..self.cull_len] } else { &[] }, [0.0, 0.0], None, &self.tiler.records, &self.tiler.tiles, PathTileMode::from(*rule), sid, clip_id);
                    return;
                }
                let norm = if is_local { [0.0, 0.0] } else { draw_origin(draw) };
                let dev_shift = [ox + norm[0] * s, oy + norm[1] * s];
                let slot = self.cached_geo(draw, norm, keyed, s);
                let visible = match self.cached[slot].as_ref() {
                    Some(CachedGeo { kind: CachedKind::Fill { tiles, .. }, .. }) => tiles.iter().any(|t| { let r = shift_rect(t.rect, dev_shift); overlaps(r, clip) && !self.culled(r) }),
                    Some(CachedGeo { kind: CachedKind::Stroke { runs }, .. }) => runs.iter().any(|run| clipped_stroke_rect(run.bounds, dev_shift, clip).is_some_and(|r| !self.culled(r))),
                    None => false,
                };
                if !visible { return; }
                let (sid, clip_id) = (self.path_style_shifted(paint, [ox, oy], dev_shift, s), self.current_clip_blend());
                let Some(entry) = self.cached[slot].as_ref() else { return; };
                let cull: &[[f32; 4]] = if self.layer_stack.is_empty() { &self.cull[..self.cull_len] } else { &[] };
                let hit = |r: [f32; 4]| cull.is_empty() || cull.iter().any(|&c| overlaps(r, c));
                match &entry.kind {
                    CachedKind::Fill { tiles, mode } => if let Some(range) = &entry.arena_range {
                        for t in tiles {
                            let r = shift_rect(t.rect, dev_shift);
                            if overlaps(r, clip) && hit(r) {
                                self.prims.push(GpuPrimitive::path_persistent(r, range.start + t.first, t.count, *mode, sid, clip_id));
                            }
                        }
                    } else {
                        emit_tiles(&mut self.styles, &mut self.prims, cull, dev_shift, Some(clip), &entry.records, tiles, *mode, sid, clip_id);
                    },
                    CachedKind::Stroke { runs } => {
                        let (base_v4, persist) = match &entry.arena_range {
                            Some(range) => (range.start * 3, true),
                            None => {
                                let b = self.styles.len() as u32 * 3;
                                self.styles.extend_from_slice(&entry.records);
                                (b, false)
                            }
                        };
                        for run in runs {
                            let Some(r) = clipped_stroke_rect(run.bounds, dev_shift, clip) else { continue; };
                            if !hit(r) { continue; }
                            let first = base_v4 + run.first_vec4;
                            self.prims.push(if persist {
                                GpuPrimitive::stroke_persistent(r, first, run.segs, run.closed, run.union, run.cap, run.join, sid, clip_id)
                            } else {
                                GpuPrimitive::stroke(r, first, run.segs, run.closed, run.union, run.cap, run.join, sid, clip_id)
                            });
                        }
                    }
                }
            }
            Draw::Columns { rect, spans, peak, rms } => {
                let r = geo_rect(*rect, s, [ox, oy]);
                if spans.is_empty() || r[2] <= 0.0 || r[3] <= 0.0 || !overlaps(r, self.clip(vp)) || self.culled(r) { return; }
                let sid = self.push_style(GpuStyle { fill_linear: *peak, border_linear: *rms, specular_linear: [0.0; 4] });
                let n = u32::try_from(spans.len()).unwrap_or(u32::MAX);
                let first = self.push_vec4s((n >= WIDE_COUNT).then(|| wide_header(n)).into_iter().chain(spans.iter().map(|&[lo, hi, rl, rh]| {
                    let (a, b, c, d) = (lo * s + oy, hi * s + oy, rl * s + oy, rh * s + oy);
                    [a.min(b), a.max(b), c.min(d), c.max(d)]
                })));
                self.push_prim(GpuPrimitive::columns(r, first, n, sid, 0));
            }
            Draw::Wedge { center, radius, start_angle, sweep, paint } => {
                let r = radius * s;
                if !r.is_finite() || r <= 0.0 || !sweep.is_finite() || sweep.abs() <= 1e-6 { return; }
                let sr = [center.x * s + ox - r, center.y * s + oy - r, r * 2.0, r * 2.0];
                if !sr.iter().all(|v| v.is_finite()) || !overlaps(sr, self.clip(vp)) || self.culled(sr) { return; }
                let sid = self.path_style_shifted(paint, [ox, oy], [0.0, 0.0], s);
                self.push_prim(GpuPrimitive::wedge(sr, normalize_start_rad(*start_angle), *sweep, matches!(paint, Paint::Gradient(_)), sid, 0));
            }
            Draw::GraphFill { rect, values, baseline, fill_pos, fill_neg } => {
                let r = geo_rect(*rect, s, [ox, oy]);
                if values.is_empty() || r[2] <= 0.0 || r[3] <= 0.0 || !baseline.is_finite() || !overlaps(r, self.clip(vp)) || self.culled(r) { return; }
                let sid = self.push_style(GpuStyle { fill_linear: *fill_pos, border_linear: *fill_neg, specular_linear: [*baseline * s + oy, 0.0, 0.0, 0.0] });
                let n = u32::try_from(values.len()).unwrap_or(u32::MAX);
                let first = self.push_vec4s((n >= WIDE_COUNT).then(|| wide_header(n)).into_iter().chain(
                    values.chunks(4).map(|ch| core::array::from_fn(|j| ch.get(j).map_or(0.0, |&v| v * s + oy)))
                ));
                self.push_prim(GpuPrimitive::graph_fill(r, first, n, sid, 0));
            }
            Draw::Image { rect, image, style } => self.encode_image([rect.x + offset[0], rect.y + offset[1], rect.w, rect.h], image, style, s, vp),
            Draw::Hit { .. } => {}
        }
    }

    fn encode_image(&mut self, rect: [f32; 4], image: &Image, style: &ImageStyle, s: f32, vp: [f32; 4]) {
        let (sr, ss) = (rect.map(|v| v * s), style.scaled(s));
        if sr[2] <= 0.0 || sr[3] <= 0.0 || ss.tint[3].is_nan() || ss.tint[3] <= 0.0 { return; }
        let t = image.texels();
        let ([w, h], [ox, oy], lut) = (t.size(), t.origin(), t.format() != ImageFormat::Rgba8);
        let img_r = fit_rect(sr, [w, h], ss.fit, ss.texel_scale);
        let vis = intersect(sr, img_r);
        let has_radii = ss.radii.iter().any(|&r| r.is_finite() && r > 0.0);
        let check_r = pad_rect(vis, if has_radii { 1.0 } else { 0.0 });
        if vis[2] <= 0.0 || vis[3] <= 0.0 || !overlaps(check_r, self.clip(vp)) || self.culled(check_r) { return; }
        if self.images_full { return; }
        if w > self.images.side() || h > self.images.side() {
            if ss.nine_slice.is_some() || ox != 0 || oy != 0 || t.is_gpu_only() {
                (self.images_full, self.images_unfit) = (true, true);
                return;
            }
            self.encode_tiled_image(sr, img_r, vis, &t, image, &ss, has_radii, vp);
            return;
        }
        let Some(at) = self.images.place(&t) else { self.images_full = true; return; };
        let img_id = t.id();
        drop(t);
        let screen_r = clamp_u32_rect(vis, [vp[2] as u32, vp[3] as u32]);
        if screen_r[2] > 0 && screen_r[3] > 0 {
            // Keep every placement of an image in the damage map. A partial
            // encode adds placements without dropping earlier full-frame ones.
            if self.cull_len == 0
                && let Some(pos) = self.image_rects.iter().position(|&(id, _)| id == img_id)
            {
                self.image_rects.remove(pos);
            }
            if !self.image_rects.iter().any(|&(id, r)| id == img_id && r == screen_r) {
                if self.image_rects.len() >= 512 {
                    self.image_rects.retain(|&(id, _)| id == img_id);
                }
                self.image_rects.push((img_id, screen_r));
            }
        }
        let row = if lut { self.bake_stops(image.ramp()) as f32 } else { 0.0 };
        let mut flags = u32::from(ss.filter == ImageFilter::Linear);
        let plain = ss.is_plain_box();
        let tm = lut.then_some(ss.tone_map).flatten();
        let payload = if plain && tm.is_none() {
            0.0
        } else {
            let extra = self.styles.len() as u32;
            if !plain {
                flags |= 2;
                let rads = if has_radii { clamp_radii(ss.radii, sr[2], sr[3], 1.0) } else { [0.0; 4] };
                let (s_src, s_dst, has_slice) = ss.nine_slice.map_or(([0.0; 4], [0.0; 4], 0.0), |ins| {
                    let (a, b) = resolve_nine_slice(ins, [w, h], [img_r[2], img_r[3]], ss.texel_scale);
                    (a, b, 1.0)
                });
                self.styles.push(GpuStyle { fill_linear: img_r, border_linear: sr, specular_linear: rads });
                self.styles.push(GpuStyle { fill_linear: s_src, border_linear: s_dst, specular_linear: [f32::from(u8::from(has_radii)), has_slice, 0.0, 0.0] });
            }
            if let Some(tm) = tm {
                flags |= 4;
                self.styles.push(GpuStyle { fill_linear: [tm.cutoff, tm.base, tm.inv_span, tm.gamma], ..GpuStyle::default() });
            }
            f32::from_bits(extra)
        };
        let sid = self.push_style(GpuStyle { fill_linear: ss.tint, border_linear: [at[0] as f32, at[1] as f32, w as f32, h as f32], specular_linear: [ox as f32, oy as f32, f32::from(u8::from(lut)), row] });
        self.push_prim(GpuPrimitive { rect_px: vis, kind_flags_radius: (PrimitiveKind::Image as u32) | (flags << 8), style_id: sid, clip_id: 0, payload });
    }

    // Tile geometry, destination, viewport and style are all independent inputs.
    #[allow(clippy::too_many_arguments)]
    fn encode_tiled_image(&mut self, sr: [f32; 4], img_r: [f32; 4], vis: [f32; 4], t: &morf::image::Texels, image: &Image, ss: &ImageStyle, has_radii: bool, vp: [f32; 4]) {
        let ([w, h], lut) = (t.size(), t.format() != ImageFormat::Rgba8);
        let side = self.images.side();
        let max_tex = (side / 2).saturating_sub(4).max(1) as f32;
        let (sx, sy) = (w as f32 / img_r[2], h as f32 / img_r[3]);
        if !sx.is_finite() || !sy.is_finite() || sx > (side - 4) as f32 || sy > (side - 4) as f32 {
            (self.images_full, self.images_unfit) = (true, true);
            return;
        }
        let step_x = if w <= side { vis[2] } else { (max_tex / sx).floor().max(1.0) };
        let step_y = if h <= side { vis[3] } else { (max_tex / sy).floor().max(1.0) };
        let pad = i64::from(ss.filter == ImageFilter::Linear);
        let row = if lut { self.bake_stops(image.ramp()) as f32 } else { 0.0 };
        let tm = lut.then_some(ss.tone_map).flatten();
        let flags = u32::from(ss.filter == ImageFilter::Linear) | 2 | if tm.is_some() { 4 } else { 0 };
        let rads = if has_radii { clamp_radii(ss.radii, sr[2], sr[3], 1.0) } else { [0.0; 4] };
        let (clip, vx1, vy1) = (self.clip(vp), vis[0] + vis[2], vis[1] + vis[3]);
        let mut y0 = vis[1];
        while y0 < vy1 - 1e-4 {
            let y1 = if h <= side { vy1 } else { let n = (y0.floor() + step_y).min(vy1); if n <= y0 + 1e-4 { vy1 } else { n } };
            let (ay0, ay1) = if h <= side { (0, h) } else {
                let u0 = ((y0.floor() - img_r[1]) * sy).floor() as i64 - pad;
                let u1 = ((y1.ceil() - img_r[1]) * sy).ceil() as i64 + pad;
                let a0 = u0.clamp(0, (h - 1) as i64) as u32;
                (a0, u1.clamp((a0 + 1) as i64, h as i64) as u32)
            };
            let mut x0 = vis[0];
            while x0 < vx1 - 1e-4 {
                let x1 = if w <= side { vx1 } else { let n = (x0.floor() + step_x).min(vx1); if n <= x0 + 1e-4 { vx1 } else { n } };
                let tv = [x0, y0, x1 - x0, y1 - y0];
                let ck = pad_rect(tv, if has_radii { 1.0 } else { 0.0 });
                if overlaps(ck, clip) && !self.culled(ck) {
                    let (ax0, ax1) = if w <= side { (0, w) } else {
                        let u0 = ((x0.floor() - img_r[0]) * sx).floor() as i64 - pad;
                        let u1 = ((x1.ceil() - img_r[0]) * sx).ceil() as i64 + pad;
                        let a0 = u0.clamp(0, (w - 1) as i64) as u32;
                        (a0, u1.clamp((a0 + 1) as i64, w as i64) as u32)
                    };
                    let (aw, ah) = (ax1 - ax0, ay1 - ay0);
                    if aw > side || ah > side { (self.images_full, self.images_unfit) = (true, true); return; }
                    let Some(at) = self.images.place_subrect(t, [ax0, ay0, aw, ah]) else { self.images_full = true; return; };
                    let ex0 = (f64::from(img_r[0]) + (f64::from(ax0) / f64::from(w)) * f64::from(img_r[2])) as f32;
                    let ey0 = (f64::from(img_r[1]) + (f64::from(ay0) / f64::from(h)) * f64::from(img_r[3])) as f32;
                    let ew = ((f64::from(aw) / f64::from(w)) * f64::from(img_r[2])) as f32;
                    let eh = ((f64::from(ah) / f64::from(h)) * f64::from(img_r[3])) as f32;
                    let tile_img_r = [ex0, ey0, ew, eh];
                    if has_radii { self.push_clip(tv, vp); }
                    let extra = self.styles.len() as u32;
                    self.styles.push(GpuStyle { fill_linear: tile_img_r, border_linear: sr, specular_linear: rads });
                    self.styles.push(GpuStyle { fill_linear: [0.0; 4], border_linear: [0.0; 4], specular_linear: [f32::from(u8::from(has_radii)), 0.0, 0.0, 0.0] });
                    if let Some(tm) = tm {
                        self.styles.push(GpuStyle { fill_linear: [tm.cutoff, tm.base, tm.inv_span, tm.gamma], ..GpuStyle::default() });
                    }
                    let sid = self.push_style(GpuStyle { fill_linear: ss.tint, border_linear: [at[0] as f32, at[1] as f32, aw as f32, ah as f32], specular_linear: [0.0, 0.0, f32::from(u8::from(lut)), row] });
                    self.push_prim(GpuPrimitive { rect_px: tv, kind_flags_radius: (PrimitiveKind::Image as u32) | (flags << 8), style_id: sid, clip_id: 0, payload: f32::from_bits(extra) });
                    if has_radii { self.clip_stack.pop(); }
                }
                x0 = x1;
            }
            y0 = y1;
        }
    }

    /// Returns the slab slot for `draw` encoded at local origin `norm` and scale `s`, encoding and staging into
    /// `record_arena` (when persistent) on a miss. Keyed `PaintCmd::Draws` hit in O(1) via `by_drawing`.
    fn cached_geo(&mut self, draw: &Draw, norm: [f32; 2], keyed: Option<(u64, u32)>, s: f32) -> usize {
        let (sb, frame) = (s.to_bits(), self.frame);
        if let Some((drawing, idx)) = keyed
            && let Some(&slot) = self.by_drawing.get(&(drawing, idx, sb))
            && let Some(entry) = self.cached.get_mut(slot).and_then(Option::as_mut)
        {
            entry.used = frame;
            return slot;
        }
        let hash = hash_geometry(draw, norm, sb);
        if let Some(bucket) = self.by_geom.get(&hash) {
            for &slot in bucket {
                if let Some(entry) = self.cached.get_mut(slot).and_then(Option::as_mut)
                    && entry.scale_bits == sb
                    && same_shifted_geometry(&entry.draw, entry.norm, draw, norm)
                {
                    entry.used = frame;
                    if let Some((drawing, idx)) = keyed { self.by_drawing.insert((drawing, idx, sb), slot); }
                    return slot;
                }
            }
        }
        let mut records = Vec::new();
        let (kind, can_persist) = match draw {
            Draw::Fill { path, rule, .. } => {
                self.tiler.clear();
                let local = path.transform(s, s, -norm[0] * s, -norm[1] * s);
                self.tiler.fill(&local, *rule, [-1e6, -1e6, 2e6, 2e6]);
                let tiles = self.tiler.tiles.clone();
                records.clone_from(&self.tiler.records);
                let ok = tiles.iter().all(|t| t.count < WIDE_COUNT);
                (CachedKind::Fill { tiles, mode: PathTileMode::from(*rule) }, ok)
            }
            Draw::Stroke { .. } | Draw::Polyline { .. } => {
                let mut runs = Vec::new();
                let off = [-norm[0] * s, -norm[1] * s];
                match draw {
                    Draw::Stroke { path, style, .. } => self.strokes.encode_path_local(path, style, s, off, &mut records, &mut runs),
                    Draw::Polyline { points, cap, .. } => self.strokes.encode_polyline_local(points, *cap, s, off, &mut records, &mut runs),
                    _ => unreachable!(),
                }
                let ok = runs.iter().all(|r| r.segs < WIDE_COUNT);
                (CachedKind::Stroke { runs }, ok)
            }
            _ => (CachedKind::Fill { tiles: Vec::new(), mode: PathTileMode::NonZero }, false),
        };
        let arena_range = (self.persistent_records && can_persist && !records.is_empty()).then(|| {
            let range = self.record_arena.alloc_and_stage(&records);
            records = Vec::new();
            range
        });
        let entry = CachedGeo { draw: draw.clone(), norm, scale_bits: sb, hash, kind, records, arena_range, used: frame };
        let slot = match self.free_cached.pop() {
            Some(slot) => { self.cached[slot] = Some(entry); slot }
            None => { self.cached.push(Some(entry)); self.cached.len() - 1 }
        };
        self.by_geom.entry(hash).or_default().push(slot);
        if let Some((drawing, idx)) = keyed { self.by_drawing.insert((drawing, idx, sb), slot); }
        slot
    }

    fn evict_cached(&mut self, frame: u64) {
        let mut evicted = false;
        for (slot, cell) in self.cached.iter_mut().enumerate() {
            if !cell.as_ref().is_some_and(|e| frame - e.used >= SHAPE_KEEP_FRAMES) { continue; }
            let Some(entry) = cell.take() else { continue; };
            if let Some(bucket) = self.by_geom.get_mut(&entry.hash) {
                bucket.retain(|&s| s != slot);
                if bucket.is_empty() { self.by_geom.remove(&entry.hash); }
            }
            if let Some(range) = entry.arena_range { self.record_arena.retire(range, frame); }
            self.free_cached.push(slot);
            evicted = true;
        }
        if evicted { self.by_drawing.retain(|_, &mut slot| self.cached.get(slot).is_some_and(Option::is_some)); }
    }

    /// Paint style of a path primitive: solid colour in `fill`, or gradient geometry (device px) in `border` and
    /// `(type 1 linear / 2 radial / 3 conic, ramp row, shift_x, shift_y)` in `specular`.
    fn path_style(&mut self, paint: &Paint, s: f32) -> u32 { self.path_style_shifted(paint, [0.0, 0.0], [0.0, 0.0], s) }

    fn path_style_shifted(&mut self, paint: &Paint, paint_shift: [f32; 2], dev_shift: [f32; 2], s: f32) -> u32 {
        match paint {
            Paint::Solid(c) => self.push_style(GpuStyle { fill_linear: *c, border_linear: [0.0; 4], specular_linear: [0.0, 0.0, dev_shift[0], dev_shift[1]] }),
            Paint::Gradient(g) => {
                let (code, geo, stops, focal) = gradient_params(g, s, paint_shift);
                let row = self.bake_stops(stops);
                let style = GpuStyle { fill_linear: gradient_peak_rgba(stops), border_linear: geo, specular_linear: [code as f32, row as f32, dev_shift[0], dev_shift[1]] };
                if let Some(f) = focal {
                    // Focal parameters sit in `styles[s3 + 3u]`: pushed as a consecutive pair without dedup.
                    let sid = self.styles.len() as u32;
                    self.styles.push(style);
                    self.styles.push(GpuStyle { fill_linear: f, border_linear: [0.0; 4], specular_linear: [0.0; 4] });
                    sid
                } else {
                    self.push_style(style)
                }
            }
        }
    }

    fn bake_stops(&mut self, stops: &[morf::geometry::vector::ColorStop]) -> u32 {
        self.stop_buf.clear();
        self.stop_buf.extend(stops.iter().map(|st| ColorStop::new(st.offset, LinearRgba::new(st.rgba[0], st.rgba[1], st.rgba[2], st.rgba[3]))));
        self.ramps.bake_ramp(&self.stop_buf)
    }

    #[inline]
    fn clip(&self, vp: [f32; 4]) -> [f32; 4] { self.clip_stack.last().map_or(vp, |c| c.0) }

    fn push_clip_entry(&mut self, bounds: [f32; 4], vp: [f32; 4], kind: f32, border: [f32; 4], extra: f32, is_shape: bool) {
        let (r, parent_shape, id) = (intersect(self.clip(vp), bounds), self.clip_stack.last().map_or(0, |c| c.2), self.styles.len() as u32 + 1);
        self.styles.push(GpuStyle { fill_linear: r, border_linear: border, specular_linear: [kind, parent_shape as f32, extra, 0.0] });
        self.clip_stack.push((r, id, if is_shape { id } else { parent_shape }));
    }

    fn push_clip(&mut self, rect: [f32; 4], vp: [f32; 4]) {
        self.push_clip_entry(rect, vp, 0.0, [0.0; 4], 0.0, false);
    }

    fn push_rounded_clip(&mut self, raw: [f32; 4], radii: [f32; 4], squircle_n: f32, vp: [f32; 4]) {
        let br = morf::gpu::mask_clip_rect(raw);
        let n = if squircle_n.is_finite() { squircle_n.clamp(2.0, 8.0) } else { 2.0 };
        self.push_clip_entry([br.x, br.y, br.w, br.h], vp, 1.0, raw, n, true);
        self.styles.push(GpuStyle { fill_linear: clamp_radii(radii, raw[2].max(0.0), raw[3].max(0.0), 1.0), border_linear: [0.0; 4], specular_linear: [0.0; 4] });
    }

    fn push_path_clip(&mut self, path: &Path, rule: FillRule, vp: [f32; 4]) {
        let edges = morf::gpu::fill::path_edges(path);
        let br = morf::gpu::fill::edges_bounds(&edges).map_or([0.0; 4], |b| { let mr = morf::gpu::mask_clip_rect(b); [mr.x, mr.y, mr.w, mr.h] });
        let edge_base = ((self.styles.len() + 1) * 3) as f32;
        self.push_clip_entry(br, vp, 2.0, [edge_base, edges.len() as f32, f32::from(u8::from(rule == FillRule::EvenOdd)), 0.0], 0.0, true);
        self.push_vec4s(edges);
    }

    #[inline]
    fn current_clip_blend(&self) -> u32 {
        (self.clip_stack.last().map_or(0, |c| c.1) & 0x0fff_ffff) | ((self.blend as u32) << 28)
    }

    #[inline]
    fn push_prim(&mut self, mut p: GpuPrimitive) {
        p.clip_id = self.current_clip_blend();
        self.prims.push(p);
    }

    /// Draws [`Self::plates`] welded by smooth-min `k` (device px), superellipse `n`, as one SDF shape with paint
    /// `fill` and optional `border` (logical units, like `PaintCmd`), cropped to `clip`.
    fn push_shape(&mut self, k: f32, n: f32, fill: &Paint, border: Option<&Border>, s: f32, clip: [f32; 4]) {
        let active = border.filter(|b| b.width.is_finite() && b.width > 0.0);
        let (bw, inset, outset) = active.map_or((0.0, 0.0, 0.0), |b| { let w = b.width * s; let (i, o) = b.align.extents(w); (w, i, o) });
        let pad = k + outset + 2.0;
        let Some(b) = self.plates.iter().map(|(r, _)| pad_rect(*r, pad)).reduce(union) else { return };
        let r = intersect(b, clip);
        if r[2] <= 0.0 || r[3] <= 0.0 || self.culled(r) { return; }
        let sid = self.path_style(fill, s);
        let (bc, bsid_tag) = match active.map(|b| &b.paint) {
            None => ([0.0; 4], 0.0),
            Some(Paint::Solid(c)) => (*c, 0.0),
            Some(paint @ Paint::Gradient(_)) => ([0.0; 4], (self.path_style(paint, s) + 1) as f32),
        };
        // Header and plates are read as one run: no dedup against the previous style.
        let header = self.styles.len() as u32;
        self.styles.push(GpuStyle { fill_linear: [bw, k, self.plates.len() as f32, n], border_linear: bc, specular_linear: [inset, outset, bsid_tag, 0.0] });
        self.styles.extend(self.plates.iter().map(|&([x, y, w, h], radii)| GpuStyle { fill_linear: [x + w * 0.5, y + h * 0.5, w * 0.5, h * 0.5], border_linear: radii, specular_linear: [0.0; 4] }));
        self.push_prim(GpuPrimitive::shape(r, header, sid, 0));
    }

    /// Stores `key`'s outline in the curve texture (the CPU raster's outline: same contours, no implicit closing
    /// edge). `None` when the texture is full: the frame is encoded again into an emptied texture.
    fn add_glyph(&mut self, face: &FontFace, key: GlyphCurveKey, axes: &[(&str, f32)]) -> Option<GlyphSlot> {
        let outline = if key.hint_ppem != 0 {
            face.outline_glyph_hinted(key.glyph_id, f32::from(key.hint_ppem) * 0.5, axes)
                .or_else(|_| face.outline_glyph_with_axes(key.glyph_id, axes))
        } else {
            face.outline_glyph_with_axes(key.glyph_id, axes)
        };
        let Ok(outline) = outline else { self.curves.insert_blank(key); return Some(GlyphSlot::Blank); };
        self.curve_buf.clear();
        for c in &outline.contours {
            let mut cur = [c.start.x, c.start.y];
            for seg in &c.segments {
                let (p1, to, line) = match *seg {
                    Segment::Line { to } => ([(cur[0] + to.x) * 0.5, (cur[1] + to.y) * 0.5], [to.x, to.y], true),
                    Segment::Quad { ctrl, to } => ([ctrl.x, ctrl.y], [to.x, to.y], false),
                };
                self.curve_buf.push(Curve { p0: cur, p1, p2: to, line });
                cur = to;
            }
        }
        match self.curves.insert(key, &self.curve_buf, outline.units_per_em) {
            Ok(slot) => Some(slot),
            Err(CurvesFull) => { self.curves_full = true; None }
        }
    }

    /// One line of the faceless fallback font as whole-pixel quads, laid out as the CPU's `draw_fallback_text`:
    /// each lit 5x7 cell covers the device pixels whose scaled cell index is it, so every pixel is wholly in or out.
    fn push_fallback_line(&mut self, line: &str, x: f32, line_y: f32, size_px: f32, sid: u32, clip: [f32; 4]) {
        let sz = if size_px.is_finite() { size_px.max(6.0) } else { 14.0 };
        let (adv, dst_y) = (sz * 0.56, (line_y + sz * 0.14).round() as i32);
        let (gw, gh) = ((adv * 0.84).round().max(1.0) as u32, (sz * 0.78).round().max(1.0) as u32);
        // Pixels p of a cell c of n over `len` px: (p * n) / len == c, so p runs from ceil(c * len / n).
        let span = |c: u32, n: u32, len: u32| ((c * len).div_ceil(n), ((c + 1) * len).div_ceil(n));
        for (i, ch) in line.chars().enumerate() {
            let x0 = (x + i as f32 * adv).round() as i32;
            let bits = morf::fallback_glyph_bits(ch);
            if bits == 0 { continue; }
            for row in 0..7u32 {
                let (y0, y1) = span(row, 7, gh);
                let mut col = 0u32;
                while col < 5 {
                    let lit = |c: u32| (bits >> ((6 - row) * 5 + (4 - c))) & 1 != 0;
                    if !lit(col) { col += 1; continue; }
                    let first = col;
                    while col < 5 && lit(col) { col += 1; }
                    let ((xa, _), (_, xb)) = (span(first, 5, gw), span(col - 1, 5, gw));
                    let r = [(x0 + xa as i32) as f32, (dst_y + y0 as i32) as f32, (xb - xa) as f32, (y1 - y0) as f32];
                    if r[2] > 0.0 && r[3] > 0.0 && overlaps(r, clip) && !self.culled(r) {
                        self.push_prim(GpuPrimitive { rect_px: r, kind_flags_radius: PrimitiveKind::Quad as u32, style_id: sid, clip_id: 0, payload: 0.0 });
                    }
                }
            }
        }
    }

    #[inline]
    fn push_vec4s(&mut self, vecs: impl IntoIterator<Item = [f32; 4]>) -> u32 {
        let base = (self.styles.len() * 3) as u32;
        let mut it = vecs.into_iter();
        while let Some(fill_linear) = it.next() {
            let (border_linear, specular_linear) = (it.next().unwrap_or([0.0; 4]), it.next().unwrap_or([0.0; 4]));
            self.styles.push(GpuStyle { fill_linear, border_linear, specular_linear });
        }
        base
    }

    fn pack_color_matrix(&mut self, m: ColorMatrix) -> u32 {
        let v = m.0;
        self.push_vec4s([[v[0], v[1], v[2], v[3]], [v[5], v[6], v[7], v[8]], [v[10], v[11], v[12], v[13]], [v[15], v[16], v[17], v[18]], [v[4], v[9], v[14], v[19]]])
    }

    fn pack_alpha_mask(&mut self, mask: &Paint, bounds: [f32; 4], origin: [f32; 2]) -> u32 {
        let bd = [bounds[0] - origin[0], bounds[1] - origin[1], bounds[2], bounds[3]];
        match mask {
            Paint::Solid(c) => self.push_vec4s([bd, *c, [0.0; 4], [0.0; 4]]),
            Paint::Gradient(g) => {
                let (code, mut geom, stops, _) = gradient_params(g, 1.0, [-origin[0], -origin[1]]);
                let base_kind = match code & 7 { 1 => 1.0, 2 | 4 => 2.0, _ => { geom[3] = 0.0; 3.0 } };
                let row = self.bake_stops(stops) as f32;
                self.push_vec4s([bd, [0.0; 4], geom, [base_kind, row, 0.0, 0.0]])
            }
        }
    }

    fn pack_effect_ops(&mut self, ops: &[EffectOp]) -> (u32, u32, Option<u32>) {
        let (steps, tail) = fold_effects(ops);
        let start = self.effect_ops.len() as u32;
        for step in steps {
            let gpu_op = match step {
                EffectOp::Blur { radius } => GpuEffectOp::Blur { sigma: radius },
                EffectOp::Bloom { threshold, radius, intensity } => GpuEffectOp::Bloom { threshold, radius, intensity },
                EffectOp::Glow { color, radius, intensity } => GpuEffectOp::Glow { color_vec4: self.push_vec4s([color]), radius, intensity },
                EffectOp::Shadow { offset, radius, color } => GpuEffectOp::Shadow { offset, radius, color_vec4: self.push_vec4s([color]) },
                EffectOp::ColorMatrix(m) => GpuEffectOp::ColorMatrix { style_vec4: self.pack_color_matrix(m) },
                EffectOp::Custom { desc, params, time, scale } => {
                    let slot = shader_slot(&mut self.effect_shaders, desc.id, desc.spirv, desc.msl, desc.hlsl) as u32;
                    let param_vec4 = if params.is_empty() { 0 } else { self.push_vec4s(pack_f32_vec4s(&params)) };
                    GpuEffectOp::Custom { slot, param_vec4, time, scale }
                }
            };
            self.effect_ops.push(gpu_op);
        }
        let tail_mat = (!tail.is_identity()).then(|| self.pack_color_matrix(tail));
        (start, self.effect_ops.len() as u32 - start, tail_mat)
    }

    // Backdrop rect, radius, tint, scale, viewport, ops and blur region are all distinct inputs.
    #[allow(clippy::too_many_arguments)]
    fn encode_backdrop_cmd(&mut self, rect: Rect, radius: [f32; 4], tint: morf::Color, s: f32, viewport: [u32; 2], ops: &[EffectOp], blur_sigma: Option<f32>, reach_px: f32) {
        let (sr, tint_lin) = (scaled_rect(rect, s), tint.to_linear_rgba().to_array());
        if !tint_lin.iter().all(|v| v.is_finite()) { return; }
        let clip = self.clip_stack.last().map(|&([x, y, w, h], _, _)| morf::geometry::Rect { x, y, w, h });
        let region = match blur_sigma {
            Some(sigma) => backdrop_blur_region(sr, sigma, viewport, clip),
            None => backdrop_effect_region(sr, reach_px, viewport, clip),
        };
        let Some(region) = region else { return };
        let [x0, y0, x1, y1] = region.pixels.map(|v| v as f32);
        if self.culled([x0, y0, x1 - x0, y1 - y0]) { return; }
        let (hx, hy, ta) = (sr[2] * 0.5, sr[3] * 0.5, tint_lin[3].clamp(0.0, 1.0));
        let (effects_start, effects_len, tail_mat) = self.pack_effect_ops(ops);
        let [sx0, sy0, _, _] = region.window;
        let sid = self.styles.len() as u32;
        self.styles.push(GpuStyle { fill_linear: [tint_lin[0] * ta, tint_lin[1] * ta, tint_lin[2] * ta, ta], border_linear: clamp_radii(radius, sr[2], sr[3], s), specular_linear: [sr[0] + hx - sx0 as f32, sr[1] + hy - sy0 as f32, hx, hy] });
        self.styles.push(GpuStyle { fill_linear: [tail_mat.map_or(-1.0, |v| v as f32), 0.0, 0.0, 0.0], border_linear: region.window.map(|v| v as f32), specular_linear: region.pixels.map(|v| v as f32) });
        let prim_idx = self.prims.len() as u32;
        let mut prim = GpuPrimitive::backdrop(&region, sid, 0);
        prim.payload = blur_sigma.unwrap_or(0.0);
        self.push_prim(prim);
        self.backdrops.push(GpuBackdrop { pixels: region.pixels, window: region.window, style_vec4: sid * 3, effects_start, effects_len, prim: prim_idx });
    }

    #[inline]
    fn push_solid(&mut self, fill_linear: [f32; 4]) -> u32 {
        self.push_style(GpuStyle { fill_linear, border_linear: [0.0; 4], specular_linear: [0.0; 4] })
    }

    fn push_style(&mut self, style: GpuStyle) -> u32 {
        if self.styles.last() == Some(&style) { return (self.styles.len() - 1) as u32; }
        let id = self.styles.len() as u32;
        self.styles.push(style);
        id
    }
}

/// Whether the GPU quad primitive paints this quad exactly as the CPU does: one corner radius, a round
/// (not squircle) shape, a Q4.4-representable border, and a solid fill or an edge-to-edge axis-aligned linear ramp.
fn quad_exact(rect: Rect, radius: [f32; 4], squircle_n: f32, fill: Option<&Paint>, stroke: Option<&Border>, s: f32) -> bool {
    let paint_ok = match fill {
        None | Some(Paint::Solid(_)) => true,
        Some(Paint::Gradient(Gradient::Linear { start, end, .. })) =>
            (start.y == end.y && start.x == rect.x && end.x == rect.x + rect.w) || (start.x == end.x && start.y == rect.y && end.y == rect.y + rect.h),
        Some(Paint::Gradient(_)) => false,
    };
    paint_ok && radius.iter().all(|&r| r == radius[0]) && radius[0] * s <= 255.0 && (!squircle_n.is_finite() || squircle_n <= 2.0)
        && stroke.is_none_or(|b| b.align == BorderAlign::Inside && matches!(b.paint, Paint::Solid(_)) && b.width * s <= 15.9375)
}

/// Peak linear RGBA across gradient stops (placed in `styles[s3]` so `hdr_peak` detects emissive gradient stops).
fn gradient_peak_rgba(stops: &[morf::geometry::vector::ColorStop]) -> [f32; 4] {
    stops.iter().fold([0.0; 4], |acc, st| [acc[0].max(st.rgba[0]), acc[1].max(st.rgba[1]), acc[2].max(st.rgba[2]), acc[3].max(st.rgba[3])])
}

#[inline]
fn shift_rect(r: [f32; 4], shift: [f32; 2]) -> [f32; 4] {
    [r[0] + shift[0], r[1] + shift[1], r[2], r[3]]
}

#[inline]
fn fbits(v: f32) -> u32 { if v == 0.0 { 0 } else { v.to_bits() } }

#[inline]
fn norm_pt(p: Point, n: [f32; 2]) -> Point {
    if n == [0.0, 0.0] { p } else { Point::new(p.x - n[0], p.y - n[1]) }
}

fn draw_origin(draw: &Draw) -> [f32; 2] {
    let pt = match draw {
        Draw::Fill { path, .. } | Draw::Stroke { path, .. } => path.cmds.iter().find_map(|c| match *c {
            PathCmd::MoveTo(p) | PathCmd::LineTo(p) | PathCmd::QuadTo(p, _) | PathCmd::CubicTo(p, _, _) => Some(p),
            PathCmd::Close => None,
        }),
        Draw::Polyline { points, .. } => points.first().map(|&(p, _)| p),
        _ => None,
    };
    match pt {
        Some(p) if p.x.is_finite() && p.y.is_finite() => [p.x, p.y],
        _ => [0.0, 0.0],
    }
}

fn gradient_params(g: &Gradient, s: f32, [ox, oy]: [f32; 2]) -> (u32, [f32; 4], &[morf::geometry::vector::ColorStop], Option<[f32; 4]>) {
    match g {
        Gradient::Linear { start, end, stops } => (1, [start.x * s + ox, start.y * s + oy, end.x * s + ox, end.y * s + oy], stops, None),
        Gradient::LinearEx { start, end, spread, stops } => (1 | (spread.code() << 3), [start.x * s + ox, start.y * s + oy, end.x * s + ox, end.y * s + oy], stops, None),
        Gradient::Radial { center, radius, stops } => (2, [center.x * s + ox, center.y * s + oy, radius * s, 0.0], stops, None),
        Gradient::FocalRadial { center, radius, focal, focal_radius, spread, stops } => (4 | (spread.code() << 3), [center.x * s + ox, center.y * s + oy, radius * s, 0.0], stops, Some([focal.x * s + ox, focal.y * s + oy, focal_radius * s, 0.0])),
        Gradient::Conic { center, start_angle, stops } => (3, [center.x * s + ox, center.y * s + oy, *start_angle, TAU], stops, None),
        Gradient::ConicEx { center, start_angle, sweep_angle, spread, stops } => (3 | (spread.code() << 3), [center.x * s + ox, center.y * s + oy, *start_angle, *sweep_angle], stops, None),
        Gradient::BoxLinear { angle_deg, stops } => {
            let a = angle_deg.to_radians();
            let (sn, cs) = (a.sin(), -a.cos());
            let len = sn.abs() + cs.abs();
            let (hx, hy) = (sn * len * 0.5, cs * len * 0.5);
            (1, [(0.5 - hx) * s + ox, (0.5 - hy) * s + oy, (0.5 + hx) * s + ox, (0.5 + hy) * s + oy], stops, None)
        }
        Gradient::BoxRadial { center, radius, stops } => (2, [center.x * s + ox, center.y * s + oy, radius * s, 0.0], stops, None),
    }
}

#[inline]
fn clamp_radii(radii: [f32; 4], w: f32, h: f32, s: f32) -> [f32; 4] {
    let max_r = w.min(h) * 0.5;
    radii.map(|r| if r.is_finite() { (r * s).clamp(0.0, max_r) } else { 0.0 })
}

#[inline]
fn shift_cmd(cmd: PathCmd, n: [f32; 2]) -> PathCmd {
    match cmd {
        PathCmd::MoveTo(p) => PathCmd::MoveTo(norm_pt(p, n)),
        PathCmd::LineTo(p) => PathCmd::LineTo(norm_pt(p, n)),
        PathCmd::QuadTo(c, p) => PathCmd::QuadTo(norm_pt(c, n), norm_pt(p, n)),
        PathCmd::CubicTo(a, b, p) => PathCmd::CubicTo(norm_pt(a, n), norm_pt(b, n), norm_pt(p, n)),
        PathCmd::Close => PathCmd::Close,
    }
}

fn hash_path(h: &mut WordHasher, path: &Path, norm: [f32; 2]) {
    use std::hash::Hasher;
    let hp = |h: &mut WordHasher, p: Point| { h.write_u64(u64::from(fbits(p.x)) | (u64::from(fbits(p.y)) << 32)); };
    h.write_u64(path.cmds.len() as u64);
    for &cmd in &path.cmds {
        match shift_cmd(cmd, norm) {
            PathCmd::MoveTo(p) => { h.write_u64(1); hp(h, p); }
            PathCmd::LineTo(p) => { h.write_u64(2); hp(h, p); }
            PathCmd::QuadTo(c, p) => { h.write_u64(3); hp(h, c); hp(h, p); }
            PathCmd::CubicTo(c1, c2, p) => { h.write_u64(4); hp(h, c1); hp(h, c2); hp(h, p); }
            PathCmd::Close => h.write_u64(5),
        }
    }
}

fn hash_geometry(draw: &Draw, norm: [f32; 2], scale_bits: u32) -> u64 {
    use std::hash::Hasher;
    let mut h = WordHasher::default();
    h.write_u32(scale_bits);
    match draw {
        Draw::Fill { path, rule, .. } => { h.write_u64(10 + *rule as u64); hash_path(&mut h, path, norm); }
        Draw::Stroke { path, style, .. } => {
            h.write_u64(20);
            for v in [style.width, style.miter_limit, style.dash_offset] { h.write_u32(fbits(v)); }
            h.write_u64((style.cap as u64) | ((style.join as u64) << 4) | ((style.dash.len() as u64) << 8));
            for &d in &style.dash { h.write_u32(fbits(d)); }
            hash_path(&mut h, path, norm);
        }
        Draw::Polyline { points, cap, .. } => {
            h.write_u64(30 + *cap as u64);
            h.write_u64(points.len() as u64);
            for &(p, w) in points {
                let q = norm_pt(p, norm);
                h.write_u64(u64::from(fbits(q.x)) | (u64::from(fbits(q.y)) << 32));
                h.write_u32(fbits(w));
            }
        }
        _ => h.write_u64(0),
    }
    h.finish()
}

fn same_shifted_path(p: &Path, na: [f32; 2], q: &Path, nb: [f32; 2]) -> bool {
    if na == [0.0, 0.0] && nb == [0.0, 0.0] { return p == q; }
    p.cmds.len() == q.cmds.len() && p.cmds.iter().zip(&q.cmds).all(|(&a, &b)| shift_cmd(a, na) == shift_cmd(b, nb))
}

/// Whether `a` (at local origin `na`) and `b` (at local origin `nb`) encode alike (same shape; paint may differ).
fn same_shifted_geometry(a: &Draw, na: [f32; 2], b: &Draw, nb: [f32; 2]) -> bool {
    match (a, b) {
        (Draw::Fill { path: p, rule: r1, .. }, Draw::Fill { path: q, rule: r2, .. }) => r1 == r2 && same_shifted_path(p, na, q, nb),
        (Draw::Stroke { path: p, style: x, .. }, Draw::Stroke { path: q, style: y, .. }) => x == y && same_shifted_path(p, na, q, nb),
        (Draw::Polyline { points: p, cap: x, .. }, Draw::Polyline { points: q, cap: y, .. }) => {
            if x != y || p.len() != q.len() { return false; }
            if na == [0.0, 0.0] && nb == [0.0, 0.0] { return p == q; }
            p.iter().zip(q).all(|(&(p0, w0), &(q0, w1))| norm_pt(p0, na) == norm_pt(q0, nb) && w0 == w1)
        }
        _ => false,
    }
}

/// Appends each tile of `tiles` overlapping optional `clip` and `cull`: its records after the styles, then its primitive.
// Styles, primitives, culling, shift, clip and tile records are all separate buffers/inputs.
#[allow(clippy::too_many_arguments)]
fn emit_tiles(styles: &mut Vec<GpuStyle>, prims: &mut Vec<GpuPrimitive>, cull: &[[f32; 4]], shift: [f32; 2], clip: Option<[f32; 4]>, records: &[GpuStyle], tiles: &[PathTile], mode: PathTileMode, sid: u32, clip_id: u32) {
    for t in tiles {
        let r = shift_rect(t.rect, shift);
        if clip.is_some_and(|cl| !overlaps(r, cl)) || (!cull.is_empty() && !cull.iter().any(|&c| overlaps(r, c))) { continue; }
        let first = styles.len() as u32;
        if t.count >= WIDE_COUNT { styles.push(GpuStyle { fill_linear: wide_header(t.count), border_linear: [0.0; 4], specular_linear: [0.0; 4] }); }
        styles.extend_from_slice(&records[t.first as usize..][..t.count as usize]);
        prims.push(GpuPrimitive::path(r, first, t.count, mode, sid, clip_id));
    }
}

#[inline] fn scaled_rect(r: Rect, s: f32) -> [f32; 4] { [r.x * s, r.y * s, r.w * s, r.h * s] }
#[inline] fn geo_rect(r: morf::geometry::Rect, s: f32, o: [f32; 2]) -> [f32; 4] { [r.x * s + o[0], r.y * s + o[1], r.w * s, r.h * s] }
#[inline] fn pad_rect(r: [f32; 4], p: f32) -> [f32; 4] { [r[0] - p, r[1] - p, r[2] + 2.0 * p, r[3] + 2.0 * p] }
// Text, rect, wrapping, scale, line metrics, clip and callback are all independent inputs.
#[allow(clippy::too_many_arguments)]
fn for_each_text_line(text: &str, srect: [f32; 4], wrap: bool, max_lines: Option<usize>, ssz: f32, line_h: f32, single_h: Option<f32>, clip: [f32; 4], measure: impl Fn(&str) -> f32, mut f: impl FnMut(&str, f32)) {
    let wrapped = (wrap || max_lines.is_some()).then(|| wrap_lines(text, srect[2], max_lines, measure));
    let n_lines = wrapped.as_ref().map_or(1, Vec::len);
    let block_h = if n_lines == 1 { single_h.unwrap_or(line_h) } else { n_lines as f32 * line_h };
    let top_y = if srect[3] > 0.0 { srect[1] + (srect[3] - block_h) * 0.5 } else { srect[1] };
    for li in 0..n_lines {
        let (line, line_y) = (wrapped.as_ref().map_or(text, |v| v[li].as_str()), top_y + li as f32 * line_h);
        if line_y + line_h + ssz * 0.5 >= clip[1] && line_y - ssz * 0.5 <= clip[1] + clip[3] { f(line, line_y); }
    }
}

#[inline] fn align_x(r: [f32; 4], align: TextAlign, w: f32) -> f32 {
    r[0] + match align { TextAlign::Start => 0.0, TextAlign::Center => ((r[2] - w) * 0.5).max(0.0), TextAlign::End => (r[2] - w).max(0.0) }
}
fn pack_f32_vec4s(vals: &[f32]) -> impl Iterator<Item = [f32; 4]> + '_ {
    vals.chunks(4).map(|c| core::array::from_fn(|i| c.get(i).copied().unwrap_or(0.0)))
}
fn shader_slot(list: &mut Vec<morf_hal_native::GpuShader<'static>>, id: u64, spirv: &'static [u32], msl: &'static str, hlsl: &'static str) -> usize {
    list.iter().position(|s| s.id == id).unwrap_or_else(|| { list.push(morf_hal_native::GpuShader { id, spirv, msl, hlsl }); list.len() - 1 })
}
fn clamp_u32_rect(r: [f32; 4], vp: [u32; 2]) -> [u32; 4] {
    let (vw, vh) = (vp[0] as f32, vp[1] as f32);
    let (x0, y0) = (r[0].floor().clamp(0.0, vw) as u32, r[1].floor().clamp(0.0, vh) as u32);
    let (x1, y1) = ((r[0] + r[2]).ceil().clamp(0.0, vw) as u32, (r[1] + r[3]).ceil().clamp(0.0, vh) as u32);
    [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
}

#[inline]
fn normalize_start_rad(rad: f32) -> f32 {
    if !rad.is_finite() { return 0.0; }
    if (-PI..=PI).contains(&rad) { rad } else { (rad + PI).rem_euclid(TAU) - PI }
}

/// Paint of a quad with no fill (only its border shows).
const CLEAR: Paint = Paint::Solid([0.0; 4]);

#[inline]
fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
    [x0, y0, (a[0] + a[2]).max(b[0] + b[2]) - x0, (a[1] + a[3]).max(b[1] + b[3]) - y0]
}
#[inline]
fn union_opt(a: Option<[f32; 4]>, b: Option<[f32; 4]>) -> Option<[f32; 4]> {
    match (a, b) { (Some(a), Some(b)) => Some(union(a, b)), (a, b) => a.or(b) }
}

#[inline]
fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (x0, y0) = (a[0].max(b[0]), a[1].max(b[1]));
    [x0, y0, ((a[0] + a[2]).min(b[0] + b[2]) - x0).max(0.0), ((a[1] + a[3]).min(b[1] + b[3]) - y0).max(0.0)]
}

/// The union of the device-px rects `cmds`' draws/quads are culled by in [`GpuSceneEncoder`] (`Some(None)`:
/// they draw nothing); `None` when a command is outside that set. A single `PaintCmd::Draws` span returns its
/// local extent (offset is applied in `plan_skips`); multi-command spans (e.g. `Ui::memo`) bake each `offset` in.
fn span_extent(cmds: &[PaintCmd], s: f32) -> Option<Option<[f32; 4]>> {
    let local_only = matches!(cmds, [PaintCmd::Draws { .. }]);
    cmds.iter().try_fold(None, |acc, c| match c {
        PaintCmd::Draw(d) => Some(union_opt(acc, draw_extent(d, s))),
        PaintCmd::Draws { draws, offset } => {
            let ext = draws.iter().filter_map(|d| draw_extent(d, s)).reduce(union)
                .map(|r| if local_only { r } else { shift_rect(r, [offset[0] * s, offset[1] * s]) });
            Some(union_opt(acc, ext))
        }
        PaintCmd::Quad { rect, stroke, .. } if rect.x.is_finite() && rect.y.is_finite() && rect.w.is_finite() && rect.h.is_finite() => {
            let sr = scaled_rect(*rect, s);
            let b = (sr[2] > 0.0 && sr[3] > 0.0).then(|| pad_rect(sr, 1.0 + stroke.as_ref().map_or(0.0, |b| (b.width * s).max(0.0))));
            Some(union_opt(acc, b))
        }
        _ => None,
    })
}

/// Conservative device-px rect [`GpuSceneEncoder::encode_draw`] culls `draw` by (via `Draw::fast_bounds` so
/// culled paths avoid `detect_circular_arc` and cubic-root `Path::bounds`); `None` when it draws nothing.
fn draw_extent(draw: &Draw, s: f32) -> Option<[f32; 4]> {
    let b = draw.fast_bounds()?;
    if matches!(draw, Draw::Clip { .. } | Draw::ClipRounded { .. } | Draw::ClipPath { .. }) && (b.w <= 0.0 || b.h <= 0.0) { return None; }
    let sr = geo_rect(b, s, [0.0, 0.0]);
    let pad = if matches!(draw, Draw::Columns { .. } | Draw::Image { .. } | Draw::GraphFill { .. }) { 0.0 } else { 1.0 };
    Some(pad_rect(sr, pad))
}

#[inline]
fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[0] + b[2] && a[0] + a[2] > b[0] && a[1] < b[1] + b[3] && a[1] + a[3] > b[1]
}

impl GpuSceneEncoder {
    /// `line` shaped by `face` at `size` px with `axes`, from the cache when this exact line was shaped before.
    fn shaped(&mut self, face: &FontFace, face_hash: u64, axes_hash: u64, line: &str, size: f32, axes: &[(&str, f32)]) -> std::sync::Arc<[(usize, morf::font::ShapedGlyph)]> {
        let mut key = face_hash ^ axes_hash.rotate_left(17) ^ u64::from(size.to_bits()).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        for &b in line.as_bytes() { key = (key ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3); }
        let (frame, sb) = (self.frame, size.to_bits());
        let bucket = self.shapes.entry(key).or_default();
        if let Some(e) = bucket.iter_mut().find(|e| e.face == face_hash && e.size == sb && e.axes == axes_hash && *e.text == *line) {
            e.used = frame;
            return std::sync::Arc::clone(&e.glyphs);
        }
        let glyphs: std::sync::Arc<[(usize, morf::font::ShapedGlyph)]> = face.shape_text_with_fallbacks(line, size, axes).into();
        bucket.push(ShapeEntry { face: face_hash, size: sb, axes: axes_hash, text: line.into(), used: frame, glyphs: std::sync::Arc::clone(&glyphs) });
        glyphs
    }
}

fn hash_axes(axes: &[(&str, f32)]) -> u64 {
    use std::hash::Hasher;
    let mut h = WordHasher(0xcbf2_9ce4_8422_2325);
    for &(tag, val) in axes { h.write(tag.as_bytes()); h.write_u32(val.to_bits()); }
    h.finish()
}