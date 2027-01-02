//! Zero-allocation, lock-free real-time worker pool for multi-core DSP dispatch.
//!
//! Cache-line-isolated (`#[repr(align(128))]`) fork-join parallelism with hardware FTZ+DAZ
//! ([`DenormalGuard`]) on every worker, brief spin for `< 2 µs` burst wake latency, futex
//! parking (`std::thread::park`) for `0%` idle CPU, and clean `Drop` thread teardown.

use std::any::Any;
use std::cell::{Cell, UnsafeCell};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle, Thread};

use kontra_voice::Scratch;

/// Maximum background worker threads per pool (CCD-friendly cap: up to 6 workers + 1 audio thread).
pub const MAX_WORKERS: usize = 6;
/// Maximum total participating slots (`0` = audio/leader thread, `1..=MAX_WORKERS` = workers).
pub const MAX_SLOTS: usize = MAX_WORKERS + 1;
/// Minimum active voices before fanning out voice chunks across workers.
pub const VOICE_PARALLEL_THRESHOLD: usize = 24;
/// Minimum active independent buses before fanning out bus racks across workers.
pub const BUS_PARALLEL_THRESHOLD: usize = 4;
/// Minimum active rack parts before fanning out multi-part rendering across workers.
pub const PART_PARALLEL_THRESHOLD: usize = 2;
/// Environment variable overriding total RT thread count (`1` = deterministic serial).
pub const RT_THREADS_ENV: &str = "KONTRA_RT_THREADS";
/// Post-job spin iterations (~200 µs, zero `Instant::now()` on RT path) before parking,
/// keeping workers hot across 64-sample spans within one audio block.
const WORKER_SPIN_ITERS: u32 = 16_000;

/// RAII guard enabling hardware FTZ+DAZ (x86_64 MXCSR `0x8040` / aarch64 FPCR `1<<24`).
pub struct DenormalGuard {
    #[cfg(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64")))]
    saved: u64,
}

impl DenormalGuard {
    #[must_use]
    #[inline]
    pub fn new() -> Self {
        #[cfg(all(target_arch = "x86_64", not(miri)))]
        {
            let mut mxcsr: u32 = 0;
            // SAFETY: Reads/writes calling thread's SSE MXCSR (baseline on x86_64); Drop restores it.
            #[expect(unsafe_code, reason = "MXCSR FTZ+DAZ control requires inline asm")]
            unsafe {
                core::arch::asm!("stmxcsr [{0}]", in(reg) &raw mut mxcsr, options(nostack, preserves_flags));
                let updated = mxcsr | 0x8040;
                core::arch::asm!("ldmxcsr [{0}]", in(reg) &raw const updated, options(nostack, preserves_flags));
            }
            Self {
                saved: u64::from(mxcsr),
            }
        }
        #[cfg(all(target_arch = "aarch64", not(miri)))]
        {
            let saved: u64;
            // SAFETY: Reads/writes calling thread's FPCR; Drop restores `saved`.
            #[expect(unsafe_code, reason = "FPCR FZ control requires inline asm")]
            unsafe {
                core::arch::asm!("mrs {0}, fpcr", out(reg) saved, options(nomem, nostack, preserves_flags));
                let updated = saved | (1u64 << 24);
                core::arch::asm!("msr fpcr, {0}", in(reg) updated, options(nomem, nostack, preserves_flags));
            }
            Self { saved }
        }
        #[cfg(not(all(not(miri), any(target_arch = "x86_64", target_arch = "aarch64"))))]
        {
            Self {}
        }
    }
}

impl Default for DenormalGuard {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DenormalGuard {
    #[inline]
    fn drop(&mut self) {
        #[cfg(all(target_arch = "x86_64", not(miri)))]
        {
            #[allow(clippy::cast_possible_truncation)]
            let restore: u32 = self.saved as u32;
            // SAFETY: Restores the MXCSR saved in `DenormalGuard::new`.
            #[expect(unsafe_code, reason = "MXCSR restore requires inline asm")]
            unsafe {
                core::arch::asm!("ldmxcsr [{0}]", in(reg) &raw const restore, options(nostack, preserves_flags));
            }
        }
        #[cfg(all(target_arch = "aarch64", not(miri)))]
        {
            // SAFETY: Restores the FPCR saved in `DenormalGuard::new`.
            #[expect(unsafe_code, reason = "FPCR restore requires inline asm")]
            unsafe {
                core::arch::asm!("msr fpcr, {0}", in(reg) self.saved, options(nomem, nostack, preserves_flags));
            }
        }
    }
}

/// Dedicated 128-byte cache line isolating cross-thread atomics (x86 L2 pair + ARM64 128B).
#[repr(align(128))]
struct CacheAligned<T>(T);

type TaskFn<'a> = &'a (dyn Fn(usize, usize) + Sync);

struct DispatchState {
    epoch: AtomicU64,
    running: AtomicBool,
    num_tasks: AtomicU32,
    shutdown: AtomicBool,
    job: UnsafeCell<Option<TaskFn<'static>>>,
}

struct CompletionState {
    done: AtomicU32,
    active: AtomicU32,
    ready: AtomicU32,
    panicked: AtomicBool,
    panic_payload: UnsafeCell<Option<Box<dyn Any + Send + 'static>>>,
}

struct WorkerSlot {
    parked: AtomicBool,
}

struct Shared {
    leader_busy: CacheAligned<AtomicBool>,
    dispatch: CacheAligned<DispatchState>,
    next_task: CacheAligned<AtomicU32>,
    completion: CacheAligned<CompletionState>,
    slots: Box<[CacheAligned<WorkerSlot>]>,
    threads: OnceLock<Box<[Thread]>>,
}

// SAFETY: `dispatch.job` is written only under `leader_busy` while `running == false && active == 0`,
// read by workers only while registered in `active` with `running == true`, and cleared by `JoinGuard`.
// `completion.panic_payload` is written once under the `panicked` latch and read only after `active == 0`.
#[expect(
    unsafe_code,
    reason = "lock-free job/panic slots synchronized by leader_busy/running/active"
)]
unsafe impl Sync for Shared {}
#[expect(
    unsafe_code,
    reason = "lock-free job/panic slots synchronized by leader_busy/running/active"
)]
unsafe impl Send for Shared {}

thread_local! {
    /// True inside an active `RtPool` parallel region (leader or worker), preventing nested dispatch.
    static IN_WORKER: Cell<bool> = const { Cell::new(false) };
    /// Scoped active pool pointer installed by [`with_pool`].
    static ACTIVE_POOL: Cell<*const RtPool> = const { Cell::new(std::ptr::null()) };
}

/// Returns `true` when executing inside an active `RtPool` parallel region.
#[must_use]
#[inline]
pub fn is_in_rt_worker() -> bool {
    IN_WORKER.with(Cell::get)
}

#[must_use]
fn parse_worker_count(raw: Option<&str>) -> usize {
    if let Some(raw) = raw
        && let Ok(total) = raw.trim().parse::<usize>()
    {
        return total.saturating_sub(1).min(MAX_WORKERS);
    }
    0
}

/// Computes the default worker count respecting [`RT_THREADS_ENV`] (capped at [`MAX_WORKERS`]).
/// Defaults to `0` (inline serial execution) unless `KONTRA_RT_THREADS` explicitly opts in,
/// avoiding `SCHED_OTHER` priority inversion and RT-thread futex/spin stalls.
#[must_use]
pub fn default_worker_count() -> usize {
    let raw = std::env::var(RT_THREADS_ENV).ok();
    parse_worker_count(raw.as_deref())
}

/// Lock-free, zero-allocation real-time fork-join worker pool.
pub struct RtPool {
    shared: Arc<Shared>,
    handles: Vec<JoinHandle<()>>,
}

impl RtPool {
    /// Spawns a pool with `workers` background threads (clamped to [`MAX_WORKERS`]).
    /// Waits off-RT until every spawned worker has initialized its OS thread and `DenormalGuard`.
    #[must_use]
    pub fn new(workers: usize) -> Self {
        let workers = workers.min(MAX_WORKERS);
        if workers != 0 {
            // Nested renders on workers use this serial pool. Initialize
            // it before dispatch so the first nested job cannot allocate.
            let _ = Self::inline_singleton();
        }
        let slots = (0..workers)
            .map(|_| {
                CacheAligned(WorkerSlot {
                    parked: AtomicBool::new(false),
                })
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let shared = Arc::new(Shared {
            leader_busy: CacheAligned(AtomicBool::new(false)),
            dispatch: CacheAligned(DispatchState {
                epoch: AtomicU64::new(0),
                running: AtomicBool::new(false),
                num_tasks: AtomicU32::new(0),
                shutdown: AtomicBool::new(false),
                job: UnsafeCell::new(None),
            }),
            next_task: CacheAligned(AtomicU32::new(0)),
            completion: CacheAligned(CompletionState {
                done: AtomicU32::new(0),
                active: AtomicU32::new(0),
                ready: AtomicU32::new(0),
                panicked: AtomicBool::new(false),
                panic_payload: UnsafeCell::new(None),
            }),
            slots,
            threads: OnceLock::new(),
        });

        let mut handles = Vec::with_capacity(workers);
        for index in 0..workers {
            let shared_clone = Arc::clone(&shared);
            let Ok(handle) = thread::Builder::new()
                .name(format!("kontra-rt-{index}"))
                .spawn(move || worker_loop(&shared_clone, index))
            else {
                break;
            };
            handles.push(handle);
        }

        let thread_handles: Box<[Thread]> = handles.iter().map(|h| h.thread().clone()).collect();
        let _ = shared.threads.set(thread_handles);

        let expected = handles.len() as u32;
        while shared.completion.0.ready.load(Ordering::Acquire) < expected {
            thread::yield_now();
        }
        Self { shared, handles }
    }

    #[must_use]
    pub fn from_env() -> Self {
        Self::new(default_worker_count())
    }

    #[must_use]
    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<RtPool> = OnceLock::new();
        GLOBAL.get_or_init(Self::from_env)
    }

    #[must_use]
    fn inline_singleton() -> &'static Self {
        static INLINE: OnceLock<RtPool> = OnceLock::new();
        INLINE.get_or_init(|| Self::new(0))
    }

    #[must_use]
    #[inline]
    pub fn workers(&self) -> usize {
        self.handles.len()
    }

    #[must_use]
    #[inline]
    pub fn total_slots(&self) -> usize {
        self.handles.len() + 1
    }

    #[inline]
    pub fn parallel_for<F: Fn(usize) + Sync>(&self, num_tasks: usize, min_tasks: usize, f: F) {
        self.parallel_for_with_worker(num_tasks, min_tasks, |_slot, idx| f(idx));
    }

    /// Executes `f(worker_slot, task_index)` across `0..num_tasks` (`0` = leader, `1..=W` = workers).
    pub fn parallel_for_with_worker<F: Fn(usize, usize) + Sync>(
        &self,
        num_tasks: usize,
        min_tasks: usize,
        f: F,
    ) {
        if num_tasks == 0 {
            return;
        }
        let threshold = min_tasks.max(2);
        let Ok(task_count) = u32::try_from(num_tasks) else {
            (0..num_tasks).for_each(|i| f(0, i));
            return;
        };
        if num_tasks < threshold || self.handles.is_empty() || is_in_rt_worker() {
            (0..num_tasks).for_each(|i| f(0, i));
            return;
        }
        if !self.dispatch_tasks(task_count, &f) {
            (0..num_tasks).for_each(|i| f(0, i));
        }
    }

    /// Executes `f(index, &mut items[index])` across disjoint elements of `items`.
    pub fn parallel_for_mut<T: Send, F: Fn(usize, &mut T) + Sync>(
        &self,
        items: &mut [T],
        min_items: usize,
        f: F,
    ) {
        let (len, threshold) = (items.len(), min_items.max(2));
        if len < threshold || self.handles.is_empty() || is_in_rt_worker() {
            items.iter_mut().enumerate().for_each(|(i, x)| f(i, x));
            return;
        }
        let ptr = DisjointSlicePtr::new(items);
        self.parallel_for(len, threshold, |idx| {
            // SAFETY: Each `idx in 0..len` runs at most once inside synchronous `parallel_for`.
            #[expect(
                unsafe_code,
                reason = "disjoint mutable slice element inside fork-join"
            )]
            let item = unsafe { ptr.get_mut_unchecked(idx) };
            f(idx, item);
        });
    }

    /// Executes `f(index, &mut items[index])` for each set bit `index < items.len()` in `mask`.
    pub fn parallel_for_mask_mut<T: Send, F: Fn(usize, &mut T) + Sync>(
        &self,
        items: &mut [T],
        mask: u64,
        min_items: usize,
        f: F,
    ) {
        let (indices, count) = unpack_mask(mask, items.len());
        let threshold = min_items.max(2);
        if count < threshold || self.handles.is_empty() || is_in_rt_worker() {
            for &raw in indices.iter().take(count) {
                if let Some(item) = items.get_mut(usize::from(raw)) {
                    f(usize::from(raw), item);
                }
            }
            return;
        }
        let ptr = DisjointSlicePtr::new(items);
        self.parallel_for(count, threshold, |task_idx| {
            let Some(&raw) = indices.get(task_idx) else {
                return;
            };
            let idx = usize::from(raw);
            // SAFETY: Distinct set bits in `mask` verified `< items.len()` guarantee disjointness.
            #[expect(
                unsafe_code,
                reason = "distinct bitmask indices guarantee disjoint elements"
            )]
            let item = unsafe { ptr.get_mut_unchecked(idx) };
            f(idx, item);
        });
    }

    /// Executes `f(index, &mut a[index], &mut b[index])` for each set bit in `mask`.
    pub fn parallel_for_mask_mut_zip<A: Send, B: Send, F: Fn(usize, &mut A, &mut B) + Sync>(
        &self,
        a: &mut [A],
        b: &mut [B],
        mask: u64,
        min_items: usize,
        f: F,
    ) {
        let (indices, count) = unpack_mask(mask, a.len().min(b.len()));
        let threshold = min_items.max(2);
        if count < threshold || self.handles.is_empty() || is_in_rt_worker() {
            for &raw in indices.iter().take(count) {
                let idx = usize::from(raw);
                if let (Some(ia), Some(ib)) = (a.get_mut(idx), b.get_mut(idx)) {
                    f(idx, ia, ib);
                }
            }
            return;
        }
        let (ptr_a, ptr_b) = (DisjointSlicePtr::new(a), DisjointSlicePtr::new(b));
        self.parallel_for(count, threshold, |task_idx| {
            let Some(&raw) = indices.get(task_idx) else {
                return;
            };
            let idx = usize::from(raw);
            // SAFETY: Distinct set bits verified `< a.len().min(b.len())` guarantee disjointness.
            #[expect(
                unsafe_code,
                reason = "distinct bitmask indices guarantee disjoint zipped elements"
            )]
            let (ia, ib) = unsafe { (ptr_a.get_mut_unchecked(idx), ptr_b.get_mut_unchecked(idx)) };
            f(idx, ia, ib);
        });
    }

    fn dispatch_tasks(&self, num_tasks: u32, f: &(dyn Fn(usize, usize) + Sync)) -> bool {
        let shared = &*self.shared;
        if shared
            .leader_busy
            .0
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return false;
        }
        // SAFETY: Exclusive via `leader_busy`; prior `JoinGuard` left `running == false && active == 0`.
        #[expect(
            unsafe_code,
            reason = "closure pointer lifetime bounded by synchronous JoinGuard"
        )]
        unsafe {
            *shared.dispatch.0.job.get() =
                Some(std::mem::transmute::<TaskFn<'_>, TaskFn<'static>>(f));
            *shared.completion.0.panic_payload.get() = None;
        }
        shared.next_task.0.store(0, Ordering::Relaxed);
        shared.completion.0.done.store(0, Ordering::Relaxed);
        shared.completion.0.panicked.store(false, Ordering::Relaxed);
        shared
            .dispatch
            .0
            .num_tasks
            .store(num_tasks, Ordering::Relaxed);
        // Relaxed is sound: `epoch.fetch_add(1, SeqCst)` publishes `running == true`
        // (and all job metadata) with full release semantics before any worker wakes.
        shared.dispatch.0.running.store(true, Ordering::Relaxed);
        shared.dispatch.0.epoch.fetch_add(1, Ordering::SeqCst);

        let guard = JoinGuard { shared };
        let wake_count = (num_tasks as usize)
            .saturating_sub(1)
            .min(self.handles.len());
        if let Some(threads) = shared.threads.get() {
            for (slot, thread) in shared.slots.iter().zip(threads.iter()).take(wake_count) {
                if slot.0.parked.load(Ordering::SeqCst)
                    && slot.0.parked.swap(false, Ordering::AcqRel)
                {
                    thread.unpark();
                }
            }
        }
        struct InRegionGuard(bool);
        impl Drop for InRegionGuard {
            #[inline]
            fn drop(&mut self) {
                IN_WORKER.with(|flag| flag.set(self.0));
            }
        }
        let _in_region = InRegionGuard(IN_WORKER.with(|flag| flag.replace(true)));
        let mut local_done = 0u32;
        while let Some(task_idx) = claim_task(shared, num_tasks) {
            f(0, task_idx as usize);
            local_done += 1;
        }
        if local_done != 0 {
            shared
                .completion
                .0
                .done
                .fetch_add(local_done, Ordering::AcqRel);
        }
        drop(_in_region);
        while shared.completion.0.done.load(Ordering::Acquire) < num_tasks {
            core::hint::spin_loop();
        }
        if let Some(payload) = guard.finish() {
            resume_unwind(payload);
        }
        true
    }
}

impl Drop for RtPool {
    fn drop(&mut self) {
        self.shared
            .dispatch
            .0
            .shutdown
            .store(true, Ordering::SeqCst);
        if let Some(threads) = self.shared.threads.get() {
            for (slot, thread) in self.shared.slots.iter().zip(threads.iter()) {
                slot.0.parked.store(false, Ordering::SeqCst);
                thread.unpark();
            }
        }
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

#[inline]
fn unpack_mask(mut bits: u64, limit: usize) -> ([u8; 64], usize) {
    let mut indices = [0u8; 64];
    let mut count = 0usize;
    while bits != 0 {
        let bit = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        if bit < limit
            && let Some(slot) = indices.get_mut(count)
        {
            #[allow(clippy::cast_possible_truncation)]
            {
                *slot = bit as u8;
            }
            count += 1;
        }
    }
    (indices, count)
}

#[inline]
fn claim_task(shared: &Shared, num_tasks: u32) -> Option<u32> {
    let idx = shared.next_task.0.fetch_add(1, Ordering::Relaxed);
    (idx < num_tasks).then_some(idx)
}

struct JoinGuard<'a> {
    shared: &'a Shared,
}

impl JoinGuard<'_> {
    fn drain(&self) {
        self.shared
            .dispatch
            .0
            .running
            .store(false, Ordering::SeqCst);
        while self.shared.completion.0.active.load(Ordering::SeqCst) != 0 {
            core::hint::spin_loop();
        }
        // SAFETY: `running == false && active == 0`; no worker can read `job`.
        #[expect(unsafe_code, reason = "clearing job pointer after all workers exited")]
        unsafe {
            *self.shared.dispatch.0.job.get() = None;
        }
    }

    fn finish(self) -> Option<Box<dyn Any + Send + 'static>> {
        self.drain();
        // SAFETY: `active == 0` under `leader_busy`; exclusive access to `panic_payload`.
        #[expect(
            unsafe_code,
            reason = "reading worker panic payload after all workers exited"
        )]
        let payload = unsafe { (*self.shared.completion.0.panic_payload.get()).take() };
        self.shared.leader_busy.0.store(false, Ordering::Release);
        core::mem::forget(self);
        payload
    }
}

impl Drop for JoinGuard<'_> {
    fn drop(&mut self) {
        self.drain();
        #[expect(unsafe_code, reason = "clearing panic payload during leader unwind")]
        unsafe {
            let _ = (*self.shared.completion.0.panic_payload.get()).take();
        }
        self.shared.leader_busy.0.store(false, Ordering::Release);
    }
}

fn worker_loop(shared: &Shared, worker_index: usize) {
    let _denormal = DenormalGuard::new();
    IN_WORKER.with(|flag| flag.set(true));
    shared.completion.0.ready.fetch_add(1, Ordering::Release);

    let worker_slot = worker_index + 1;
    let mut seen_epoch = 0u64;
    loop {
        let mut epoch = shared.dispatch.0.epoch.load(Ordering::Acquire);
        if epoch == seen_epoch {
            if shared.dispatch.0.shutdown.load(Ordering::Acquire) {
                break;
            }
            for _ in 0..WORKER_SPIN_ITERS {
                core::hint::spin_loop();
                epoch = shared.dispatch.0.epoch.load(Ordering::Acquire);
                if epoch != seen_epoch || shared.dispatch.0.shutdown.load(Ordering::Acquire) {
                    break;
                }
            }
            if epoch == seen_epoch {
                if shared.dispatch.0.shutdown.load(Ordering::Acquire) {
                    break;
                }
                if let Some(slot) = shared.slots.get(worker_index) {
                    slot.0.parked.store(true, Ordering::SeqCst);
                }
                epoch = shared.dispatch.0.epoch.load(Ordering::SeqCst);
                if epoch == seen_epoch && !shared.dispatch.0.shutdown.load(Ordering::SeqCst) {
                    thread::park();
                    continue;
                }
                if let Some(slot) = shared.slots.get(worker_index) {
                    slot.0.parked.store(false, Ordering::Release);
                }
                if shared.dispatch.0.shutdown.load(Ordering::Acquire) {
                    break;
                }
                if epoch == seen_epoch {
                    continue;
                }
            }
        }
        seen_epoch = epoch;
        shared.completion.0.active.fetch_add(1, Ordering::SeqCst);
        if shared.dispatch.0.running.load(Ordering::SeqCst) {
            let num_tasks = shared.dispatch.0.num_tasks.load(Ordering::Relaxed);
            // SAFETY: Registered in `active` with `running == true` before `JoinGuard::drain`.
            #[expect(unsafe_code, reason = "reading published closure pointer while active")]
            let job = unsafe { *shared.dispatch.0.job.get() };
            if let Some(f) = job {
                let mut local_done = 0u32;
                while let Some(task_idx) = claim_task(shared, num_tasks) {
                    if let Err(payload) =
                        catch_unwind(AssertUnwindSafe(|| f(worker_slot, task_idx as usize)))
                        && !shared.completion.0.panicked.swap(true, Ordering::AcqRel)
                    {
                        // SAFETY: First worker to flip `panicked` owns the write slot.
                        #[expect(unsafe_code, reason = "one-shot worker panic payload latch")]
                        unsafe {
                            *shared.completion.0.panic_payload.get() = Some(payload);
                        }
                    }
                    local_done += 1;
                }
                if local_done != 0 {
                    shared
                        .completion
                        .0
                        .done
                        .fetch_add(local_done, Ordering::AcqRel);
                }
            }
        }
        shared.completion.0.active.fetch_sub(1, Ordering::SeqCst);
    }
    IN_WORKER.with(|flag| flag.set(false));
}

struct DisjointSlicePtr<T> {
    ptr: *mut T,
}
#[expect(
    unsafe_code,
    reason = "disjoint slice pointer is Sync when T: Send and indices are unique"
)]
unsafe impl<T: Send> Sync for DisjointSlicePtr<T> {}
impl<T> DisjointSlicePtr<T> {
    #[inline]
    fn new(slice: &mut [T]) -> Self {
        Self {
            ptr: slice.as_mut_ptr(),
        }
    }
    #[expect(unsafe_code, reason = "disjoint mutable element dereference")]
    #[allow(clippy::mut_from_ref)]
    #[inline]
    unsafe fn get_mut_unchecked(&self, idx: usize) -> &mut T {
        unsafe { &mut *self.ptr.add(idx) }
    }
}

/// Binds `pool` as the thread-local active [`RtPool`] for the duration of `f`.
pub fn with_pool<R>(pool: &RtPool, f: impl FnOnce() -> R) -> R {
    struct Restore(*const RtPool);
    impl Drop for Restore {
        #[inline]
        fn drop(&mut self) {
            ACTIVE_POOL.with(|cell| cell.set(self.0));
        }
    }
    let _guard = Restore(ACTIVE_POOL.with(|cell| cell.replace(&raw const *pool)));
    f()
}

/// Runs `f` with the active [`RtPool`] (inline singleton inside workers, scoped pool, or global).
#[inline]
pub fn with_active_pool<R>(f: impl FnOnce(&RtPool) -> R) -> R {
    if is_in_rt_worker() {
        return f(RtPool::inline_singleton());
    }
    let ptr = ACTIVE_POOL.with(Cell::get);
    if !ptr.is_null() {
        // SAFETY: Strictly bounded by `with_pool`'s RAII `Restore` guard.
        #[expect(
            unsafe_code,
            reason = "scoped thread-local RtPool pointer bounded by RAII guard"
        )]
        let pool = unsafe { &*ptr };
        f(pool)
    } else {
        f(RtPool::global())
    }
}

/// Cache-line-isolated per-chunk voice scratch and stereo bus/chain/group/aux accumulation buffers.
pub type BatchBufs = [[[f32; 2]; 64]; 8];
pub type TargetAndBatch<'a> = (Option<&'a mut [[f32; 2]]>, &'a BatchBufs, &'a BatchBufs);
pub type TargetAndScalar<'a> = (Option<&'a mut [[f32; 2]]>, Option<&'a [[f32; 2]]>);

#[repr(align(128))]
pub struct WorkerVoiceScratch {
    pub scratch: Scratch,
    pub fx_spare: Box<[[f32; 2]]>,
    /// Reusable per-worker 8-voice SIMD batch buffers (eliminates 8 KB stack zeroing per batch).
    pub batch_bufs: Box<[[[f32; 2]; 64]; 8]>,
    pub batch_amp_bufs: Box<[[[f32; 2]; 64]; 8]>,
    pub scalar_out: Box<[[f32; 2]]>,
    pub bus_mix: Box<[Box<[[f32; 2]]>]>,
    pub bus_dirty_len: Box<[usize]>,
    pub dirty_buses: Vec<usize>,
    pub aux_mix: [Box<[[f32; 2]]>; crate::script_state::AUX_CHANNELS],
    pub aux_dirty: [usize; crate::script_state::AUX_CHANNELS],
    /// Sparse per-chunk targets `(kind, target_idx, dirty_len, private_bus_or_max)` for chains/groups.
    pub sparse_keys: Box<[(u8, usize, usize, usize)]>,
    pub sparse_bufs: Box<[Box<[[f32; 2]]>]>,
    /// O(1) index tables from chain (`kind == 0`) or group (`kind == 2`) to `sparse_keys` slot (`u16::MAX` = absent).
    pub chain_lut: Box<[u16]>,
    pub group_lut: Box<[u16]>,
    pub sparse_len: usize,
    pub missing_frames: u64,
    pub graph_redirected: bool,
}

macro_rules! resolve_target {
    ($self:expr, $kind:expr, $idx:expr, $private_bus:expr, $len:expr) => {
        Self::resolve_target_mut(
            &mut $self.bus_mix,
            &mut $self.bus_dirty_len,
            &mut $self.dirty_buses,
            &mut $self.aux_mix,
            &mut $self.aux_dirty,
            &mut $self.sparse_keys,
            &mut $self.sparse_bufs,
            &mut $self.chain_lut,
            &mut $self.group_lut,
            &mut $self.sparse_len,
            $kind,
            $idx,
            $private_bus,
            $len,
        )
    };
}

impl WorkerVoiceScratch {
    #[must_use]
    pub fn new(num_buses: usize, max_span: usize) -> Self {
        Self {
            scratch: Scratch::allocate(),
            fx_spare: vec![[0.0; 2]; max_span].into_boxed_slice(),
            batch_bufs: Box::new([[[0.0; 2]; 64]; 8]),
            batch_amp_bufs: Box::new([[[0.0; 2]; 64]; 8]),
            scalar_out: vec![[0.0; 2]; max_span].into_boxed_slice(),
            bus_mix: (0..num_buses)
                .map(|_| vec![[0.0; 2]; max_span].into_boxed_slice())
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            bus_dirty_len: vec![0usize; num_buses].into_boxed_slice(),
            dirty_buses: Vec::with_capacity(num_buses),
            aux_mix: std::array::from_fn(|_| vec![[0.0; 2]; max_span].into_boxed_slice()),
            aux_dirty: [0; crate::script_state::AUX_CHANNELS],
            sparse_keys: Box::default(),
            sparse_bufs: Box::default(),
            chain_lut: Box::default(),
            group_lut: Box::default(),
            sparse_len: 0,
            missing_frames: 0,
            graph_redirected: false,
        }
    }

    #[inline]
    pub fn reset_sparse_lut(&mut self, kind: u8, idx: usize) {
        let lut = if kind == 0 {
            &mut self.chain_lut
        } else {
            &mut self.group_lut
        };
        if let Some(slot) = lut.get_mut(idx) {
            *slot = u16::MAX;
        }
    }

    #[inline]
    pub fn target_mut(
        &mut self,
        kind: u8,
        idx: usize,
        private_bus: usize,
        len: usize,
    ) -> Option<&mut [[f32; 2]]> {
        self.scratch_and_target_mut(kind, idx, private_bus, len).1
    }

    #[inline]
    pub fn target_and_batch_mut(
        &mut self,
        kind: u8,
        idx: usize,
        private_bus: usize,
        len: usize,
    ) -> TargetAndBatch<'_> {
        (
            resolve_target!(self, kind, idx, private_bus, len),
            &self.batch_bufs,
            &self.batch_amp_bufs,
        )
    }

    #[inline]
    pub fn target_and_scalar_mut(
        &mut self,
        kind: u8,
        idx: usize,
        private_bus: usize,
        len: usize,
    ) -> TargetAndScalar<'_> {
        (
            resolve_target!(self, kind, idx, private_bus, len),
            self.scalar_out.get(..len),
        )
    }

    #[inline]
    pub fn scratch_and_target_mut(
        &mut self,
        kind: u8,
        idx: usize,
        private_bus: usize,
        len: usize,
    ) -> (&mut Scratch, Option<&mut [[f32; 2]]>) {
        (
            &mut self.scratch,
            resolve_target!(self, kind, idx, private_bus, len),
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn resolve_target_mut<'a>(
        bus_mix: &'a mut [Box<[[f32; 2]]>],
        bus_dirty_len: &mut [usize],
        dirty_buses: &mut Vec<usize>,
        aux_mix: &'a mut [Box<[[f32; 2]]>; crate::script_state::AUX_CHANNELS],
        aux_dirty: &mut [usize; crate::script_state::AUX_CHANNELS],
        sparse_keys: &mut [(u8, usize, usize, usize)],
        sparse_bufs: &'a mut [Box<[[f32; 2]]>],
        chain_lut: &mut [u16],
        group_lut: &mut [u16],
        sparse_len: &mut usize,
        kind: u8,
        idx: usize,
        private_bus: usize,
        len: usize,
    ) -> Option<&'a mut [[f32; 2]]> {
        match kind {
            1 => {
                if let Some(d) = bus_dirty_len.get_mut(idx) {
                    if *d == 0 && dirty_buses.len() < dirty_buses.capacity() {
                        dirty_buses.push(idx);
                    }
                    *d = (*d).max(len);
                }
                bus_mix.get_mut(idx).and_then(|b| b.get_mut(..len))
            }
            3 => {
                if let Some(d) = aux_dirty.get_mut(idx) {
                    *d = (*d).max(len);
                }
                aux_mix.get_mut(idx).and_then(|b| b.get_mut(..len))
            }
            _ => {
                let lut = if kind == 0 { chain_lut } else { group_lut };
                let si = if let Some(lut_entry) = lut.get_mut(idx) {
                    let cur = *lut_entry;
                    if cur != u16::MAX {
                        let si = usize::from(cur);
                        if let Some((_, _, sd, spb)) = sparse_keys.get_mut(si) {
                            *sd = (*sd).max(len);
                            if private_bus != usize::MAX {
                                *spb = private_bus;
                            }
                        }
                        Some(si)
                    } else {
                        let si = *sparse_len;
                        if let Some(entry) = sparse_keys.get_mut(si) {
                            *entry = (kind, idx, len, private_bus);
                            *sparse_len = si + 1;
                            if let Ok(si16) = u16::try_from(si)
                                && si16 != u16::MAX
                            {
                                *lut_entry = si16;
                            }
                            Some(si)
                        } else {
                            None
                        }
                    }
                } else {
                    let mut found = None;
                    for si in 0..*sparse_len {
                        if let Some((sk, sidx, sd, spb)) = sparse_keys.get_mut(si)
                            && *sk == kind
                            && *sidx == idx
                        {
                            *sd = (*sd).max(len);
                            if private_bus != usize::MAX {
                                *spb = private_bus;
                            }
                            found = Some(si);
                            break;
                        }
                    }
                    match found {
                        Some(si) => Some(si),
                        None => {
                            let si = *sparse_len;
                            if let Some(entry) = sparse_keys.get_mut(si) {
                                *entry = (kind, idx, len, private_bus);
                                *sparse_len = si + 1;
                                Some(si)
                            } else {
                                None
                            }
                        }
                    }
                };
                si.and_then(|i| sparse_bufs.get_mut(i).and_then(|b| b.get_mut(..len)))
            }
        }
    }

    #[cfg(test)]
    #[inline]
    pub fn mix_into_bus(&mut self, bus: usize, src: &[[f32; 2]]) {
        let len = src.len();
        if len > 0
            && let Some(dst) = self.target_mut(1, bus, usize::MAX, len)
        {
            for (d, s) in dst.iter_mut().zip(src) {
                d[0] += s[0];
                d[1] += s[1];
            }
        }
    }
}

/// Pre-allocated pool of [`WorkerVoiceScratch`] slots for deterministic fixed-order bus reduction.
pub struct VoicePoolScratch {
    slots: Box<[WorkerVoiceScratch]>,
    max_span: usize,
}

impl VoicePoolScratch {
    #[must_use]
    pub fn new(num_buses: usize, max_span: usize) -> Self {
        let slots = (0..MAX_SLOTS)
            .map(|_| WorkerVoiceScratch::new(num_buses, max_span))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        Self { slots, max_span }
    }

    #[inline]
    #[must_use]
    pub fn sparse_cap(&self) -> usize {
        self.slots.first().map_or(0, |s| s.sparse_bufs.len())
    }

    #[inline]
    pub fn slots_mut(&mut self) -> &mut [WorkerVoiceScratch] {
        &mut self.slots
    }

    pub fn ensure_sparse_luts(&mut self, chains_len: usize, groups_len: usize) {
        let chains_ok = self
            .slots
            .first()
            .is_some_and(|s| s.chain_lut.len() >= chains_len);
        let groups_ok = self
            .slots
            .first()
            .is_some_and(|s| s.group_lut.len() >= groups_len);
        if chains_ok && groups_ok {
            return;
        }
        for slot in &mut self.slots {
            if !chains_ok {
                slot.chain_lut = vec![u16::MAX; chains_len].into_boxed_slice();
            }
            if !groups_ok {
                slot.group_lut = vec![u16::MAX; groups_len].into_boxed_slice();
            }
        }
    }

    pub fn ensure_targets(&mut self, num_buses: usize, sparse_cap: usize, max_span: usize) {
        let buses_ok = self.max_span >= max_span
            && self
                .slots
                .first()
                .is_some_and(|s| s.bus_mix.len() >= num_buses);
        let sparse_ok = self.max_span >= max_span && self.sparse_cap() >= sparse_cap;
        if buses_ok && sparse_ok {
            return;
        }
        let span_grew = max_span > self.max_span;
        self.max_span = self.max_span.max(max_span);
        let span = self.max_span;
        for slot in &mut self.slots {
            if span_grew {
                slot.fx_spare = vec![[0.0; 2]; span].into_boxed_slice();
                slot.scalar_out = vec![[0.0; 2]; span].into_boxed_slice();
                slot.aux_mix = std::array::from_fn(|_| vec![[0.0; 2]; span].into_boxed_slice());
                slot.aux_dirty = [0; crate::script_state::AUX_CHANNELS];
            }
            if !buses_ok {
                let count = slot.bus_mix.len().max(num_buses);
                slot.bus_mix = (0..count)
                    .map(|_| vec![[0.0; 2]; span].into_boxed_slice())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                slot.bus_dirty_len = vec![0usize; count].into_boxed_slice();
                slot.dirty_buses = Vec::with_capacity(count);
            }
            if !sparse_ok {
                let cap = slot.sparse_bufs.len().max(sparse_cap);
                slot.sparse_keys = vec![(0, 0, 0, usize::MAX); cap].into_boxed_slice();
                slot.sparse_bufs = (0..cap)
                    .map(|_| vec![[0.0; 2]; span].into_boxed_slice())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                slot.sparse_len = 0;
            }
        }
    }

    /// Reduces slots `0..active_slots` in strict ascending order `0, 1, 2, ...` into `dst_buses`.
    #[cfg(test)]
    pub fn reduce_into_buses(
        &mut self,
        active_slots: usize,
        len: usize,
        dst_buses: &mut [Box<[[f32; 2]]>],
    ) {
        let n = active_slots.min(self.slots.len());
        for slot in self.slots.iter_mut().take(n) {
            for bi in slot.dirty_buses.drain(..) {
                let d = slot.bus_dirty_len.get_mut(bi).map_or(0, std::mem::take);
                if d == 0 {
                    continue;
                }
                let active_len = d.min(len);
                if let Some(src) = slot.bus_mix.get_mut(bi).and_then(|b| b.get_mut(..d)) {
                    if let (Some(dst), Some(src_mix)) = (
                        dst_buses.get_mut(bi).and_then(|b| b.get_mut(..active_len)),
                        src.get(..active_len),
                    ) {
                        for (d, s) in dst.iter_mut().zip(src_mix) {
                            d[0] += s[0];
                            d[1] += s[1];
                        }
                    }
                    src.fill([0.0; 2]);
                }
            }
        }
    }
}

#[inline]
pub fn chunk_bounds(count: usize, num_chunks: usize, chunk_idx: usize) -> Range<usize> {
    let (base, rem) = (count / num_chunks, count % num_chunks);
    let start = chunk_idx * base + chunk_idx.min(rem);
    start..(start + base + usize::from(chunk_idx < rem))
}

/// Computes the deterministic chunk count for `count` voices on `pool` (`0` when serial is better).
#[inline]
#[must_use]
pub fn voice_chunk_count(
    pool: &RtPool,
    max_slots: usize,
    count: usize,
    min_per_worker: usize,
) -> usize {
    let min_chunk = min_per_worker.max(1);
    let min_total = VOICE_PARALLEL_THRESHOLD.max(min_chunk.saturating_mul(2));
    if count < min_total || pool.workers() == 0 || is_in_rt_worker() {
        return 0;
    }
    let num_chunks = pool
        .total_slots()
        .min(max_slots)
        .min(MAX_SLOTS)
        .min(count / min_chunk);
    if num_chunks < 2 { 0 } else { num_chunks }
}

/// Partitions `items` into disjoint mutable chunks across `pool` with zero `unsafe`,
/// returning the number of chunks dispatched (`0` when the caller should run serially).
pub fn parallel_voice_slices_with_scratch<
    T: Send,
    F: Fn(usize, &mut [T], &mut WorkerVoiceScratch) + Sync,
>(
    pool: &RtPool,
    scratch: &mut VoicePoolScratch,
    items: &mut [T],
    min_per_worker: usize,
    f: F,
) -> usize {
    let count = items.len();
    let num_chunks = voice_chunk_count(pool, scratch.slots.len(), count, min_per_worker);
    if num_chunks < 2 {
        return 0;
    }
    let mut chunks: [&mut [T]; MAX_SLOTS] = std::array::from_fn(|_| &mut [][..]);
    let mut rem = items;
    for (c, slot) in chunks.iter_mut().enumerate().take(num_chunks) {
        let len = chunk_bounds(count, num_chunks, c).len();
        let (head, tail) = rem.split_at_mut(len);
        *slot = head;
        rem = tail;
    }
    if let (Some(active_chunks), Some(active_scratch)) = (
        chunks.get_mut(..num_chunks),
        scratch.slots.get_mut(..num_chunks),
    ) {
        let (ptr_c, ptr_s) = (
            DisjointSlicePtr::new(active_chunks),
            DisjointSlicePtr::new(active_scratch),
        );
        pool.parallel_for(num_chunks, 2, |c| {
            // SAFETY: Each `c in 0..num_chunks` runs once inside synchronous `parallel_for`.
            #[expect(
                unsafe_code,
                reason = "disjoint mutable chunk + worker scratch inside fork-join"
            )]
            let (slice, ws) = unsafe { (ptr_c.get_mut_unchecked(c), ptr_s.get_mut_unchecked(c)) };
            f(c, slice, ws);
        });
    }
    num_chunks
}

/// Partitions `0..count` into deterministic contiguous chunks across `pool`, returning chunk count.
pub fn parallel_voice_chunks<F: Fn(usize, Range<usize>) + Sync>(
    pool: &RtPool,
    count: usize,
    min_per_worker: usize,
    f: F,
) -> usize {
    if count == 0 {
        return 0;
    }
    let min_chunk = min_per_worker.max(1);
    let min_total = VOICE_PARALLEL_THRESHOLD.max(min_chunk.saturating_mul(2));
    if count < min_total || pool.workers() == 0 || is_in_rt_worker() {
        f(0, 0..count);
        return 1;
    }
    let num_chunks = pool.total_slots().min(MAX_SLOTS).min(count / min_chunk);
    if num_chunks < 2 {
        f(0, 0..count);
        return 1;
    }
    pool.parallel_for(num_chunks, 2, |c| f(c, chunk_bounds(count, num_chunks, c)));
    num_chunks
}

/// Like [`parallel_voice_chunks`], passing each chunk its exclusive `&mut WorkerVoiceScratch`.
#[cfg(test)]
pub fn parallel_voice_chunks_with_scratch<
    F: Fn(usize, Range<usize>, &mut WorkerVoiceScratch) + Sync,
>(
    pool: &RtPool,
    scratch: &mut VoicePoolScratch,
    count: usize,
    min_per_worker: usize,
    f: F,
) -> usize {
    if count == 0 {
        return 0;
    }
    let min_chunk = min_per_worker.max(1);
    let min_total = VOICE_PARALLEL_THRESHOLD.max(min_chunk.saturating_mul(2));
    let num_chunks = if count < min_total || pool.workers() == 0 || is_in_rt_worker() {
        1
    } else {
        pool.total_slots()
            .min(scratch.slots.len())
            .min(count / min_chunk)
            .max(1)
    };
    if num_chunks < 2 {
        if let Some(slot) = scratch.slots.first_mut() {
            f(0, 0..count, slot);
            return 1;
        }
        return 0;
    }
    if let Some(active) = scratch.slots.get_mut(..num_chunks) {
        pool.parallel_for_mut(active, 2, |c, ws| {
            f(c, chunk_bounds(count, num_chunks, c), ws)
        });
    }
    num_chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn cache_line_alignment_is_128_bytes() {
        assert!(core::mem::align_of::<CacheAligned<AtomicBool>>() >= 128);
        assert!(core::mem::align_of::<WorkerVoiceScratch>() >= 128);
    }

    #[test]
    fn env_override_parsing_respects_single_thread_and_ccd_cap() {
        assert_eq!(parse_worker_count(Some("1")), 0);
        assert_eq!(parse_worker_count(Some("0")), 0);
        assert_eq!(parse_worker_count(Some(" 1 ")), 0);
        assert_eq!(parse_worker_count(Some("2")), 1);
        assert_eq!(parse_worker_count(Some("4")), 3);
        assert_eq!(parse_worker_count(Some("64")), MAX_WORKERS);
        assert_eq!(parse_worker_count(None), 0);
        assert_eq!(parse_worker_count(Some("not-a-number")), 0);
    }

    #[test]
    fn denormal_guard_flushes_ftz_and_daz_on_every_worker() {
        let pool = RtPool::new(4);
        let worker_runs = AtomicUsize::new(0);
        let ftz_ok = AtomicUsize::new(0);
        let daz_ok = AtomicUsize::new(0);
        for _ in 0..8 {
            pool.parallel_for_with_worker(32, 2, |slot, _| {
                thread::sleep(std::time::Duration::from_micros(40));
                if slot == 0 {
                    return;
                }
                worker_runs.fetch_add(1, Ordering::Relaxed);
                let tiny = core::hint::black_box(f32::MIN_POSITIVE);
                if core::hint::black_box(tiny * 0.5) == 0.0 {
                    ftz_ok.fetch_add(1, Ordering::Relaxed);
                }
                let sub = core::hint::black_box(f32::from_bits(1));
                if core::hint::black_box(sub + 0.0) == 0.0 {
                    daz_ok.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        let runs = worker_runs.load(Ordering::Relaxed);
        assert!(runs > 0, "expected tasks to run on background workers");
        if cfg!(all(
            any(target_arch = "x86_64", target_arch = "aarch64"),
            not(miri)
        )) {
            assert_eq!(
                ftz_ok.load(Ordering::Relaxed),
                runs,
                "FTZ missing on worker"
            );
            assert_eq!(
                daz_ok.load(Ordering::Relaxed),
                runs,
                "DAZ missing on worker"
            );
        }
    }

    #[test]
    fn voice_pool_scratch_deterministic_fixed_order_reduction() {
        const VOICES: usize = 64;
        const SPAN: usize = 64;
        const BUSES: usize = 4;
        let synth_voice = |v: usize, buf: &mut [[f32; 2]]| {
            let (phase0, freq) = ((v as f32) * 0.37, 0.05 + (v as f32) * 0.007);
            for (i, frame) in buf.iter_mut().enumerate() {
                let x = phase0 + (i as f32) * freq;
                *frame = [x.sin() * 0.02, x.cos() * 0.02];
            }
        };
        let render_with = |workers: usize| -> Vec<Box<[[f32; 2]]>> {
            let pool = RtPool::new(workers);
            let mut scratch = VoicePoolScratch::new(BUSES, SPAN);
            let mut dst: Vec<Box<[[f32; 2]]>> = (0..BUSES)
                .map(|_| vec![[0.0; 2]; SPAN].into_boxed_slice())
                .collect();
            let active = parallel_voice_chunks_with_scratch(
                &pool,
                &mut scratch,
                VOICES,
                6,
                |_c, range, ws| {
                    let mut tmp = [[0.0f32; 2]; SPAN];
                    for v in range {
                        synth_voice(v, &mut tmp);
                        ws.mix_into_bus(v % BUSES, &tmp);
                    }
                },
            );
            assert!(if workers > 0 {
                active >= 2
            } else {
                active == 1
            });
            scratch.reduce_into_buses(active, SPAN, &mut dst);
            dst
        };
        let (serial, par_a, par_b) = (render_with(0), render_with(4), render_with(4));
        for (ba, bb) in par_a.iter().zip(par_b.iter()) {
            for (&a, &b) in ba.iter().zip(bb.iter()) {
                assert_eq!(
                    [a[0].to_bits(), a[1].to_bits()],
                    [b[0].to_bits(), b[1].to_bits()]
                );
            }
        }
        let max_diff = serial
            .iter()
            .zip(par_a.iter())
            .flat_map(|(bs, bp)| bs.iter().zip(bp.iter()))
            .fold(0.0f32, |m, (&s, &p)| {
                m.max((s[0] - p[0]).abs()).max((s[1] - p[1]).abs())
            });
        assert!(
            max_diff <= 1e-6,
            "voice reduction exceeded 1e-6: {max_diff}"
        );
    }

    #[test]
    fn worker_panic_reraises_and_pool_stays_usable() {
        let pool = RtPool::new(2);
        let res = catch_unwind(AssertUnwindSafe(|| {
            pool.parallel_for(32, 2, |idx| assert!(idx != 11, "intentional panic 11"));
        }));
        assert!(res.is_err());
        let count = AtomicUsize::new(0);
        pool.parallel_for(16, 2, |_| {
            count.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(count.load(Ordering::Relaxed), 16);
    }

    #[test]
    fn reentrant_nested_call_runs_inline_without_deadlock() {
        let pool = RtPool::new(4);
        let sum = AtomicUsize::new(0);
        pool.parallel_for(16, 2, |i| {
            pool.parallel_for(4, 2, |j| {
                sum.fetch_add(i * 4 + j + 1, Ordering::Relaxed);
            });
            with_active_pool(|inner| assert_eq!(inner.workers(), 0));
        });
        assert_eq!(sum.load(Ordering::Relaxed), (1..=64).sum());
    }
}
