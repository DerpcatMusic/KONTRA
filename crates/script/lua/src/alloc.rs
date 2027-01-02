//! The Luau heaps' arenas (04-SCRIPT.md §4, "Real-time safety"; option A of
//! `spikes/luau-alloc-mlua.md`). mlua's Luau allocator calls the Rust global
//! allocator; binaries or cdylibs that install [`Routed`] as their
//! `#[global_allocator]` (or enable the opt-in `routed-allocator` feature) send
//! every allocation made inside a [`Scope`] to the TLSF arena of the Lua state
//! that opened it, and everything else to the system heap. Library embedders
//! are never forced to adopt [`Routed`].
//!
//! Each Lua state holds its own single-owner arena ([`Claim`]) with zero
//! spinlocks during audio-thread execution. Cross-thread frees push into a
//! lock-free intrusive MPSC stack (`remote_free`) drained on the owner thread's
//! next scope entry or allocation. Audio-thread arena overflow never calls
//! `System.alloc`: it records a spill and returns null for deterministic OOM.

// The global allocator is the one FFI-shaped module here (09-BUILD.md §1.8):
// each unsafe block carries its SAFETY note.
#![allow(unsafe_code)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, UnsafeCell};
use std::hint::spin_loop;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, AtomicUsize, Ordering};

use rlsf::Tlsf;

/// Largest block `(32 << 25) - 32` bytes, about 1 GiB; second-level classes of 32.
type Heap = Tlsf<'static, u32, u32, 25, 32>;
/// Dedicated per-state arenas (`1..ARENAS`); slot `0` is overflow fallback only.
pub const ARENAS: usize = 256;
/// Pools are aligned to, and a whole number of, granules, so each granule
/// belongs to one arena; also the smallest pool added at a time.
const GRANULE: usize = 4 << 20;
const SHIFT: u32 = GRANULE.trailing_zeros();
/// Bits reserved for the arena index in [`OWNERS`] (`granule << INDEX_BITS | arena`).
const INDEX_BITS: u32 = 12;
const INDEX_MASK: u64 = (1 << INDEX_BITS) - 1;
/// Slots of the granule → arena table, kept at most half full: 64 GiB of
/// pools in all.
const SLOTS: usize = 1 << 15;
const PAGE: usize = 4096;

/// Intrusive node written into freed blocks pushed from non-owner threads.
#[repr(C)]
struct RemoteNode {
    next: *mut RemoteNode,
    align: usize,
}

#[inline]
fn padded_layout(layout: Layout) -> Layout {
    let size = layout.size().max(std::mem::size_of::<RemoteNode>());
    let align = layout.align().max(std::mem::align_of::<RemoteNode>());
    // SAFETY: `align` is a power of two (`max` of powers of two) and `size >= 16`.
    unsafe { Layout::from_size_align_unchecked(size, align) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    Load,
    Audio,
}

static NEXT_TID: AtomicU64 = AtomicU64::new(1);
static AUDIO_SYSTEM_ALLOCS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    /// This thread's scope and its arena. Const-initialised with no
    /// destructor, so reading it never allocates.
    static MODE: Cell<(Mode, usize)> = const { Cell::new((Mode::Off, 0)) };
    /// Non-zero unique ID for the current thread (const-init, zero alloc).
    static TID: Cell<u64> = const { Cell::new(0) };
    /// This thread's audio-scope spills, so one audio thread's count is not
    /// moved by another's.
    static SPILLS: Cell<u64> = const { Cell::new(0) };
    /// Thread-local allocation/deallocation counter active inside [`audit`].
    #[cfg(feature = "alloc-audit")]
    static AUDIT: Cell<Option<u64>> = const { Cell::new(None) };
}

#[cfg(feature = "alloc-audit")]
#[inline]
fn note_audit() {
    let _ = AUDIT.try_with(|c| {
        if let Some(n) = c.get() {
            c.set(Some(n.saturating_add(1)));
        }
    });
}

/// Runs `f` while counting every allocation, reallocation, and deallocation
/// performed on the current thread through [`Routed`].
#[cfg(feature = "alloc-audit")]
pub fn audit<R>(f: impl FnOnce() -> R) -> (R, u64) {
    struct Guard(Option<u64>);
    impl Drop for Guard {
        fn drop(&mut self) {
            let count = AUDIT.replace(self.0).unwrap_or(0);
            if let Some(outer) = self.0 {
                AUDIT.set(Some(outer.saturating_add(count)));
            }
        }
    }

    let prev = AUDIT.replace(Some(0));
    let guard = Guard(prev);
    let out = f();
    let count = AUDIT.get().unwrap_or(0);
    drop(guard);
    (out, count)
}

fn mode() -> (Mode, usize) {
    MODE.try_with(Cell::get).unwrap_or((Mode::Off, 0))
}

#[inline]
fn current_tid() -> u64 {
    TID.try_with(|c| {
        let v = c.get();
        if v != 0 {
            return v;
        }
        let next = NEXT_TID.fetch_add(1, Ordering::Relaxed);
        c.set(next);
        next
    })
    .unwrap_or(0)
}

/// One Lua state's arena, held for the state's life and given back on drop.
/// Drop it after the state (and anything allocated in its scopes).
#[derive(Debug)]
pub struct Claim(usize);

impl Claim {
    /// A free dedicated arena, or slot 0 when all [`ARENAS`] are held. An
    /// arena given back keeps its pools for the next state.
    #[must_use]
    pub fn arena() -> Self {
        let free = (ARENA.iter().enumerate().skip(1)).find(|(_, a)| {
            a.claimed
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        });
        Self(free.map_or(0, |(n, _)| n))
    }

    /// Building the state: the arena grows to fit.
    pub fn load(&self) -> Scope {
        let acquired = ARENA
            .get(self.0)
            .is_some_and(|a| a.enter(current_tid(), true));
        Scope {
            prev: MODE.replace((Mode::Load, self.0)),
            arena: self.0,
            acquired,
        }
    }

    /// Running a callback on the audio thread: the arena never grows and never
    /// falls back to `System.alloc`.
    pub fn audio(&self) -> Scope {
        let acquired = ARENA
            .get(self.0)
            .is_some_and(|a| a.enter(current_tid(), false));
        Scope {
            prev: MODE.replace((Mode::Audio, self.0)),
            arena: self.0,
            acquired,
        }
    }

    /// Makes sure the arena has at least `bytes` free (by its count; TLSF
    /// fragmentation is not measured). Called after a load, off the audio thread.
    pub fn reserve(&self, bytes: usize) {
        if let Some(arena) = ARENA.get(self.0) {
            arena.reserve(bytes);
        }
    }

    /// Approximate unallocated bytes currently in this arena's pools.
    #[must_use]
    pub fn free_bytes(&self) -> usize {
        ARENA.get(self.0).map_or(0, |a| {
            let pooled = a.pooled.load(Ordering::Relaxed);
            let live = a.live.load(Ordering::Relaxed);
            pooled.saturating_sub(live)
        })
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(arena) = ARENA.get(self.0).filter(|_| self.0 != 0) {
            let tid = current_tid();
            let acquired = arena.enter(tid, true);
            if acquired {
                arena.leave();
            }
            arena.claimed.store(false, Ordering::Release);
        }
    }
}

/// Sends this thread's allocations to an arena until dropped. Scopes nest.
#[must_use = "the scope ends when this guard is dropped"]
pub struct Scope {
    prev: (Mode, usize),
    arena: usize,
    acquired: bool,
}

impl Drop for Scope {
    fn drop(&mut self) {
        if self.acquired
            && let Some(arena) = ARENA.get(self.arena)
        {
            arena.leave();
        }
        MODE.set(self.prev);
    }
}

#[repr(align(128))]
struct Arena {
    owner_tid: AtomicU64,
    remote_free: AtomicPtr<RemoteNode>,
    heap: UnsafeCell<Heap>,
    pooled: AtomicUsize,
    live: AtomicUsize,
    claimed: AtomicBool,
}

// SAFETY: `heap` is only reached while holding `owner_tid == current_tid()`,
// and `remote_free` is a lock-free Treiber stack; all other fields are atomic.
unsafe impl Sync for Arena {}

static ARENA: [Arena; ARENAS] = [const {
    Arena {
        owner_tid: AtomicU64::new(0),
        remote_free: AtomicPtr::new(ptr::null_mut()),
        heap: UnsafeCell::new(Tlsf::new()),
        pooled: AtomicUsize::new(0),
        live: AtomicUsize::new(0),
        claimed: AtomicBool::new(false),
    }
}; ARENAS];
/// Each granule of a pool, as `granule << INDEX_BITS | arena`; 0 is free.
/// Open addressing, never removed (a pool is never freed).
static OWNERS: [AtomicU64; SLOTS] = [const { AtomicU64::new(0) }; SLOTS];
/// Granules registered, to keep [`OWNERS`] at most half full.
static GRANULES: AtomicUsize = AtomicUsize::new(0);
/// Inclusive bounds of all registered pool granules, updated with `Release`
/// before publishing granules so non-arena `System` frees bypass the 256 KiB
/// [`OWNERS`] hash table in one hot cache-line check.
static MIN_GRANULE: AtomicU64 = AtomicU64::new(u64::MAX);
static MAX_GRANULE: AtomicU64 = AtomicU64::new(0);

/// First probe index for granule `g` in [`OWNERS`] (`SLOTS` is a power of two).
#[inline(always)]
fn owner_start(g: u64) -> usize {
    (g.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - SLOTS.trailing_zeros())) as usize
}

/// The table's slots in the order granule `g` probes them.
fn slots(g: u64) -> impl Iterator<Item = &'static AtomicU64> {
    let start = owner_start(g);
    let mask = SLOTS - 1;
    (0..SLOTS).filter_map(move |i| OWNERS.get((start + i) & mask))
}

#[inline(always)]
fn granule(at: usize) -> u64 {
    (at >> SHIFT) as u64
}

/// The arena whose pool holds `p`.
#[inline]
fn owner(p: *mut u8) -> Option<&'static Arena> {
    let g = granule(p as usize);
    if g < MIN_GRANULE.load(Ordering::Acquire) || g > MAX_GRANULE.load(Ordering::Acquire) {
        return None;
    }
    let start = owner_start(g);
    let mask = SLOTS - 1;
    for i in 0..SLOTS {
        let Some(slot) = OWNERS.get((start + i) & mask) else {
            break;
        };
        match slot.load(Ordering::Acquire) {
            0 => return None,
            e if e >> INDEX_BITS == g => return ARENA.get((e & INDEX_MASK) as usize),
            _ => {}
        }
    }
    None
}

impl Arena {
    /// Acquires exclusive heap ownership for `tid` and drains any remote frees.
    /// Returns `true` if ownership was acquired here (`false` when already held
    /// by a nested scope on `tid`, or when contended in non-blocking mode).
    fn enter(&self, tid: u64, may_spin: bool) -> bool {
        if tid == 0 {
            return false;
        }
        if self.owner_tid.load(Ordering::Relaxed) == tid {
            return false;
        }
        if self
            .owner_tid
            .compare_exchange(0, tid, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            if !may_spin {
                // Non-blocking RT path: never spin on the audio thread.
                return false;
            }
            let since = std::time::Instant::now();
            while self
                .owner_tid
                .compare_exchange_weak(0, tid, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                spin_loop();
            }
            crate::probe::waited(since);
        }
        // SAFETY: we now hold exclusive `owner_tid == tid`.
        unsafe { self.drain_remote_locked() };
        true
    }

    fn leave(&self) {
        // SAFETY: caller holds exclusive `owner_tid`.
        unsafe { self.drain_remote_locked() };
        self.owner_tid.store(0, Ordering::Release);
    }

    /// SAFETY: caller must hold exclusive `owner_tid == current_tid()`.
    unsafe fn drain_remote_locked(&self) {
        if self.remote_free.load(Ordering::Relaxed).is_null() {
            return;
        }
        let mut head = self.remote_free.swap(ptr::null_mut(), Ordering::Acquire);
        // SAFETY: `head` and its chain came from `push_remote` and are exclusively ours.
        let heap = unsafe { &mut *self.heap.get() };
        while !head.is_null() {
            // SAFETY: `head` is valid and aligned for `RemoteNode`.
            let (next, align) = unsafe { ((*head).next, (*head).align) };
            if let Some(block) = NonNull::new(head.cast::<u8>()) {
                // SAFETY: `block` was allocated by `heap` with `align`.
                unsafe { heap.deallocate(block, align) };
            }
            head = next;
        }
    }

    fn push_remote(&self, p: *mut u8, align: usize) {
        let node = p.cast::<RemoteNode>();
        // SAFETY: `p` is `>= size_of::<RemoteNode>()` bytes and `align_of::<RemoteNode>()`-aligned,
        // and we have exclusive ownership while deallocating it.
        unsafe { (*node).align = align };
        let mut head = self.remote_free.load(Ordering::Relaxed);
        loop {
            // SAFETY: `node` is exclusively ours until published via CAS.
            unsafe { (*node).next = head };
            match self.remote_free.compare_exchange_weak(
                head,
                node,
                Ordering::Release,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => head = actual,
            }
        }
    }

    fn try_with_owner<R>(&self, may_spin: bool, f: impl FnOnce(&mut Heap) -> R) -> Option<R> {
        self.try_with_owner_tid(current_tid(), may_spin, f)
    }

    fn try_with_owner_tid<R>(
        &self,
        tid: u64,
        may_spin: bool,
        f: impl FnOnce(&mut Heap) -> R,
    ) -> Option<R> {
        if tid == 0 {
            return None;
        }
        let already_owned = self.owner_tid.load(Ordering::Relaxed) == tid;
        let acquired = if already_owned {
            false
        } else if self.enter(tid, may_spin) {
            true
        } else {
            return None;
        };
        // SAFETY: either `already_owned` or `enter` succeeded, so `owner_tid == tid`.
        let result = f(unsafe { &mut *self.heap.get() });
        if acquired {
            self.leave();
        }
        Some(result)
    }

    fn with_owner<R>(&self, f: impl FnOnce(&mut Heap) -> R) -> Option<R> {
        self.try_with_owner(true, f)
    }

    /// Allocates a pool of at least `bytes` and a quarter of what the arena
    /// holds, its pages touched now so the audio thread never faults them
    /// in. Runs outside the lock.
    fn prepare(&self, bytes: usize) -> Option<(NonNull<u8>, Layout)> {
        let size = (bytes
            .max(GRANULE)
            .max(self.pooled.load(Ordering::Relaxed) / 4))
        .next_multiple_of(GRANULE);
        let layout = Layout::from_size_align(size, GRANULE).ok()?;
        // SAFETY: `layout` has a non-zero size.
        let block = NonNull::new(unsafe { System.alloc(layout) })?;
        // Volatile, one write per page: a plain zeroing after `alloc` may be
        // turned into `calloc`, which leaves the pages unmapped.
        for page in (0..size).step_by(PAGE) {
            // SAFETY: `page < size`, inside the block.
            unsafe { ptr::write_volatile(block.as_ptr().add(page), 0) };
        }
        Some((block, layout))
    }

    /// Hands a prepared pool to the heap; false when the owner table is
    /// full. The pool is never freed.
    fn publish(&self, heap: &mut Heap, block: NonNull<u8>, size: usize) -> bool {
        let Some(index) = ARENA.iter().position(|a| ptr::eq(a, self)) else {
            return false;
        };
        let count = size >> SHIFT;
        if GRANULES.fetch_add(count, Ordering::Relaxed) + count > SLOTS / 2 {
            GRANULES.fetch_sub(count, Ordering::Relaxed);
            return false;
        }
        let first = granule(block.as_ptr() as usize);
        let last = first.saturating_add((count as u64).saturating_sub(1));
        MIN_GRANULE.fetch_min(first, Ordering::Release);
        MAX_GRANULE.fetch_max(last, Ordering::Release);
        for g in (first..).take(count) {
            let entry = g << INDEX_BITS | index as u64;
            // At most half full, so a free slot is always found.
            let _ = slots(g).find(|slot| {
                slot.compare_exchange(0, entry, Ordering::Release, Ordering::Relaxed)
                    .is_ok()
            });
        }
        // SAFETY: the heap owns the block from here on and it is never freed,
        // so it outlives the heap.
        unsafe { heap.insert_free_block_ptr(NonNull::slice_from_raw_parts(block, size)) };
        self.pooled.fetch_add(size, Ordering::Relaxed);
        true
    }

    /// Publishes a prepared pool, or gives it back when no slot is left.
    fn add(&self, pool: NonNull<u8>, layout: Layout, then: Option<Layout>) -> Option<*mut u8> {
        let (block, published) = self
            .with_owner(|heap| {
                if self.publish(heap, pool, layout.size()) {
                    (then.and_then(|l| self.take(heap, l)), true)
                } else {
                    (None, false)
                }
            })
            .unwrap_or((None, false));
        if !published {
            // SAFETY: allocated by `prepare` with this layout and not shared.
            unsafe { System.dealloc(pool.as_ptr(), layout) };
        }
        block
    }

    fn take(&self, heap: &mut Heap, layout: Layout) -> Option<*mut u8> {
        let block = heap.allocate(layout)?;
        self.live.fetch_add(layout.size(), Ordering::Relaxed);
        Some(block.as_ptr())
    }

    fn alloc(&self, layout: Layout, grow: bool) -> *mut u8 {
        let padded = padded_layout(layout);
        if let Some(Some(block)) = self.try_with_owner(grow, |heap| {
            // SAFETY: `try_with_owner` holds exclusive `owner_tid`.
            unsafe { self.drain_remote_locked() };
            self.take(heap, padded)
        }) {
            return block;
        }
        if !grow {
            return ptr::null_mut();
        }
        // Room for the block rounded up to the next size class (TLSF takes a
        // good fit, up to 1/32 above), its alignment and the pool's headers.
        let room = padded
            .size()
            .saturating_add(padded.size() / 16)
            .saturating_add(padded.align() + PAGE);
        let Some((pool, pool_layout)) = self.prepare(room) else {
            return ptr::null_mut();
        };
        self.add(pool, pool_layout, Some(padded))
            .unwrap_or(ptr::null_mut())
    }

    fn reserve(&self, bytes: usize) {
        if self.with_owner(|_| {}).is_none() {
            return;
        }
        let pooled = self.pooled.load(Ordering::Relaxed);
        let live = self.live.load(Ordering::Relaxed);
        if pooled.saturating_sub(live) >= bytes {
            return;
        }
        if let Some((pool, layout)) = self.prepare(bytes) {
            self.add(pool, layout, None);
        }
    }
}

/// The global allocator: a Lua state's arena inside a [`Scope`], the system
/// heap outside. Audio scopes never fall back to `System.alloc`.
pub struct Routed;

// SAFETY: every block comes from `System` or an arena's heap with its layout,
// and goes back to the one that owns its address with that layout.
unsafe impl GlobalAlloc for Routed {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        #[cfg(feature = "alloc-audit")]
        note_audit();
        let (m, n) = mode();
        if m != Mode::Off {
            if m == Mode::Audio {
                crate::probe::alloc(layout.size());
            }
            if let Some(arena) = ARENA.get(n) {
                let block = arena.alloc(layout, m == Mode::Load);
                if !block.is_null() {
                    return block;
                }
            }
            let _ = SPILLS.try_with(|s| s.set(s.get() + 1));
            if m == Mode::Audio {
                return ptr::null_mut();
            }
        }
        if m == Mode::Audio {
            AUDIO_SYSTEM_ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: the caller's layout has a non-zero size.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if mode().0 == Mode::Off {
            #[cfg(feature = "alloc-audit")]
            note_audit();
            // SAFETY: as `alloc`.
            return unsafe { System.alloc_zeroed(layout) };
        }
        // SAFETY: as `alloc`; a non-null block has `layout.size()` bytes.
        let block = unsafe { self.alloc(layout) };
        if !block.is_null() {
            // SAFETY: see above.
            unsafe { ptr::write_bytes(block, 0, layout.size()) };
        }
        block
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        #[cfg(feature = "alloc-audit")]
        note_audit();
        match NonNull::new(p).and_then(|block| Some((block, owner(p)?))) {
            Some((block, arena)) => {
                let padded = padded_layout(layout);
                arena.live.fetch_sub(padded.size(), Ordering::Relaxed);
                let tid = current_tid();
                if tid != 0 && arena.owner_tid.load(Ordering::Relaxed) == tid {
                    // SAFETY: `tid` holds exclusive ownership of `arena.heap`.
                    unsafe { (*arena.heap.get()).deallocate(block, padded.align()) };
                } else {
                    arena.push_remote(p, padded.align());
                }
            }
            // SAFETY: no arena's, so `System` allocated it with `layout`.
            None => unsafe { System.dealloc(p, layout) },
        }
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let owned = owner(p);
        let (m, n) = mode();
        if owned.is_none() && m == Mode::Off {
            #[cfg(feature = "alloc-audit")]
            note_audit();
            // SAFETY: the caller's contract, and `System` owns `p`.
            return unsafe { System.realloc(p, layout, new_size) };
        }
        let Ok(new) = Layout::from_size_align(new_size, layout.align()) else {
            return ptr::null_mut();
        };
        let padded_old = padded_layout(layout);
        let padded_new = padded_layout(new);
        // In place only within the scope's own arena.
        let scoped = ARENA.get(n).filter(|_| m != Mode::Off);
        if let (Some(arena), Some(mine)) = (owned, scoped)
            && ptr::eq(arena, mine)
            && let Some(block) = NonNull::new(p)
        {
            // SAFETY: `try_with_owner` holds exclusive access to `heap`, which
            // allocated `block` with `padded_old.align()`. In `Mode::Audio`,
            // `may_spin = false` guarantees zero spinning on contention.
            let moved = arena
                .try_with_owner(m != Mode::Audio, |heap| unsafe {
                    heap.reallocate(block, padded_new)
                })
                .flatten();
            if let Some(moved) = moved {
                #[cfg(feature = "alloc-audit")]
                note_audit();
                if m == Mode::Audio {
                    crate::probe::alloc(new_size);
                }
                arena.live.fetch_add(padded_new.size(), Ordering::Relaxed);
                arena.live.fetch_sub(padded_old.size(), Ordering::Relaxed);
                return moved.as_ptr();
            }
        }
        // Between heaps, or the arena is full: allocate, copy, free.
        // SAFETY: `new` has a non-zero size (the caller's contract).
        let block = unsafe { self.alloc(new) };
        if !block.is_null() {
            // SAFETY: both blocks hold at least the bytes copied, and differ.
            unsafe {
                ptr::copy_nonoverlapping(p, block, layout.size().min(new_size));
                self.dealloc(p, layout);
            }
        }
        block
    }
}

/// Whether the current thread is inside an audio-thread [`Scope`] (`Mode::Audio`).
/// Const-initialized TLS read: zero allocations, safe on RT audio paths.
#[inline]
#[must_use]
pub fn is_audio_mode() -> bool {
    mode().0 == Mode::Audio
}

/// Whether `p` points inside one of [`Routed`]'s TLSF arena pools.
#[inline]
#[must_use]
pub fn is_arena_ptr(p: *const u8) -> bool {
    owner(p.cast_mut()).is_some()
}

/// This thread's audio-scope allocations that did not fit their arena.
/// Zero is the target (audio mode returns null instead of calling `System.alloc`).
pub fn spills() -> u64 {
    SPILLS.try_with(Cell::get).unwrap_or(0)
}

/// Total `System.alloc` calls executed while in [`Mode::Audio`] (must always remain 0).
pub fn audio_system_allocs() -> u64 {
    AUDIO_SYSTEM_ALLOCS.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::{Claim, owner, spills};

    #[test]
    fn scoped_blocks_come_from_their_arena_and_go_back_by_address() {
        let arena = Claim::arena();
        let other = Claim::arena();
        arena.reserve(1 << 20);
        let (inside, before) = {
            let _scope = arena.audio();
            let mut v = vec![1u8; 1000];
            // Growing in scope stays in the arena.
            v.resize(100_000, 2);
            (v, spills())
        };
        let mine = owner(inside.as_ptr().cast_mut()).expect("in an arena");
        assert_eq!(inside.get(999..1001), Some(&[1, 2][..]));
        // Another state's load grows its own arena, not this one.
        let theirs = {
            let _scope = other.load();
            vec![0u8; 1 << 20]
        };
        let theirs_owner = owner(theirs.as_ptr().cast_mut()).expect("in an arena");
        assert!(!std::ptr::eq(mine, theirs_owner));
        // Growing out of scope moves the bytes to the system heap.
        let mut moved = inside;
        moved.resize(200_000, 3);
        assert!(owner(moved.as_ptr().cast_mut()).is_none());
        assert_eq!(moved.get(99_999..100_001), Some(&[2, 3][..]));
        let outside = vec![0u8; 1000];
        assert!(owner(outside.as_ptr().cast_mut()).is_none());
        assert_eq!(spills(), before);
    }

    #[test]
    fn a_load_scope_grows_the_arena() {
        let arena = Claim::arena();
        let _scope = arena.load();
        let big = vec![0u8; 40 << 20];
        assert!(owner(big.as_ptr().cast_mut()).is_some());
    }

    #[test]
    fn enter_non_blocking_returns_immediately_under_contention_without_spinning() {
        use std::sync::{Arc, Barrier, mpsc};
        use std::time::Duration;

        let claim = Arc::new(Claim::arena());
        claim.reserve(1 << 20);
        let idx = claim.0;
        let locked = Arc::new(Barrier::new(2));
        let (done_tx, done_rx) = mpsc::channel::<()>();

        let locked_a = Arc::clone(&locked);
        let claim_a = Arc::clone(&claim);
        let holder = std::thread::spawn(move || {
            let _load = claim_a.load();
            // Signal that thread A holds exclusive `owner_tid` on `claim_a`.
            locked_a.wait();
            // Wait until thread B proves `enter(tid, false)` returned WITHOUT waiting for us!
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("thread B must not spin/deadlock on non-blocking enter");
        });

        locked.wait();
        let arena = &super::ARENA[idx];
        let my_tid = super::current_tid();
        assert!(
            !arena.enter(my_tid, false),
            "contended Arena::enter(tid, false) must return false immediately"
        );
        let layout = std::alloc::Layout::from_size_align(64, 8).unwrap();
        assert!(
            arena.alloc(layout, false).is_null(),
            "contended non-growing Arena::alloc must return null without spinning"
        );
        // Unblock thread A only AFTER proving non-blocking return!
        done_tx.send(()).unwrap();
        holder.join().unwrap();
    }

    #[test]
    fn with_owner_rejects_zero_tid_without_touching_heap() {
        let claim = Claim::arena();
        let arena = &super::ARENA[claim.0];
        let mut called = false;
        assert!(
            arena
                .try_with_owner_tid(0, true, |_| {
                    called = true;
                    42
                })
                .is_none(),
            "cold-path ownership acquisition must reject tid == 0"
        );
        assert!(
            !called,
            "closure must never run when tid == 0 (no unlocked heap access)"
        );
        assert!(
            arena.with_owner(|_| 7) == Some(7),
            "with_owner must run normally for a valid thread id"
        );
    }
}
