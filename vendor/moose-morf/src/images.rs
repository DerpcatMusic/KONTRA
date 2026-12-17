#![forbid(unsafe_code)]
//! Places `morf::Image`s in the RGBA8 image texture (shelf packing with epoch-guarded LRU eviction) and stages only
//! the texels written since the texture last held them. RGBA8 texels are copied row-wise; R8/R16 values are packed as
//! `(hi, lo, 0, 255)` so the shader rebuilds the exact 16-bit value (`R8` v as `(v, v)` = v·257).

use std::collections::{HashMap, VecDeque};
use morf::image::{ImageFormat, Texels};
use morf_hal_native::{AtlasFormat, AtlasTextureId, AtlasUploadDesc, AtlasUploadRect};

/// Side of the image texture in texels (`8192×8192` = 67.1M texels / 256 MiB).
/// KONTRA patch: GGD Modern & Massive's drum graphics at large plugin sizes
/// overflow a 4096 atlas, which drops the GPU renderer to the much slower CPU
/// path and makes the editor appear frozen after drum/snapshot changes.
pub const IMAGE_TEXTURE_SIDE: u32 = 8192;
/// Side of the R32F custom shader data texture in texels.
pub const DATA_TEXTURE_SIDE: u32 = 1024;

type SlotKey = (u64, [u32; 4]);

#[derive(Debug)]
struct Slot { key: SlotKey, shelf: usize, at: [u32; 2], size: [u32; 2], stamp: Option<u64>, last_used: u64, pinned: bool }

#[derive(Debug)]
struct Shelf { y: u32, h: u32, cursor_x: u32, free: Vec<(u32, u32)>, live: usize }

impl Shelf {
    fn alloc(&mut self, w: u32, side: u32) -> Option<[u32; 2]> {
        if let Some((fi, &(fx, fw))) = self.free.iter().enumerate().filter(|&(_, &(_, fw))| fw >= w).min_by_key(|&(_, &(_, fw))| fw) {
            if fw == w { self.free.remove(fi); } else { self.free[fi] = (fx + w, fw - w); }
            self.live += 1;
            return Some([fx, self.y]);
        }
        if self.cursor_x + w <= side {
            let x = self.cursor_x;
            self.cursor_x += w;
            self.live += 1;
            return Some([x, self.y]);
        }
        None
    }

    fn free_span(&mut self, x: u32, w: u32) {
        self.live -= 1;
        if self.live == 0 { self.cursor_x = 0; self.free.clear(); return; }
        let idx = self.free.partition_point(|&(fx, _)| fx < x);
        self.free.insert(idx, (x, w));
        if idx + 1 < self.free.len() && self.free[idx].0 + self.free[idx].1 == self.free[idx + 1].0 {
            let nw = self.free.remove(idx + 1).1;
            self.free[idx].1 += nw;
        }
        if idx > 0 && self.free[idx - 1].0 + self.free[idx - 1].1 == self.free[idx].0 {
            let nw = self.free.remove(idx).1;
            self.free[idx - 1].1 += nw;
        }
        if let Some(&(fx, fw)) = self.free.last() && fx + fw == self.cursor_x {
            self.free.pop();
            self.cursor_x = fx;
        }
    }
}

#[derive(Debug)]
struct ShelfAtlas {
    side: u32,
    slots: Vec<Option<Slot>>, free_slots: Vec<usize>, by_key: HashMap<SlotKey, usize>,
    shelves: Vec<Shelf>, epoch: u64, evictions: u64, resets: u64,
    staging: Vec<u8>, uploads: Vec<(AtlasUploadRect, usize)>,
}

impl ShelfAtlas {
    fn new(side: u32) -> Self {
        Self {
            side: side.max(1),
            slots: Vec::new(), free_slots: Vec::new(), by_key: HashMap::new(),
            shelves: Vec::new(), epoch: 0, evictions: 0, resets: 0,
            staging: Vec::new(), uploads: Vec::new(),
        }
    }
    fn reset(&mut self) {
        self.slots.clear(); self.free_slots.clear(); self.by_key.clear(); self.shelves.clear();
        self.resets += 1; self.sent();
    }
    fn sent(&mut self) { self.staging.clear(); self.uploads.clear(); }
    fn begin_encode(&mut self) { self.epoch = self.epoch.wrapping_add(1).max(1); }
    fn is_empty(&self) -> bool { self.by_key.is_empty() }
    fn slot_origin(&self, id: u64, size: [u32; 2]) -> Option<[u32; 2]> {
        self.by_key.get(&(id, [0, 0, size[0], size[1]])).and_then(|&i| self.slots[i].as_ref()).map(|s| s.at)
    }

    /// Removes every slot matching `evict(id)`, rewinds affected shelves, and pops empty trailing shelves
    /// so resized GPU-managed images recycle VRAM shelves without triggering a full UI atlas reset.
    fn reclaim_where(&mut self, mut evict: impl FnMut(u64) -> bool) -> bool {
        let victims: Vec<usize> = self.slots.iter().enumerate()
            .filter_map(|(i, s)| s.as_ref().filter(|s| evict(s.key.0)).map(|_| i))
            .collect();
        if victims.is_empty() { return false; }
        for idx in victims { self.evict_slot(idx); }
        self.trim_empty_tail_shelves();
        true
    }

    fn evict_slot(&mut self, idx: usize) {
        let Some(slot) = self.slots[idx].take() else { return };
        self.by_key.remove(&slot.key);
        self.shelves[slot.shelf].free_span(slot.at[0], slot.size[0]);
        self.free_slots.push(idx);
        self.evictions += 1;
    }

    fn trim_empty_tail_shelves(&mut self) {
        while self.shelves.last().is_some_and(|sh| sh.live == 0) { self.shelves.pop(); }
    }

    /// Finds an existing shelf `sh.h >= h` where evicting `last_used < epoch` slots opens a contiguous span `>= w`,
    /// preferring tightest shelf height and oldest maximum `last_used` among the evicted slots.
    fn evict_for_shelf(&mut self, w: u32, h: u32) -> Option<(usize, [u32; 2])> {
        let epoch = self.epoch;
        let mut best: Option<(u32, u64, usize, Vec<usize>)> = None;
        for si in 0..self.shelves.len() {
            let sh_h = self.shelves[si].h;
            if sh_h < h { continue; }
            // Collect pinned (`last_used == epoch`) and evictable (`last_used < epoch`) intervals on this shelf.
            struct ShelfItem { x0: u32, x1: u32, ev: Option<(usize, u64)> }
            let mut items: Vec<ShelfItem> = self.slots.iter().enumerate()
                .filter_map(|(idx, s)| s.as_ref().filter(|s| s.shelf == si).map(|s| ShelfItem {
                    x0: s.at[0], x1: s.at[0] + s.size[0],
                    ev: (!s.pinned && s.last_used < epoch).then_some((idx, s.last_used)),
                }))
                .collect();
            items.sort_unstable_by_key(|it| it.x0);
            // Scan maximal segments between pinned slots; within each segment find minimal-age window covering `>= w`.
            let mut seg_start = 0u32;
            let mut seg_ev: Vec<(u32, u32, usize, u64)> = Vec::new();
            let mut eval_seg = |s0: u32, s1: u32, evs: &[(u32, u32, usize, u64)]| {
                if s1.saturating_sub(s0) < w { return; }
                let (mut l, mut chosen) = (0usize, None::<(u64, usize, usize)>);
                let mut maxq: VecDeque<(usize, u64)> = VecDeque::new();
                for r in 0..=evs.len() {
                    if r > 0 {
                        let age = evs[r - 1].3;
                        while maxq.back().is_some_and(|&(_, a)| a <= age) { maxq.pop_back(); }
                        maxq.push_back((r - 1, age));
                    }
                    let span_end = if r < evs.len() { evs[r].0 } else { s1 };
                    while l <= r {
                        let span_start = if l > 0 { evs[l - 1].1 } else { s0 };
                        if span_end.saturating_sub(span_start) < w { break; }
                        while maxq.front().is_some_and(|&(i, _)| i < l) { maxq.pop_front(); }
                        let max_age = maxq.front().map_or(0, |&(_, a)| a);
                        if chosen.is_none_or(|(ba, bl, br)| (max_age, r - l) < (ba, br - bl)) { chosen = Some((max_age, l, r)); }
                        l += 1;
                    }
                }
                if let Some((age, cl, cr)) = chosen {
                    let waste = sh_h - h;
                    if best.as_ref().is_none_or(|(bw, ba, _, _)| (waste, age) < (*bw, *ba)) {
                        best = Some((waste, age, si, evs[cl..cr].iter().map(|e| e.2).collect()));
                    }
                }
            };
            for ShelfItem { x0, x1, ev } in items {
                match ev {
                    Some((idx, age)) => seg_ev.push((x0, x1, idx, age)),
                    None => { eval_seg(seg_start, x0, &seg_ev); seg_ev.clear(); seg_start = x1; }
                }
            }
            eval_seg(seg_start, self.side, &seg_ev);
        }
        let (_, _, si, victims) = best?;
        for idx in victims { self.evict_slot(idx); }
        let at = self.shelves[si].alloc(w, self.side)?;
        Some((si, at))
    }

    /// Reclaims trailing shelves that hold no current-epoch slots to open a fresh shelf of height `h`.
    fn reclaim_tail_for_new_shelf(&mut self, w: u32, h: u32) -> Option<(usize, [u32; 2])> {
        let epoch = self.epoch;
        let mut cut = self.shelves.len();
        let mut top_y = self.shelves.last().map_or(0, |s| s.y + s.h);
        let side = self.side;
        while cut > 0 && top_y + h > side {
            let si = cut - 1;
            if self.slots.iter().flatten().any(|s| s.shelf == si && (s.pinned || s.last_used == epoch)) { return None; }
            top_y = self.shelves[si].y;
            cut = si;
        }
        if top_y + h > side || cut == self.shelves.len() { return None; }
        let victims: Vec<usize> = self.slots.iter().enumerate()
            .filter_map(|(i, s)| s.as_ref().filter(|s| s.shelf >= cut).map(|_| i)).collect();
        for idx in victims { self.evict_slot(idx); }
        self.trim_empty_tail_shelves();
        let y = self.shelves.last().map_or(0, |s| s.y + s.h);
        if y + h > side { return None; }
        let si = self.shelves.len();
        self.shelves.push(Shelf { y, h, cursor_x: w, free: Vec::new(), live: 1 });
        Some((si, [0, y]))
    }

    fn alloc_slot(&mut self, w: u32, h: u32) -> Option<(usize, [u32; 2])> {
        // 1. Tight-height existing shelf (`h <= sh.h <= 2*h`).
        if let Some(si) = self.shelves.iter().enumerate()
            .filter(|(_, sh)| sh.h >= h && sh.h <= h.saturating_mul(2) && (sh.cursor_x + w <= self.side || sh.free.iter().any(|&(_, fw)| fw >= w)))
            .min_by_key(|(_, sh)| sh.h).map(|(i, _)| i)
            && let Some(at) = self.shelves[si].alloc(w, self.side) { return Some((si, at)); }
        // 2. Open a fresh shelf at the bottom.
        let y = self.shelves.last().map_or(0, |sh| sh.y + sh.h);
        if y + h <= self.side {
            let si = self.shelves.len();
            self.shelves.push(Shelf { y, h, cursor_x: w, free: Vec::new(), live: 1 });
            return Some((si, [0, y]));
        }
        // 3. Any existing taller shelf with free space.
        if let Some(si) = self.shelves.iter().enumerate()
            .filter(|(_, sh)| sh.h >= h && (sh.cursor_x + w <= self.side || sh.free.iter().any(|&(_, fw)| fw >= w)))
            .min_by_key(|(_, sh)| sh.h).map(|(i, _)| i)
            && let Some(at) = self.shelves[si].alloc(w, self.side) { return Some((si, at)); }
        // 4. LRU eviction on an existing shelf, else reclaim unpinned trailing shelves.
        self.evict_for_shelf(w, h).or_else(|| self.reclaim_tail_for_new_shelf(w, h))
    }

    fn place_with(&mut self, key: SlotKey, stamp: u64, stage: impl FnOnce(Option<u64>, [u32; 2], &mut Vec<u8>, &mut Vec<(AtlasUploadRect, usize)>)) -> Option<[u32; 2]> {
        let [_, _, w, h] = key.1;
        if w == 0 || h == 0 || w > self.side || h > self.side { return None; }
        let epoch = self.epoch;
        let idx = if let Some(&i) = self.by_key.get(&key) { i } else {
            let (shelf, at) = self.alloc_slot(w, h)?;
            let slot = Slot { key, shelf, at, size: [w, h], stamp: None, last_used: epoch, pinned: false };
            let i = match self.free_slots.pop() {
                Some(i) => { self.slots[i] = Some(slot); i }
                None => { self.slots.push(Some(slot)); self.slots.len() - 1 }
            };
            self.by_key.insert(key, i);
            i
        };
        let s = self.slots[idx].as_mut().expect("live slot");
        s.last_used = epoch;
        if s.stamp != Some(stamp) {
            stage(s.stamp, s.at, &mut self.staging, &mut self.uploads);
            s.stamp = Some(stamp);
        }
        Some(s.at)
    }

    fn protect_id(&mut self, id: u64, pinned: bool) {
        for slot in self.slots.iter_mut().flatten() {
            if slot.key.0 == id { slot.pinned = pinned; }
        }
    }

    fn uploads(&self, texture: AtlasTextureId, format: AtlasFormat) -> impl Iterator<Item = AtlasUploadDesc<'_>> {
        self.uploads.iter().map(move |&(rect, off)| AtlasUploadDesc {
            texture, format, rect, bytes_per_row: rect.width * 4, bytes: &self.staging[off..off + (rect.width * rect.height * 4) as usize],
        })
    }
}

macro_rules! shelf_slots {
    ($(#[$meta:meta])* $name:ident, $side:expr, $fmt:expr) => {
        $(#[$meta])*
        #[derive(Debug)]
        pub struct $name(Box<ShelfAtlas>, u32);
        impl Default for $name {
            fn default() -> Self { Self(Box::new(ShelfAtlas::new($side)), $side) }
        }
        impl $name {
            pub fn new_side(side: u32) -> Self { Self(Box::new(ShelfAtlas::new(side)), side) }
            #[must_use] pub fn side(&self) -> u32 { self.1 }
            pub fn reset(&mut self) { self.0.reset(); }
            pub fn begin_encode(&mut self) { self.0.begin_encode(); }
            #[must_use] pub fn is_empty(&self) -> bool { self.0.is_empty() }
            #[must_use] pub fn evictions(&self) -> u64 { self.0.evictions }
            #[must_use] pub fn reset_count(&self) -> u64 { self.0.resets }
            #[must_use] pub fn pending_bytes(&self) -> usize { self.0.staging.len() }
            pub fn uploads(&self, texture: AtlasTextureId) -> impl Iterator<Item = AtlasUploadDesc<'_>> { self.0.uploads(texture, $fmt) }
            pub fn sent(&mut self) { self.0.sent(); }
            /// Marks resident slots of `id` as protected from ordinary LRU eviction.
            pub fn protect_id(&mut self, id: u64, pinned: bool) { self.0.protect_id(id, pinned); }
        }
    };
}

/// The image texture's slots and the uploads not yet sent.
#[derive(Debug)]
pub struct ImageSlots {
    atlas: Box<ShelfAtlas>,
    /// Image IDs whose texels are written directly into VRAM by GPU compute (never overwritten by CPU uploads).
    gpu_managed: Vec<u64>,
    /// GPU-managed IDs touched during the current encode pass (kept alive during stale-slot reclamation).
    touched_gpu: Vec<u64>,
    /// GPU-managed IDs with pending compute jobs for the current frame (survive mid-encode atlas resets).
    pinned_gpu: Vec<u64>,
}

fn stage_texel_rect(t: &Texels, [x, y, rw, rh]: [u32; 4], at: [u32; 2], staging: &mut Vec<u8>, uploads: &mut Vec<(AtlasUploadRect, usize)>) {
    let (off, d, fmt, stride) = (staging.len(), t.data(), t.format(), t.size()[0] as usize);
    let (ux, uy, urw, urh) = (x as usize, y as usize, rw as usize, rh as usize);
    let byte_len = urw * urh * 4;
    match fmt {
        ImageFormat::Rgba8 => {
            staging.reserve(byte_len);
            if ux == 0 && urw == stride {
                let start = uy * stride * 4;
                staging.extend_from_slice(&d[start..start + byte_len]);
            } else {
                let row_bytes = urw * 4;
                for r in uy..uy + urh { let s = (r * stride + ux) * 4; staging.extend_from_slice(&d[s..s + row_bytes]); }
            }
        }
        ImageFormat::R8 => {
            staging.resize(off + byte_len, 0);
            let dst = &mut staging[off..off + byte_len];
            for (ri, r) in (uy..uy + urh).enumerate() {
                let src = &d[r * stride + ux..r * stride + ux + urw];
                let dst_row = &mut dst[ri * urw * 4..(ri + 1) * urw * 4];
                for (&v, out) in src.iter().zip(dst_row.as_chunks_mut::<4>().0.iter_mut()) { *out = [v, v, 0, 255]; }
            }
        }
        ImageFormat::R16 => {
            staging.resize(off + byte_len, 0);
            let dst = &mut staging[off..off + byte_len];
            for (ri, r) in (uy..uy + urh).enumerate() {
                let src = &d[(r * stride + ux) * 2..(r * stride + ux + urw) * 2];
                let dst_row = &mut dst[ri * urw * 4..(ri + 1) * urw * 4];
                for (&px, out) in src.as_chunks::<2>().0.iter().zip(dst_row.as_chunks_mut::<4>().0.iter_mut()) { *out = [px[1], px[0], 0, 255]; }
            }
        }
    }
    uploads.push((AtlasUploadRect { x: at[0], y: at[1], width: rw, height: rh }, off));
}

impl Default for ImageSlots {
    fn default() -> Self { Self::new_side(IMAGE_TEXTURE_SIDE) }
}

impl ImageSlots {
    /// Creates image slots for an atlas of `side` texels (8192 normally, or
    /// the hardware's smaller limit when the full atlas cannot be registered).
    #[must_use]
    pub fn new_side(side: u32) -> Self {
        let side = side.max(1);
        Self {
            atlas: Box::new(ShelfAtlas::new(side)),
            gpu_managed: Vec::new(),
            touched_gpu: Vec::new(),
            pinned_gpu: Vec::new(),
        }
    }
    /// Side of the image atlas in texels.
    #[must_use] pub fn side(&self) -> u32 { self.atlas.side }
    /// Clears all resident slots and staged uploads; pending compute pins stay
    /// so a mid-frame fallback retry can still write its GPU targets.
    pub fn reset(&mut self) {
        self.atlas.reset();
        self.gpu_managed.clear();
        self.touched_gpu.clear();
    }
    /// Starts a new encode epoch: slots last used before this epoch become
    /// eligible for LRU eviction, while protected GPU-managed slots stay.
    pub fn begin_encode(&mut self) { self.atlas.begin_encode(); }
    /// Whether no image slot is resident in the atlas.
    #[must_use] pub fn is_empty(&self) -> bool { self.atlas.is_empty() }
    /// Total slots evicted from the image atlas since construction.
    #[must_use] pub fn evictions(&self) -> u64 { self.atlas.evictions }
    /// Number of times the image atlas was fully reset.
    #[must_use] pub const fn reset_count(&self) -> u64 { self.atlas.resets }
    /// Bytes of texel data staged for the next upload.
    #[must_use] pub fn pending_bytes(&self) -> usize { self.atlas.staging.len() }
    /// Uploads staged for the image atlas since the last [`Self::sent`].
    pub fn uploads(&self, texture: AtlasTextureId) -> impl Iterator<Item = AtlasUploadDesc<'_>> { self.atlas.uploads(texture, AtlasFormat::Rgba8Unorm) }
    /// Acknowledges that the staged uploads were submitted to the GPU.
    pub fn sent(&mut self) { self.atlas.sent(); }

    /// Marks the start of a new encode pass so stale resized GPU-managed slots can be reclaimed on pressure.
    pub fn begin_pass(&mut self) { self.touched_gpu.clear(); }

    /// Sets the IDs with pending GPU compute jobs for this frame (marks them GPU-managed and pins them).
    pub fn set_pending_gpu_managed(&mut self, ids: impl IntoIterator<Item = u64>) {
        self.pinned_gpu.clear();
        for id in ids {
            if !self.pinned_gpu.contains(&id) { self.pinned_gpu.push(id); }
            self.mark_gpu_managed(id);
        }
    }

    /// Clears per-frame pending GPU compute pins once compute dispatch has completed or fallen back.
    pub fn clear_pending_gpu_pins(&mut self) { self.pinned_gpu.clear(); }

    /// Marks `id` as GPU-compute managed so [`Self::place`] reserves its shelf slot in `AtlasTextureId::IMAGES`
    /// without staging blank CPU bytes that would clobber VRAM compute output.
    pub fn mark_gpu_managed(&mut self, id: u64) {
        if !self.gpu_managed.contains(&id) { self.gpu_managed.push(id); }
    }

    /// Explicitly frees a resized or retired GPU-managed image slot and recycles its shelf space.
    pub fn release_gpu_managed(&mut self, id: u64) {
        self.gpu_managed.retain(|&g| g != id);
        self.touched_gpu.retain(|&g| g != id);
        self.pinned_gpu.retain(|&g| g != id);
        self.atlas.protect_id(id, false);
        let _ = self.atlas.reclaim_where(|s| s == id);
    }

    #[must_use] pub fn gpu_managed_count(&self) -> usize { self.gpu_managed.len() }

    /// Current `[x, y]` texel origin of a placed image slot inside `AtlasTextureId::IMAGES`, if resident.
    #[must_use] pub fn slot_origin(&self, id: u64, size: [u32; 2]) -> Option<[u32; 2]> {
        self.atlas.slot_origin(id, size)
    }

    fn reclaim_stale_gpu_slots(&mut self, keep_id: u64) -> bool {
        let mut evicted = Vec::new();
        for &gid in &self.gpu_managed {
            if gid != keep_id && !self.touched_gpu.contains(&gid) && !self.pinned_gpu.contains(&gid) {
                evicted.push(gid);
            }
        }
        if evicted.is_empty() { return false; }
        self.gpu_managed.retain(|gid| !evicted.contains(gid));
        self.atlas.reclaim_where(|s| evicted.contains(&s))
    }

    /// Texel origin of `t` in the texture, staging what changed since it was last sent. `None` when it does not fit.
    pub fn place(&mut self, t: &Texels) -> Option<[u32; 2]> {
        let [w, h] = t.size();
        let id = t.id();
        let key = (id, [0, 0, w, h]);
        let is_gpu = t.is_gpu_only() || self.gpu_managed.contains(&id) || self.pinned_gpu.contains(&id);
        if is_gpu {
            self.mark_gpu_managed(id);
            if !self.touched_gpu.contains(&id) { self.touched_gpu.push(id); }
            self.atlas.protect_id(id, true);
            if let Some(at) = self.atlas.place_with(key, t.version(), |_, _, _, _| {}) {
                self.atlas.protect_id(id, true);
                return Some(at);
            }
            if self.reclaim_stale_gpu_slots(id)
                && let Some(at) = self.atlas.place_with(key, t.version(), |_, _, _, _| {})
            {
                self.atlas.protect_id(id, true);
                return Some(at);
            }
            return None;
        }
        let stage_cpu = |prev: Option<u64>, at: [u32; 2], staging: &mut Vec<u8>, uploads: &mut Vec<(AtlasUploadRect, usize)>| {
            match prev.and_then(|v| t.changes_since(v)) {
                Some(rects) => for r in rects { stage_texel_rect(t, r, [at[0] + r[0], at[1] + r[1]], staging, uploads); },
                None => stage_texel_rect(t, [0, 0, w, h], at, staging, uploads),
            }
        };
        if let Some(at) = self.atlas.place_with(key, t.version(), stage_cpu) {
            return Some(at);
        }
        if self.reclaim_stale_gpu_slots(id) {
            return self.atlas.place_with(key, t.version(), stage_cpu);
        }
        None
    }

    /// Texel origin of sub-rectangle `sub = [sx, sy, sw, sh]` of `t` (for tiling images larger than [`IMAGE_TEXTURE_SIDE`]).
    pub fn place_subrect(&mut self, t: &Texels, sub: [u32; 4]) -> Option<[u32; 2]> {
        let [w, h] = t.size();
        if sub[0].saturating_add(sub[2]) > w || sub[1].saturating_add(sub[3]) > h { return None; }
        self.atlas.place_with((t.id(), sub), t.version(), |_, at, staging, uploads| stage_texel_rect(t, sub, at, staging, uploads))
    }
}

shelf_slots!(
    /// The R32F shader data texture's slots and staged dirty-rect uploads (`sample_data(uv)`).
    DataSlots, DATA_TEXTURE_SIDE, AtlasFormat::R32Float
);

impl DataSlots {
    /// Texel origin of `d` in the data texture, staging its `f32` rows if its content hash changed. `None` when full.
    pub fn place(&mut self, d: &morf::ShaderData) -> Option<[u32; 2]> {
        let [w, h] = d.size();
        self.0.place_with((d.id(), [0, 0, w, h]), d.content_hash(), |_, at, staging, uploads| {
            let off = staging.len();
            staging.reserve((w as usize) * (h as usize) * 4);
            for &v in d.values() { staging.extend_from_slice(&v.to_le_bytes()); }
            uploads.push((AtlasUploadRect { x: at[0], y: at[1], width: w, height: h }, off));
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morf::image::{Image, ImageFormat};

    #[test]
    fn gpu_managed_resize_reclaims_stale_slots_without_resetting_ui_atlas() {
        let mut slots = ImageSlots::default();
        let icon = Image::blank(32, 32, ImageFormat::Rgba8);
        let icon_origin = slots.place(&icon.texels()).expect("place ui icon");

        // Simulate dragging a large GPU-managed compute surface across consecutive
        // resizes (each minting a fresh Image::blank ID); 4000x4000 forces the
        // stale-slot reclamation path inside the 8192 atlas.
        for step in 0..12u32 {
            let spec = Image::blank(5000 + step, 4000, ImageFormat::R16);
            let spec_id = spec.texels().id();
            slots.begin_pass();
            slots.set_pending_gpu_managed([spec_id]);
            assert_eq!(slots.place(&icon.texels()), Some(icon_origin));
            assert!(slots.place(&spec.texels()).is_some(), "step {step} must fit after reclaiming stale GPU slot");
            slots.clear_pending_gpu_pins();
        }
        assert_eq!(slots.reset_count(), 0, "resized GPU-managed surface must never thrash the whole UI atlas");
        assert!(slots.gpu_managed_count() <= 2, "stale GPU-managed IDs must be pruned, got {}", slots.gpu_managed_count());
        assert_eq!(slots.slot_origin(icon.texels().id(), [32, 32]), Some(icon_origin));

        slots.reset();
        assert_eq!(slots.gpu_managed_count(), 0, "reset() must clear gpu_managed");
    }

    #[test]
    fn gpu_surface_auto_managed_stages_zero_bytes_and_reclaims_cleanly() {
        let mut slots = ImageSlots::default();
        for step in 0..10u32 {
            let surf = Image::gpu_surface(1600 + step, 640, ImageFormat::R16);
            slots.begin_pass();
            let at = slots.place(&surf.texels()).expect("gpu_surface must place without manual pin");
            assert_eq!(slots.pending_bytes(), 0, "gpu_surface must stage 0 CPU bytes");
            assert_eq!(slots.slot_origin(surf.texels().id(), [1600 + step, 640]), Some(at));
        }
        assert_eq!(slots.reset_count(), 0);
    }

    #[test]
    fn stage_cpu_matches_reference_packing_for_rgba8_r8_r16() {
        let mut slots = ImageSlots::default();

        // Rgba8 full + sub-rect
        let rgba = Image::blank(6, 4, ImageFormat::Rgba8);
        let rgba_bytes: Vec<u8> = (0..6 * 4 * 4).map(|i| ((i * 37 + 13) % 256) as u8).collect();
        rgba.write([0, 0, 6, 4], &rgba_bytes);
        slots.place(&rgba.texels()).expect("place rgba");
        let ups: Vec<_> = slots.uploads(AtlasTextureId::IMAGES).collect();
        assert_eq!(ups.len(), 1);
        assert_eq!(ups[0].bytes, rgba_bytes.as_slice());
        slots.sent();

        let sub = vec![10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 110, 120, 130, 140, 150, 160];
        rgba.write([2, 1, 2, 2], &sub);
        slots.place(&rgba.texels()).expect("place rgba sub");
        let ups: Vec<_> = slots.uploads(AtlasTextureId::IMAGES).collect();
        assert_eq!(ups.len(), 1);
        assert_eq!(ups[0].bytes, sub.as_slice());
        slots.sent();

        // R8
        let r8 = Image::blank(4, 3, ImageFormat::R8);
        let r8_bytes: Vec<u8> = (0..12).map(|i| (i * 19 + 5) as u8).collect();
        r8.write([0, 0, 4, 3], &r8_bytes);
        slots.place(&r8.texels()).expect("place r8");
        let ups: Vec<_> = slots.uploads(AtlasTextureId::IMAGES).collect();
        let want_r8: Vec<u8> = r8_bytes.iter().flat_map(|&v| [v, v, 0, 255]).collect();
        assert_eq!(ups[0].bytes, want_r8.as_slice());
        slots.sent();

        // R16 (little-endian [lo, hi] -> RGBA [hi, lo, 0, 255])
        let r16 = Image::blank(4, 2, ImageFormat::R16);
        let r16_vals: Vec<u16> = (0..8).map(|i| 0x1200 + i * 0x0111).collect();
        let r16_bytes: Vec<u8> = r16_vals.iter().flat_map(|v| v.to_le_bytes()).collect();
        r16.write([0, 0, 4, 2], &r16_bytes);
        slots.place(&r16.texels()).expect("place r16");
        let ups: Vec<_> = slots.uploads(AtlasTextureId::IMAGES).collect();
        let want_r16: Vec<u8> = r16_vals.iter().flat_map(|v| [(v >> 8) as u8, (v & 0xff) as u8, 0, 255]).collect();
        assert_eq!(ups[0].bytes, want_r16.as_slice());
    }
}
