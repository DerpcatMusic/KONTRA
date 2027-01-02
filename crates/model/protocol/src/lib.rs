//! The three channels between the audio thread and the rest of the process
//! (07-APP.md §2): commands in, publications out, retirements out. Each is
//! lock-free and never blocks the audio side.
//!
//! The payloads are the host's: a command carries a built engine, which is
//! an engine type this crate must not see (01-LAYOUT.md §2). What the UI
//! reads is defined here: [`Meters`] and [`Stats`], published through
//! [`MeterCells`] and [`StatCells`].

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crossbeam_queue::ArrayQueue;

pub mod edit;
mod loading;
pub mod mixer;
pub use loading::{LoadProgress, LoadSnapshot, LoadStage};

/// A fixed-capacity queue from one thread to another: commands into the
/// audio thread, retirements out of it. Nothing is dropped silently: a full
/// ring hands the value back.
pub struct Ring<T>(ArrayQueue<T>);

impl<T> Ring<T> {
    /// A ring holding up to `capacity` values (at least one).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self(ArrayQueue::new(capacity.max(1)))
    }

    /// Queues `value`, or gives it back when the ring is full so the sender
    /// can retry later.
    ///
    /// # Errors
    /// The value itself, when the ring is full.
    pub fn send(&self, value: T) -> Result<(), T> {
        self.0.push(value)
    }

    /// The oldest value queued.
    pub fn recv(&self) -> Option<T> {
        self.0.pop()
    }

    /// Whether a send would fail now; the audio side checks this before it
    /// takes on something it must retire.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.0.is_full()
    }

    /// How many sends would succeed now.
    #[must_use]
    pub fn room(&self) -> usize {
        self.0.capacity() - self.0.len()
    }
}

/// Parts a rack holds at most; publications carry one entry each.
pub const MAX_PARTS: usize = 64;

/// IR buses a part's meters can read: bus 0 (Main) plus Kontakt's 16
/// instrument buses, in the `Scope::Bus` index space.
pub const BUSES: usize = 17;

/// Stereo mixer channels in the rack console (`Ch 1`..`Ch 16`).
pub const MIXER_CHANNELS: usize = 16;

/// Peak levels since the last publication, 0..1 (above 1 clips): the
/// master's, each mixer channel's, each part's output's and each part's instrument buses'.
#[derive(Clone, Debug, PartialEq)]
pub struct Meters {
    pub master: [f32; 2],
    pub channels: [[f32; 2]; MIXER_CHANNELS],
    pub parts: [[f32; 2]; MAX_PARTS],
    /// Heap-allocated per-part bus peaks (`len == MAX_PARTS`) to keep stack frames small.
    pub buses: Box<[[[f32; 2]; BUSES]]>,
    /// Per-part 128-key bitmask of currently held MIDI notes (zero allocation).
    pub active_notes: [u128; MAX_PARTS],
    /// Per-part latest MIDI CC4 (foot/hi-hat pedal) value (`0..=127`).
    pub cc4: [u8; MAX_PARTS],
}

impl Default for Meters {
    fn default() -> Self {
        Self {
            master: [0.0; 2],
            channels: [[0.0; 2]; MIXER_CHANNELS],
            parts: [[0.0; 2]; MAX_PARTS],
            buses: vec![[[0.0; 2]; BUSES]; MAX_PARTS].into_boxed_slice(),
            active_notes: [0; MAX_PARTS],
            cc4: [0; MAX_PARTS],
        }
    }
}

impl Meters {
    /// Resets all peak levels and MIDI state in place without allocating (RT-safe).
    pub fn clear(&mut self) {
        self.master = [0.0; 2];
        self.channels.fill([0.0; 2]);
        self.parts.fill([0.0; 2]);
        for part_buses in &mut *self.buses {
            part_buses.fill([0.0; 2]);
        }
        self.active_notes.fill(0);
        self.cc4.fill(0);
    }
}

/// Number of profiled audio-thread pipeline stages.
pub const PERF_STAGES: usize = 7;

/// Rolling elapsed-audio history depth (60 one-second buckets = 1 minute).
pub const PERF_HISTORY_LEN: usize = 60;

/// Duration of each elapsed-audio history bucket in seconds.
pub const PERF_BUCKET_SECS: f64 = 1.0;

/// Sample-to-sample jump threshold (`|Δs| > 0.35`) flagged as a click/discontinuity.
pub const CLICK_THRESHOLD: f32 = 0.35;

/// The 7 named real-time audio pipeline stages.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PerfStage {
    ScriptEvents = 0,
    ModControl = 1,
    VoiceRender = 2,
    VoiceFxFilters = 3,
    GroupsChains = 4,
    BusMasterFx = 5,
    HostMixOutput = 6,
}

impl PerfStage {
    pub const ALL: [Self; PERF_STAGES] = [
        Self::ScriptEvents,
        Self::ModControl,
        Self::VoiceRender,
        Self::VoiceFxFilters,
        Self::GroupsChains,
        Self::BusMasterFx,
        Self::HostMixOutput,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ScriptEvents => "Script & Events",
            Self::ModControl => "Mod & Control",
            Self::VoiceRender => "Voice Render",
            Self::VoiceFxFilters => "Voice FX/Filters",
            Self::GroupsChains => "Groups & Chains",
            Self::BusMasterFx => "Bus & Master FX",
            Self::HostMixOutput => "Host Mix & Output",
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Per-stage CPU timing summary (EMA average µs, peak µs, % of block budget).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StageProfile {
    pub avg_us: f32,
    pub peak_us: f32,
    pub budget_pct: f32,
}

/// One elapsed-audio second of CPU history, preserving both average duty cycle and peak spike.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PerfHistoryBucket {
    /// Time-weighted average CPU % across all blocks in this elapsed-audio second.
    pub avg_cpu_pct: f32,
    /// Maximum single-block CPU % observed in this elapsed-audio second.
    pub peak_cpu_pct: f32,
    /// Number of over-budget (`> 100%`) blocks observed in this second.
    pub xruns: u16,
    /// Elapsed audio duration accumulated in this bucket, in milliseconds (`0..=1000`).
    pub elapsed_ms: u16,
}

impl PerfHistoryBucket {
    pub const EMPTY: Self = Self {
        avg_cpu_pct: 0.0,
        peak_cpu_pct: 0.0,
        xruns: 0,
        elapsed_ms: 0,
    };

    #[inline]
    const fn pack_meta(self) -> u32 {
        (self.xruns as u32) << 16 | (self.elapsed_ms as u32)
    }

    #[inline]
    const fn unpack_meta(bits: u32) -> (u16, u16) {
        ((bits >> 16) as u16, (bits & 0xffff) as u16)
    }
}

/// Zero-allocation snapshot of audio-thread CPU profiler and click diagnostics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerfSnapshot {
    pub stages: [StageProfile; PERF_STAGES],
    pub total_avg_us: f32,
    pub total_peak_us: f32,
    /// Responsive time-smoothed audio CPU load (% of block budget).
    pub total_cpu_pct: f32,
    /// Most recent audio block's instantaneous CPU load (% of block budget).
    pub instant_cpu_pct: f32,
    /// Responsive short-window peak-hold CPU load (% of block budget; holds ~1.5 s then decays).
    pub recent_peak_cpu_pct: f32,
    /// Session all-time maximum single-block CPU load (% of block budget).
    pub peak_cpu_pct: f32,
    pub budget_us: f32,
    /// Rolling elapsed-audio 1-second buckets (`history_head` is the next-write slot;
    /// when `history_len > 0`, the newest slot is the active/latest second bucket).
    pub history: [PerfHistoryBucket; PERF_HISTORY_LEN],
    pub history_head: u8,
    pub history_len: u8,
    pub voices: u32,
    pub xrun_count: u64,
    pub click_count: u64,
    pub max_delta: f32,
    pub blocks: u64,
}

impl Default for PerfSnapshot {
    fn default() -> Self {
        Self {
            stages: [StageProfile::default(); PERF_STAGES],
            total_avg_us: 0.0,
            total_peak_us: 0.0,
            total_cpu_pct: 0.0,
            instant_cpu_pct: 0.0,
            recent_peak_cpu_pct: 0.0,
            peak_cpu_pct: 0.0,
            budget_us: 0.0,
            history: [PerfHistoryBucket::EMPTY; PERF_HISTORY_LEN],
            history_head: 0,
            history_len: 0,
            voices: 0,
            xrun_count: 0,
            click_count: 0,
            max_delta: 0.0,
            blocks: 0,
        }
    }
}

impl PerfSnapshot {
    /// Returns the `i`-th oldest elapsed-audio 1-second history bucket (`0 <= i < history_len`).
    #[must_use]
    pub fn history_bucket_at(&self, i: usize) -> PerfHistoryBucket {
        let len = usize::from(self.history_len).min(PERF_HISTORY_LEN);
        if i >= len || len == 0 {
            return PerfHistoryBucket::EMPTY;
        }
        let head = usize::from(self.history_head) % PERF_HISTORY_LEN;
        let start = (head + PERF_HISTORY_LEN - len) % PERF_HISTORY_LEN;
        self.history
            .get((start + i) % PERF_HISTORY_LEN)
            .copied()
            .unwrap_or(PerfHistoryBucket::EMPTY)
    }

    /// Returns the `i`-th oldest history bucket's average CPU % (`0 <= i < history_len`).
    #[must_use]
    pub fn history_cpu_at(&self, i: usize) -> f32 {
        self.history_bucket_at(i).avg_cpu_pct
    }

    /// Returns the `i`-th oldest history bucket's preserved peak CPU % (`0 <= i < history_len`).
    #[must_use]
    pub fn history_peak_at(&self, i: usize) -> f32 {
        self.history_bucket_at(i).peak_cpu_pct
    }

    /// Returns the highest CPU % (avg or peak) observed across all retained history buckets.
    #[must_use]
    pub fn history_window_max_pct(&self) -> f32 {
        let len = usize::from(self.history_len).min(PERF_HISTORY_LEN);
        let mut max_pct = 0.0_f32;
        for i in 0..len {
            let b = self.history_bucket_at(i);
            if b.avg_cpu_pct.is_finite() {
                max_pct = max_pct.max(b.avg_cpu_pct);
            }
            if b.peak_cpu_pct.is_finite() {
                max_pct = max_pct.max(b.peak_cpu_pct);
            }
        }
        max_pct
    }

    /// Returns the total over-budget blocks observed across the retained history window.
    #[must_use]
    pub fn history_window_xruns(&self) -> u64 {
        let len = usize::from(self.history_len).min(PERF_HISTORY_LEN);
        let mut total = 0_u64;
        for i in 0..len {
            total = total.saturating_add(u64::from(self.history_bucket_at(i).xruns));
        }
        total
    }

    /// Total elapsed audio duration covered by the retained history buckets, in seconds.
    #[must_use]
    pub fn history_elapsed_secs(&self) -> f32 {
        let len = usize::from(self.history_len).min(PERF_HISTORY_LEN);
        let mut ms = 0_u32;
        for i in 0..len {
            ms = ms.saturating_add(u32::from(self.history_bucket_at(i).elapsed_ms));
        }
        ms as f32 * 1e-3
    }

    /// Whether the live CPU meter is currently at or above the 100% real-time block budget.
    #[must_use]
    pub const fn is_overloaded(&self) -> bool {
        self.total_cpu_pct >= 100.0
            || self.recent_peak_cpu_pct >= 100.0
            || self.instant_cpu_pct >= 100.0
    }
}

/// Zero-allocation audio-thread profiler and discontinuity scanner.
#[derive(Clone, Copy, Debug)]
pub struct PerfCollector {
    prev_out: [f32; 2],
    has_prev: bool,
    /// Elapsed audio seconds accumulated in the active 1-second bucket.
    bucket_audio_s: f64,
    /// Fractional boundary phase carried across 1-second bucket edges to prevent drift.
    bucket_phase_s: f64,
    /// Audio-thread busy nanoseconds accumulated in the active 1-second bucket.
    bucket_busy_ns: f64,
    /// Audio-thread budget nanoseconds accumulated in the active 1-second bucket.
    bucket_span_ns: f64,
    /// Maximum single-block CPU % observed in the active 1-second bucket.
    bucket_peak_pct: f32,
    /// Count of over-budget blocks observed in the active 1-second bucket.
    bucket_xruns: u16,
    /// True once the active 1-second bucket has crossed its boundary; the next block opens a fresh slot.
    bucket_closed: bool,
    /// Remaining elapsed audio seconds to hold `recent_peak_cpu_pct` before decaying.
    recent_peak_hold_s: f32,
    snapshot: PerfSnapshot,
}

impl Default for PerfCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl PerfCollector {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            prev_out: [0.0; 2],
            has_prev: false,
            bucket_audio_s: 0.0,
            bucket_phase_s: 0.0,
            bucket_busy_ns: 0.0,
            bucket_span_ns: 0.0,
            bucket_peak_pct: 0.0,
            bucket_xruns: 0,
            bucket_closed: false,
            recent_peak_hold_s: 0.0,
            snapshot: PerfSnapshot {
                stages: [StageProfile {
                    avg_us: 0.0,
                    peak_us: 0.0,
                    budget_pct: 0.0,
                }; PERF_STAGES],
                total_avg_us: 0.0,
                total_peak_us: 0.0,
                total_cpu_pct: 0.0,
                instant_cpu_pct: 0.0,
                recent_peak_cpu_pct: 0.0,
                peak_cpu_pct: 0.0,
                budget_us: 0.0,
                history: [PerfHistoryBucket::EMPTY; PERF_HISTORY_LEN],
                history_head: 0,
                history_len: 0,
                voices: 0,
                xrun_count: 0,
                click_count: 0,
                max_delta: 0.0,
                blocks: 0,
            },
        }
    }

    /// Scans stereo output `buf` for sample-to-sample jumps `|Δs| > CLICK_THRESHOLD`.
    pub fn scan_clicks(&mut self, buf: &[[f32; 2]]) -> u64 {
        let mut clicks = 0u64;
        let mut prev = self.prev_out;
        let mut has_prev = self.has_prev;
        let mut max_delta = self.snapshot.max_delta;
        for &[l, r] in buf {
            if has_prev {
                let dl = (l - prev[0]).abs();
                let dr = (r - prev[1]).abs();
                let d = dl.max(dr);
                if d.is_finite() {
                    if d > max_delta {
                        max_delta = d;
                    }
                    if dl > CLICK_THRESHOLD || dr > CLICK_THRESHOLD {
                        clicks += 1;
                    }
                }
            } else {
                has_prev = true;
            }
            prev = [l, r];
        }
        self.prev_out = prev;
        self.has_prev = has_prev;
        self.snapshot.max_delta = max_delta;
        self.snapshot.click_count = self.snapshot.click_count.saturating_add(clicks);
        clicks
    }

    fn open_history_bucket(&mut self) {
        self.bucket_audio_s = 0.0;
        self.bucket_busy_ns = 0.0;
        self.bucket_span_ns = 0.0;
        self.bucket_peak_pct = 0.0;
        self.bucket_xruns = 0;
        self.bucket_closed = false;

        let idx = usize::from(self.snapshot.history_head) % PERF_HISTORY_LEN;
        if let Some(slot) = self.snapshot.history.get_mut(idx) {
            *slot = PerfHistoryBucket::EMPTY;
        }
        self.snapshot.history_head = ((idx + 1) % PERF_HISTORY_LEN) as u8;
        if usize::from(self.snapshot.history_len) < PERF_HISTORY_LEN {
            self.snapshot.history_len += 1;
        }
    }

    /// Records one audio block's stage durations (ns) and total duration (ns).
    ///
    /// Uses elapsed audio time (`frames / rate`) for smoothing, peak-hold decay, and
    /// 1-second history bucketing — zero allocations, zero locks, zero extra clock calls.
    pub fn record_block(
        &mut self,
        stage_ns: [u64; PERF_STAGES],
        total_ns: u64,
        frames: usize,
        rate: f64,
        voices: u32,
    ) {
        /// Responsive ~200 ms time constant for live CPU meter & stage averages.
        const CPU_EMA_TAU_S: f64 = 0.20;
        /// Hold duration for responsive recent peak indicator before smooth decay.
        const PEAK_HOLD_SECS: f32 = 1.5;
        /// Decay time constant for responsive recent peak indicator after hold expires.
        const PEAK_DECAY_TAU_S: f32 = 0.45;
        /// 1 ns tolerance so exact divisors (e.g. 375 × 128 / 48_000) close cleanly on the boundary.
        const BUCKET_EPS_S: f64 = 1e-9;

        let valid_time = frames > 0 && rate.is_finite() && rate > 0.0;
        let dt_s = if valid_time {
            frames as f64 / rate
        } else {
            0.0
        };
        let block_span_ns = dt_s * 1_000_000_000.0;
        let budget_us = if valid_time {
            (dt_s * 1_000_000.0) as f32
        } else {
            0.0
        };
        let inv_pct = if budget_us > 0.0 {
            100.0 / budget_us
        } else {
            0.0
        };
        let alpha = if valid_time {
            (dt_s / (CPU_EMA_TAU_S + dt_s)) as f32
        } else {
            0.125
        };
        let first = self.snapshot.blocks == 0;

        for (stage, &ns) in self.snapshot.stages.iter_mut().zip(&stage_ns) {
            let us = ns as f32 * 1e-3;
            let pct = us * inv_pct;
            stage.avg_us = if first {
                us
            } else {
                stage.avg_us + alpha * (us - stage.avg_us)
            };
            if us > stage.peak_us {
                stage.peak_us = us;
            }
            stage.budget_pct = if first {
                pct
            } else {
                stage.budget_pct + alpha * (pct - stage.budget_pct)
            };
        }

        let total_us = total_ns as f32 * 1e-3;
        self.snapshot.total_avg_us = if first {
            total_us
        } else {
            self.snapshot.total_avg_us + alpha * (total_us - self.snapshot.total_avg_us)
        };
        if total_us > self.snapshot.total_peak_us {
            self.snapshot.total_peak_us = total_us;
        }
        self.snapshot.budget_us = budget_us;

        let raw_cpu_pct = if block_span_ns > 0.0 {
            (total_ns as f64 * 100.0 / block_span_ns) as f32
        } else {
            0.0
        };
        let block_cpu_pct = if raw_cpu_pct.is_finite() {
            raw_cpu_pct.max(0.0)
        } else {
            0.0
        };
        self.snapshot.instant_cpu_pct = block_cpu_pct;
        self.snapshot.total_cpu_pct = if first {
            block_cpu_pct
        } else {
            self.snapshot.total_cpu_pct + alpha * (block_cpu_pct - self.snapshot.total_cpu_pct)
        };

        let dt_f32 = dt_s as f32;
        if first || block_cpu_pct >= self.snapshot.recent_peak_cpu_pct {
            self.snapshot.recent_peak_cpu_pct = block_cpu_pct;
            self.recent_peak_hold_s = PEAK_HOLD_SECS;
        } else if dt_f32 > 0.0 {
            if self.recent_peak_hold_s > dt_f32 {
                self.recent_peak_hold_s -= dt_f32;
            } else {
                let decay_dt = dt_f32 - self.recent_peak_hold_s;
                self.recent_peak_hold_s = 0.0;
                let decay_alpha = decay_dt / (PEAK_DECAY_TAU_S + decay_dt);
                let target = self.snapshot.total_cpu_pct.max(block_cpu_pct);
                self.snapshot.recent_peak_cpu_pct +=
                    decay_alpha * (target - self.snapshot.recent_peak_cpu_pct);
            }
        }

        if block_cpu_pct > self.snapshot.peak_cpu_pct {
            self.snapshot.peak_cpu_pct = block_cpu_pct;
        }
        let over_budget = valid_time && (total_ns as f64) > block_span_ns;
        if over_budget {
            self.snapshot.xrun_count = self.snapshot.xrun_count.saturating_add(1);
        }

        if valid_time {
            if self.snapshot.history_len == 0 || self.bucket_closed {
                self.open_history_bucket();
            }
            self.bucket_audio_s += dt_s;
            self.bucket_phase_s += dt_s;
            self.bucket_busy_ns += total_ns as f64;
            self.bucket_span_ns += block_span_ns;
            if block_cpu_pct > self.bucket_peak_pct {
                self.bucket_peak_pct = block_cpu_pct;
            }
            if over_budget {
                self.bucket_xruns = self.bucket_xruns.saturating_add(1);
            }

            let active_idx =
                (usize::from(self.snapshot.history_head) + PERF_HISTORY_LEN - 1) % PERF_HISTORY_LEN;
            let raw_avg_pct = if self.bucket_span_ns > 0.0 {
                (self.bucket_busy_ns * 100.0 / self.bucket_span_ns) as f32
            } else {
                0.0
            };
            let avg_cpu_pct = if raw_avg_pct.is_finite() {
                raw_avg_pct.max(0.0)
            } else {
                0.0
            };
            let elapsed_ms = (self.bucket_audio_s * 1000.0).round().clamp(0.0, 1000.0) as u16;
            if let Some(slot) = self.snapshot.history.get_mut(active_idx) {
                *slot = PerfHistoryBucket {
                    avg_cpu_pct,
                    peak_cpu_pct: self.bucket_peak_pct,
                    xruns: self.bucket_xruns,
                    elapsed_ms,
                };
            }

            if self.bucket_phase_s + BUCKET_EPS_S >= PERF_BUCKET_SECS {
                self.bucket_phase_s = (self.bucket_phase_s - PERF_BUCKET_SECS).max(0.0);
                self.bucket_closed = true;

                // Handle rare single blocks longer than 1 full second (bounded O(1) iterations).
                let mut extra = 0_usize;
                while self.bucket_phase_s + BUCKET_EPS_S >= PERF_BUCKET_SECS
                    && extra < PERF_HISTORY_LEN
                {
                    self.bucket_phase_s = (self.bucket_phase_s - PERF_BUCKET_SECS).max(0.0);
                    self.open_history_bucket();
                    let slot_idx = (usize::from(self.snapshot.history_head) + PERF_HISTORY_LEN - 1)
                        % PERF_HISTORY_LEN;
                    if let Some(slot) = self.snapshot.history.get_mut(slot_idx) {
                        *slot = PerfHistoryBucket {
                            avg_cpu_pct: block_cpu_pct,
                            peak_cpu_pct: block_cpu_pct,
                            xruns: u16::from(over_budget),
                            elapsed_ms: 1000,
                        };
                    }
                    self.bucket_closed = true;
                    extra += 1;
                }
                if self.bucket_phase_s >= PERF_BUCKET_SECS {
                    self.bucket_phase_s = self.bucket_phase_s.rem_euclid(PERF_BUCKET_SECS);
                }
            }
        }

        self.snapshot.voices = voices;
        self.snapshot.blocks = self.snapshot.blocks.saturating_add(1);
    }

    #[must_use]
    pub const fn snapshot(&self) -> &PerfSnapshot {
        &self.snapshot
    }
}

/// Lock-free atomic cells for [`PerfSnapshot`].
pub struct PerfCells {
    stage_avg_us: [AtomicU32; PERF_STAGES],
    stage_peak_us: [AtomicU32; PERF_STAGES],
    stage_budget_pct: [AtomicU32; PERF_STAGES],
    total_avg_us: AtomicU32,
    total_peak_us: AtomicU32,
    total_cpu_pct: AtomicU32,
    instant_cpu_pct: AtomicU32,
    recent_peak_cpu_pct: AtomicU32,
    peak_cpu_pct: AtomicU32,
    budget_us: AtomicU32,
    history_avg_pct: [AtomicU32; PERF_HISTORY_LEN],
    history_peak_pct: [AtomicU32; PERF_HISTORY_LEN],
    history_meta: [AtomicU32; PERF_HISTORY_LEN],
    history_head: AtomicU32,
    history_len: AtomicU32,
    voices: AtomicU32,
    xrun_count: AtomicU64,
    click_count: AtomicU64,
    max_delta: AtomicU32,
    blocks: AtomicU64,
}

impl Default for PerfCells {
    fn default() -> Self {
        Self {
            stage_avg_us: std::array::from_fn(|_| AtomicU32::new(0)),
            stage_peak_us: std::array::from_fn(|_| AtomicU32::new(0)),
            stage_budget_pct: std::array::from_fn(|_| AtomicU32::new(0)),
            total_avg_us: AtomicU32::new(0),
            total_peak_us: AtomicU32::new(0),
            total_cpu_pct: AtomicU32::new(0),
            instant_cpu_pct: AtomicU32::new(0),
            recent_peak_cpu_pct: AtomicU32::new(0),
            peak_cpu_pct: AtomicU32::new(0),
            budget_us: AtomicU32::new(0),
            history_avg_pct: std::array::from_fn(|_| AtomicU32::new(0)),
            history_peak_pct: std::array::from_fn(|_| AtomicU32::new(0)),
            history_meta: std::array::from_fn(|_| AtomicU32::new(0)),
            history_head: AtomicU32::new(0),
            history_len: AtomicU32::new(0),
            voices: AtomicU32::new(0),
            xrun_count: AtomicU64::new(0),
            click_count: AtomicU64::new(0),
            max_delta: AtomicU32::new(0),
            blocks: AtomicU64::new(0),
        }
    }
}

impl PerfCells {
    pub fn publish(&self, snap: &PerfSnapshot) {
        let previous = self.blocks.load(Ordering::Relaxed);
        if snap.blocks == 0 && previous == 0 {
            return;
        }
        for (((avg, peak), pct), s) in self
            .stage_avg_us
            .iter()
            .zip(&self.stage_peak_us)
            .zip(&self.stage_budget_pct)
            .zip(&snap.stages)
        {
            avg.store(s.avg_us.to_bits(), Ordering::Relaxed);
            peak.store(s.peak_us.to_bits(), Ordering::Relaxed);
            pct.store(s.budget_pct.to_bits(), Ordering::Relaxed);
        }
        self.total_avg_us
            .store(snap.total_avg_us.to_bits(), Ordering::Relaxed);
        self.total_peak_us
            .store(snap.total_peak_us.to_bits(), Ordering::Relaxed);
        self.total_cpu_pct
            .store(snap.total_cpu_pct.to_bits(), Ordering::Relaxed);
        self.instant_cpu_pct
            .store(snap.instant_cpu_pct.to_bits(), Ordering::Relaxed);
        self.recent_peak_cpu_pct
            .store(snap.recent_peak_cpu_pct.to_bits(), Ordering::Relaxed);
        self.peak_cpu_pct
            .store(snap.peak_cpu_pct.to_bits(), Ordering::Relaxed);
        self.budget_us
            .store(snap.budget_us.to_bits(), Ordering::Relaxed);
        // A normal callback updates one bucket, or two across a second boundary.
        // A newly attached reader, reset or discontinuity needs the whole ring.
        let head = usize::from(snap.history_head) % PERF_HISTORY_LEN;
        let old = self.history_head.load(Ordering::Relaxed) as usize % PERF_HISTORY_LEN;
        let count = if previous == 0 || snap.blocks != previous.wrapping_add(1) {
            PERF_HISTORY_LEN
        } else if head == old {
            1
        } else if head == (old + 1) % PERF_HISTORY_LEN {
            2
        } else {
            PERF_HISTORY_LEN
        };
        for offset in 1..=count {
            let idx = (head + PERF_HISTORY_LEN - offset) % PERF_HISTORY_LEN;
            if let (Some(src), Some(avg), Some(peak), Some(meta)) = (
                snap.history.get(idx),
                self.history_avg_pct.get(idx),
                self.history_peak_pct.get(idx),
                self.history_meta.get(idx),
            ) {
                avg.store(src.avg_cpu_pct.to_bits(), Ordering::Relaxed);
                peak.store(src.peak_cpu_pct.to_bits(), Ordering::Relaxed);
                meta.store(src.pack_meta(), Ordering::Relaxed);
            }
        }
        self.history_head
            .store(u32::from(snap.history_head), Ordering::Release);
        self.history_len
            .store(u32::from(snap.history_len), Ordering::Release);
        self.voices.store(snap.voices, Ordering::Relaxed);
        self.xrun_count.store(snap.xrun_count, Ordering::Relaxed);
        self.click_count.store(snap.click_count, Ordering::Relaxed);
        self.max_delta
            .store(snap.max_delta.to_bits(), Ordering::Relaxed);
        self.blocks.store(snap.blocks, Ordering::Relaxed);
    }

    #[must_use]
    pub fn load(&self) -> PerfSnapshot {
        let mut snap = PerfSnapshot {
            history_len: self
                .history_len
                .load(Ordering::Acquire)
                .min(PERF_HISTORY_LEN as u32) as u8,
            history_head: (self.history_head.load(Ordering::Acquire) % PERF_HISTORY_LEN as u32)
                as u8,
            ..PerfSnapshot::default()
        };
        for (((avg, peak), pct), dst) in self
            .stage_avg_us
            .iter()
            .zip(&self.stage_peak_us)
            .zip(&self.stage_budget_pct)
            .zip(&mut snap.stages)
        {
            dst.avg_us = f32::from_bits(avg.load(Ordering::Relaxed));
            dst.peak_us = f32::from_bits(peak.load(Ordering::Relaxed));
            dst.budget_pct = f32::from_bits(pct.load(Ordering::Relaxed));
        }
        snap.total_avg_us = f32::from_bits(self.total_avg_us.load(Ordering::Relaxed));
        snap.total_peak_us = f32::from_bits(self.total_peak_us.load(Ordering::Relaxed));
        snap.total_cpu_pct = f32::from_bits(self.total_cpu_pct.load(Ordering::Relaxed));
        snap.instant_cpu_pct = f32::from_bits(self.instant_cpu_pct.load(Ordering::Relaxed));
        snap.recent_peak_cpu_pct = f32::from_bits(self.recent_peak_cpu_pct.load(Ordering::Relaxed));
        snap.peak_cpu_pct = f32::from_bits(self.peak_cpu_pct.load(Ordering::Relaxed));
        snap.budget_us = f32::from_bits(self.budget_us.load(Ordering::Relaxed));
        for (((dst, src_avg), src_peak), src_meta) in snap
            .history
            .iter_mut()
            .zip(&self.history_avg_pct)
            .zip(&self.history_peak_pct)
            .zip(&self.history_meta)
        {
            let (xruns, elapsed_ms) =
                PerfHistoryBucket::unpack_meta(src_meta.load(Ordering::Relaxed));
            *dst = PerfHistoryBucket {
                avg_cpu_pct: f32::from_bits(src_avg.load(Ordering::Relaxed)),
                peak_cpu_pct: f32::from_bits(src_peak.load(Ordering::Relaxed)),
                xruns,
                elapsed_ms,
            };
        }
        snap.voices = self.voices.load(Ordering::Relaxed);
        snap.xrun_count = self.xrun_count.load(Ordering::Relaxed);
        snap.click_count = self.click_count.load(Ordering::Relaxed);
        snap.max_delta = f32::from_bits(self.max_delta.load(Ordering::Relaxed));
        snap.blocks = self.blocks.load(Ordering::Relaxed);
        snap
    }
}

/// What the engine is doing, for the header and the report.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Time spent rendering, and the real time of what it rendered, in
    /// nanoseconds since the plugin started: their growth between two
    /// looks is the audio thread's load over that span.
    pub busy_ns: u64,
    pub span_ns: u64,
    /// The slowest block since the last take: its time and its frames.
    pub slowest: Slowest,
    /// The most time one block spent on the control side's commands
    /// (captures, looks, recalls, installs, files) since the last take, in
    /// ns. The script callbacks a control or widget move runs are script
    /// work, as a note's: they count in [`Stats::slowest`] only.
    pub slowest_commands_ns: u64,
    pub voices: u32,
    /// Since the plugin started, across parts.
    pub voices_stolen: u64,
    /// Voices cut without a fade: a steal with even the fade reserve full.
    pub voices_cut: u64,
    pub notes_refused: u64,
    /// Events a full engine queue refused.
    pub events_refused: u64,
    pub missing_frames: u64,
    /// Commands the audio thread had to refuse or could not retire.
    pub dropped: u64,
    /// Real-time stage profiler and click/discontinuity diagnostics.
    pub perf: PerfSnapshot,
}

/// One block's time rendering, in ns, and the frames it rendered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Slowest {
    /// The block's time rendering, in nanoseconds.
    pub ns: u64,
    /// The frames that same block rendered: with `ns`, its share of its
    /// deadline ([`Slowest::share`]).
    pub frames: u32,
}

impl Slowest {
    /// The block's time as a share of the real time it rendered at `rate`:
    /// over 1.0, the block came late.
    #[must_use]
    pub fn share(self, rate: f64) -> f64 {
        let real_ns = f64::from(self.frames) * 1e9 / rate;
        if real_ns > 0.0 {
            self.ns as f64 / real_ns
        } else {
            0.0
        }
    }

    /// Packed so the larger share of its deadline orders higher, whatever
    /// the block sizes: the time per frame above, the frames in the low 16
    /// bits (a block holds at most 65,535 frames; more reads as that many).
    /// The time comes back to a nanosecond per frame.
    fn pack(self) -> u64 {
        let frames = u16::try_from(self.frames).unwrap_or(u16::MAX);
        let per_frame = self.ns / u64::from(frames.max(1));
        (per_frame.min(MAX_PER_FRAME) << 16) | u64::from(frames)
    }

    fn unpack(bits: u64) -> Self {
        let frames = bits & 0xffff;
        Self {
            ns: (bits >> 16) * frames,
            frames: u32::from(u16::try_from(frames).unwrap_or(u16::MAX)),
        }
    }
}

/// The most nanoseconds per frame [`Slowest::pack`] keeps (78 hours).
const MAX_PER_FRAME: u64 = (1 << 48) - 1;

/// The audio thread's [`Meters`] for the UI: each level is the highest
/// published since the UI last took it. Plain atomics, so publishing never
/// waits on a reader, however it is scheduled.
pub struct MeterCells {
    master: [AtomicU32; 2],
    channels: [[AtomicU32; 2]; MIXER_CHANNELS],
    parts: [[AtomicU32; 2]; MAX_PARTS],
    /// Heap-allocated per-part atomic bus cells (`len == MAX_PARTS`) to keep stack frames small.
    buses: Box<[[[AtomicU32; 2]; BUSES]]>,
    active_notes_lo: [AtomicU64; MAX_PARTS],
    active_notes_hi: [AtomicU64; MAX_PARTS],
    cc4: [AtomicU32; MAX_PARTS],
}

impl Default for MeterCells {
    fn default() -> Self {
        let buses: Vec<[[AtomicU32; 2]; BUSES]> = (0..MAX_PARTS)
            .map(|_| std::array::from_fn(|_| [AtomicU32::new(0), AtomicU32::new(0)]))
            .collect();
        Self {
            master: [AtomicU32::new(0), AtomicU32::new(0)],
            channels: std::array::from_fn(|_| [AtomicU32::new(0), AtomicU32::new(0)]),
            parts: std::array::from_fn(|_| [AtomicU32::new(0), AtomicU32::new(0)]),
            buses: buses.into_boxed_slice(),
            active_notes_lo: std::array::from_fn(|_| AtomicU64::new(0)),
            active_notes_hi: std::array::from_fn(|_| AtomicU64::new(0)),
            cc4: std::array::from_fn(|_| AtomicU32::new(0)),
        }
    }
}

impl MeterCells {
    /// Raises each level to at least `m`'s. Levels are never negative, and
    /// a non-negative `f32` orders as its bits do.
    pub fn publish(&self, m: &Meters) {
        let pairs = std::iter::once((&self.master, &m.master))
            .chain(self.channels.iter().zip(&m.channels))
            .chain(self.parts.iter().zip(&m.parts))
            .chain(self.buses.iter().flatten().zip(m.buses.iter().flatten()));
        for (cells, levels) in pairs {
            for (cell, level) in cells.iter().zip(levels) {
                cell.fetch_max(level.max(0.0).to_bits(), Ordering::Relaxed);
            }
        }
        for ((lo, hi), &mask) in self
            .active_notes_lo
            .iter()
            .zip(&self.active_notes_hi)
            .zip(&m.active_notes)
        {
            lo.store(mask as u64, Ordering::Relaxed);
            hi.store((mask >> 64) as u64, Ordering::Relaxed);
        }
        for (cell, &v) in self.cc4.iter().zip(&m.cc4) {
            cell.store(u32::from(v), Ordering::Relaxed);
        }
    }

    /// The levels since the last take, and starts again from silence.
    pub fn take(&self) -> Meters {
        let pair = |c: &[AtomicU32; 2]| {
            c.each_ref()
                .map(|c| f32::from_bits(c.swap(0, Ordering::Relaxed)))
        };
        let mut active_notes = [0u128; MAX_PARTS];
        for ((dst, lo), hi) in active_notes
            .iter_mut()
            .zip(&self.active_notes_lo)
            .zip(&self.active_notes_hi)
        {
            *dst = u128::from(lo.load(Ordering::Relaxed))
                | (u128::from(hi.load(Ordering::Relaxed)) << 64);
        }
        let cc4 = self
            .cc4
            .each_ref()
            .map(|c| c.load(Ordering::Relaxed).min(127) as u8);
        let buses: Vec<[[f32; 2]; BUSES]> =
            self.buses.iter().map(|b| b.each_ref().map(pair)).collect();
        Meters {
            master: pair(&self.master),
            channels: self.channels.each_ref().map(pair),
            parts: self.parts.each_ref().map(pair),
            buses: buses.into_boxed_slice(),
            active_notes,
            cc4,
        }
    }
}

/// The audio thread's latest [`Stats`] for the UI, as plain atomics. A
/// reader may see one publication's fields mixed with the next's; each
/// field is whole.
#[derive(Default)]
pub struct StatCells {
    busy_ns: AtomicU64,
    span_ns: AtomicU64,
    /// [`Slowest::pack`]ed, raised by each publish, cleared by a take.
    slowest: AtomicU64,
    slowest_commands_ns: AtomicU64,
    voices: AtomicU32,
    voices_stolen: AtomicU64,
    voices_cut: AtomicU64,
    events_refused: AtomicU64,
    notes_refused: AtomicU64,
    missing_frames: AtomicU64,
    dropped: AtomicU64,
    perf: PerfCells,
    fresh: AtomicBool,
}

impl StatCells {
    pub fn publish(&self, s: &Stats) {
        self.busy_ns.store(s.busy_ns, Ordering::Relaxed);
        self.span_ns.store(s.span_ns, Ordering::Relaxed);
        self.slowest.fetch_max(s.slowest.pack(), Ordering::Relaxed);
        self.slowest_commands_ns
            .fetch_max(s.slowest_commands_ns, Ordering::Relaxed);
        self.voices.store(s.voices, Ordering::Relaxed);
        self.voices_stolen.store(s.voices_stolen, Ordering::Relaxed);
        self.voices_cut.store(s.voices_cut, Ordering::Relaxed);
        self.events_refused
            .store(s.events_refused, Ordering::Relaxed);
        self.notes_refused.store(s.notes_refused, Ordering::Relaxed);
        self.missing_frames
            .store(s.missing_frames, Ordering::Relaxed);
        self.dropped.store(s.dropped, Ordering::Relaxed);
        self.perf.publish(&s.perf);
        self.fresh.store(true, Ordering::Release);
    }

    /// The stats, if published since the last take.
    pub fn take(&self) -> Option<Stats> {
        self.fresh.swap(false, Ordering::Acquire).then(|| Stats {
            busy_ns: self.busy_ns.load(Ordering::Relaxed),
            span_ns: self.span_ns.load(Ordering::Relaxed),
            slowest: Slowest::unpack(self.slowest.swap(0, Ordering::Relaxed)),
            slowest_commands_ns: self.slowest_commands_ns.swap(0, Ordering::Relaxed),
            voices: self.voices.load(Ordering::Relaxed),
            voices_stolen: self.voices_stolen.load(Ordering::Relaxed),
            voices_cut: self.voices_cut.load(Ordering::Relaxed),
            events_refused: self.events_refused.load(Ordering::Relaxed),
            notes_refused: self.notes_refused.load(Ordering::Relaxed),
            missing_frames: self.missing_frames.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            perf: self.perf.load(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_reports_the_slowest_block_since_the_last_take() {
        let cells = StatCells::default();
        let block = |ns, frames, commands| Stats {
            slowest: Slowest { ns, frames },
            slowest_commands_ns: commands,
            ..Stats::default()
        };
        cells.publish(&block(640, 64, 5));
        cells.publish(&block(10_240, 512, 40));
        cells.publish(&block(1_024, 128, 7));
        let s = cells.take().unwrap();
        assert_eq!(
            s.slowest,
            Slowest {
                ns: 10_240,
                frames: 512
            }
        );
        assert_eq!(s.slowest_commands_ns, 40);
        cells.publish(&block(1_024, 128, 7));
        let s = cells.take().unwrap();
        assert_eq!((s.slowest.ns, s.slowest_commands_ns), (1_024, 7));
        // A short block over its deadline outranks a longer one under it.
        cells.publish(&block(2_000_000, 64, 0));
        cells.publish(&block(3_000_000, 512, 0));
        assert_eq!(cells.take().unwrap().slowest.frames, 64);
        assert!(
            (Slowest {
                ns: 5_333_333,
                frames: 512
            }
            .share(48_000.0)
                - 0.5)
                .abs()
                < 1e-6
        );
    }

    #[test]
    fn a_full_ring_hands_the_value_back_without_blocking() {
        let ring = Ring::new(2);
        assert_eq!(ring.send(1), Ok(()));
        assert_eq!(ring.send(2), Ok(()));
        assert!(ring.is_full());
        assert_eq!(ring.send(3), Err(3));
        assert_eq!(ring.recv(), Some(1));
        assert_eq!(ring.send(3), Ok(()));
        assert_eq!(
            (ring.recv(), ring.recv(), ring.recv()),
            (Some(2), Some(3), None)
        );
    }

    #[test]
    fn meters_hold_the_peak_until_taken_and_stats_the_latest() {
        let cells = MeterCells::default();
        let mut m = Meters {
            master: [0.5, 0.25],
            ..Meters::default()
        };
        m.parts[3] = [0.1, 0.9];
        cells.publish(&m);
        m.master = [0.2, 0.75];
        cells.publish(&m);
        let got = cells.take();
        assert_eq!((got.master, got.parts[3]), ([0.5, 0.75], [0.1, 0.9]));
        assert_eq!(cells.take(), Meters::default());
        let stats = StatCells::default();
        assert_eq!(stats.take(), None);
        for voices in 1..4 {
            stats.publish(&Stats {
                voices,
                ..Stats::default()
            });
        }
        assert_eq!(stats.take().map(|s| s.voices), Some(3));
        assert_eq!(stats.take(), None);
    }

    #[test]
    fn values_cross_threads() {
        let ring = std::sync::Arc::new(Ring::new(64));
        let tx = std::sync::Arc::clone(&ring);
        let sender = std::thread::spawn(move || {
            for n in 0..1000u32 {
                let mut v = n;
                while let Err(back) = tx.send(v) {
                    v = back;
                    std::thread::yield_now();
                }
            }
        });
        let mut next = 0;
        while next < 1000 {
            if let Some(v) = ring.recv() {
                assert_eq!(v, next);
                next += 1;
            }
        }
        sender.join().unwrap();
    }

    #[test]
    fn perf_collector_buckets_real_elapsed_audio_seconds_and_preserves_peaks() {
        let mut collector = PerfCollector::new();
        let rate = 48_000.0;
        let frames = 512_usize; // 10_666.67 µs budget (~93.75 blocks / second)
        let base_ns = 192_000_u64; // 1.8% of 10_666.67 µs
        let spike_ns = 554_667_u64; // 5.2% of 10_666.67 µs
        let xrun_ns = 13_333_333_u64; // 125.0% of 10_666.67 µs (over budget)
        let stages = [20_000, 15_000, 90_000, 25_000, 15_000, 17_000, 10_000];

        // 234 blocks ≈ 2.496 s -> 2 completed 1s buckets + 1 active ~0.5s bucket.
        for block in 0..234_usize {
            let total_ns = if block == 20 {
                spike_ns
            } else if block == 120 {
                xrun_ns
            } else {
                base_ns
            };
            collector.record_block(stages, total_ns, frames, rate, 8);
        }

        let snap = collector.snapshot();
        assert_eq!(snap.blocks, 234);
        assert_eq!(snap.history_len, 3);
        assert_eq!(snap.xrun_count, 1);

        let b0 = snap.history_bucket_at(0);
        assert!(
            (b0.avg_cpu_pct - 1.84).abs() < 0.15,
            "b0 avg={}",
            b0.avg_cpu_pct
        );
        assert!(
            (b0.peak_cpu_pct - 5.2).abs() < 0.1,
            "b0 peak={}",
            b0.peak_cpu_pct
        );
        assert_eq!(b0.xruns, 0);
        assert_eq!(b0.elapsed_ms, 1000);

        let b1 = snap.history_bucket_at(1);
        assert!(
            (b1.peak_cpu_pct - 125.0).abs() < 0.2,
            "b1 peak={}",
            b1.peak_cpu_pct
        );
        assert_eq!(b1.xruns, 1);
        assert_eq!(b1.elapsed_ms, 1000);

        let b2 = snap.history_bucket_at(2);
        assert!(
            (b2.avg_cpu_pct - 1.8).abs() < 0.1,
            "b2 avg={}",
            b2.avg_cpu_pct
        );
        assert!(
            (450..=550).contains(&b2.elapsed_ms),
            "active bucket should report ~500 ms elapsed, got {}",
            b2.elapsed_ms
        );
        assert!((snap.history_window_max_pct() - 125.0).abs() < 0.2);
        assert_eq!(snap.history_window_xruns(), 1);
        assert!((snap.history_elapsed_secs() - 2.5).abs() < 0.08);
    }

    #[test]
    fn perf_collector_wraps_sixty_second_ring_without_drift() {
        let mut collector = PerfCollector::new();
        let rate = 48_000.0;
        let frames = 128_usize; // exactly 375 blocks per second
        let stages = [0_u64; PERF_STAGES];

        for sec in 0..65_usize {
            // Encode second index cleanly as CPU %: (sec + 1)%.
            let pct = (sec + 1) as f64;
            let total_ns = ((frames as f64 * 1e9 / rate) * (pct / 100.0)).round() as u64;
            for _ in 0..375_usize {
                collector.record_block(stages, total_ns, frames, rate, 4);
            }
        }

        let snap = collector.snapshot();
        assert_eq!(snap.history_len as usize, PERF_HISTORY_LEN);
        assert!((snap.history_elapsed_secs() - 60.0).abs() < 0.05);
        // Oldest retained bucket is second 5 (6%), newest is second 64 (65%).
        assert!((snap.history_cpu_at(0) - 6.0).abs() < 0.2);
        assert!((snap.history_cpu_at(PERF_HISTORY_LEN - 1) - 65.0).abs() < 0.2);
        assert!((snap.history_peak_at(PERF_HISTORY_LEN - 1) - 65.0).abs() < 0.2);
    }

    #[test]
    fn perf_collector_recent_peak_holds_then_decays_while_session_peak_persists() {
        let mut collector = PerfCollector::new();
        let rate = 48_000.0;
        let frames = 480_usize; // 10 ms per block (100 blocks/sec)
        let stages = [0_u64; PERF_STAGES];

        // Single 40% spike block.
        collector.record_block(stages, 4_000_000, frames, rate, 12);
        assert!((collector.snapshot().recent_peak_cpu_pct - 40.0).abs() < 0.1);
        assert!((collector.snapshot().peak_cpu_pct - 40.0).abs() < 0.1);

        // 0.5 s of quiet 2% load -> recent peak still holds at 40%.
        for _ in 0..50_usize {
            collector.record_block(stages, 200_000, frames, rate, 1);
        }
        assert!(
            (collector.snapshot().recent_peak_cpu_pct - 40.0).abs() < 0.1,
            "recent peak should hold during 1.5s hold window, got {}",
            collector.snapshot().recent_peak_cpu_pct
        );

        // 3.5 s more of quiet 2% load -> recent peak decays smoothly toward 2%, session peak stays 40%.
        for _ in 0..350_usize {
            collector.record_block(stages, 200_000, frames, rate, 1);
        }
        let snap = collector.snapshot();
        assert!(
            snap.recent_peak_cpu_pct < 10.0 && snap.recent_peak_cpu_pct >= 2.0,
            "recent peak should decay toward baseline after hold, got {}",
            snap.recent_peak_cpu_pct
        );
        assert!((snap.peak_cpu_pct - 40.0).abs() < 0.1);
    }

    #[test]
    fn perf_cells_follow_each_callback_across_bucket_rollover_and_reset() {
        let mut collector = PerfCollector::new();
        let cells = PerfCells::default();
        for i in 0..5900 {
            collector.record_block([0; PERF_STAGES], i * 2500, 512, 48000., 1);
            cells.publish(collector.snapshot());
            assert_eq!(cells.load(), *collector.snapshot());
        }
        cells.publish(&PerfSnapshot::default());
        assert_eq!(cells.load(), PerfSnapshot::default());
    }

    #[test]
    fn perf_cells_round_trips_time_buckets_and_responsive_meter_fields() {
        let mut collector = PerfCollector::new();
        let rate = 48_000.0;
        let stages = [100_000, 50_000, 400_000, 100_000, 50_000, 150_000, 50_000];
        for i in 0..150_usize {
            let total_ns = if i == 40 { 12_000_000 } else { 900_000 };
            collector.record_block(stages, total_ns, 480, rate, 16);
        }

        let stats_cells = StatCells::default();
        stats_cells.publish(&Stats {
            perf: *collector.snapshot(),
            ..Stats::default()
        });
        let got = stats_cells.take();
        assert!(got.is_some());
        if let Some(got) = got {
            assert_eq!(got.perf, *collector.snapshot());
        }
    }

    #[test]
    fn perf_collector_handles_zero_frames_and_variable_block_sizes() {
        let mut collector = PerfCollector::new();
        let stages = [0_u64; PERF_STAGES];

        // Zero frames / invalid rate never produces NaN/Inf.
        collector.record_block(stages, 500_000, 0, 48_000.0, 0);
        collector.record_block(stages, 500_000, 128, 0.0, 0);
        let snap = collector.snapshot();
        assert!(snap.total_cpu_pct.is_finite());
        assert!(snap.recent_peak_cpu_pct.is_finite());
        assert_eq!(snap.history_len, 0);

        // Variable block sizes within 1s: 90 blocks of 512 frames @ 2% + 10 split blocks of 32 frames @ 20%.
        // Time-weighted average must stay near 2.1% (NOT skewed to 3.8% by equal block weighting),
        // while peak preserves the 20% spike!
        let rate = 48_000.0;
        for _ in 0..90_usize {
            collector.record_block(stages, 213_333, 512, rate, 4);
        }
        for _ in 0..10_usize {
            collector.record_block(stages, 133_333, 32, rate, 4);
        }
        let snap = collector.snapshot();
        assert!(snap.history_len >= 1);
        let b0 = snap.history_bucket_at(0);
        assert!(
            (b0.avg_cpu_pct - 2.12).abs() < 0.25,
            "time-weighted avg should not be skewed by short split blocks: {}",
            b0.avg_cpu_pct
        );
        assert!(
            (b0.peak_cpu_pct - 20.0).abs() < 0.25,
            "peak must preserve split-block spike: {}",
            b0.peak_cpu_pct
        );
    }
}
