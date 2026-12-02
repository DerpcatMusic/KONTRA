//! Zero-allocation, lock-free real-time CPU profiler and discontinuity detector.
//!
//! Tracks 7 named audio-thread pipeline stages with EMA average µs, peak µs,
//! block-budget percentages, a rolling 64-block history ring buffer, XRUN
//! counter, and master output discontinuity (`|Δs| > 0.35`) click detector.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// Number of profiled audio-thread pipeline stages.
pub const STAGES: usize = 7;

/// Rolling block history depth for live CPU graphs.
pub const HISTORY_LEN: usize = 64;

/// Sample-to-sample jump threshold (`|Δs| > 0.35`) flagged as a click/discontinuity.
pub const CLICK_THRESHOLD: f32 = 0.35;

/// Default EMA smoothing factor (`1/8`) for per-stage and total microsecond averages.
const EMA_ALPHA: f32 = 0.125;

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
    /// All stages in execution order.
    pub const ALL: [Self; STAGES] = [
        Self::ScriptEvents,
        Self::ModControl,
        Self::VoiceRender,
        Self::VoiceFxFilters,
        Self::GroupsChains,
        Self::BusMasterFx,
        Self::HostMixOutput,
    ];

    /// Human-readable stage label for diagnostics and UI legends.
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

    /// Zero-based stage array index.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Per-stage CPU timing summary.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StageProfile {
    /// Exponential moving average duration in microseconds.
    pub avg_us: f32,
    /// Peak observed duration in microseconds.
    pub peak_us: f32,
    /// EMA share of the real-time block budget in percent (`0.0..`).
    pub budget_pct: f32,
}

/// Fixed-size, zero-allocation snapshot of audio-thread CPU and signal diagnostics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PerfSnapshot {
    pub stages: [StageProfile; STAGES],
    pub total_avg_us: f32,
    pub total_peak_us: f32,
    pub total_cpu_pct: f32,
    pub peak_cpu_pct: f32,
    pub budget_us: f32,
    /// Rolling 64-block ring buffer of total block CPU % (`history_head` is next write slot).
    pub history_cpu_pct: [f32; HISTORY_LEN],
    /// Rolling 64-block ring buffer of per-stage fractions of block budget (`0.0..`).
    pub history_stage_fracs: [[f32; STAGES]; HISTORY_LEN],
    /// Next write index into the rolling 64-block ring (`0..HISTORY_LEN`).
    pub history_head: u8,
    /// Number of valid blocks recorded in the rolling ring (`0..=HISTORY_LEN`).
    pub history_len: u8,
    /// Active voices during the most recent block.
    pub voices: u32,
    /// Count of blocks whose total render time exceeded the block budget.
    pub xrun_count: u64,
    /// Count of output sample-to-sample jumps exceeding [`CLICK_THRESHOLD`].
    pub click_count: u64,
    /// Largest observed sample-to-sample output delta `|Δs|`.
    pub max_delta: f32,
    /// Total blocks profiled.
    pub blocks: u64,
}

impl Default for PerfSnapshot {
    fn default() -> Self {
        Self {
            stages: [StageProfile::default(); STAGES],
            total_avg_us: 0.0,
            total_peak_us: 0.0,
            total_cpu_pct: 0.0,
            peak_cpu_pct: 0.0,
            budget_us: 0.0,
            history_cpu_pct: [0.0; HISTORY_LEN],
            history_stage_fracs: [[0.0; STAGES]; HISTORY_LEN],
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
    /// Returns the `i`-th oldest history sample's CPU % (`0 <= i < history_len`).
    #[must_use]
    pub fn history_cpu_at(&self, i: usize) -> f32 {
        let len = usize::from(self.history_len).min(HISTORY_LEN);
        if i >= len || len == 0 {
            return 0.0;
        }
        let head = usize::from(self.history_head) % HISTORY_LEN;
        let start = (head + HISTORY_LEN - len) % HISTORY_LEN;
        self.history_cpu_pct
            .get((start + i) % HISTORY_LEN)
            .copied()
            .unwrap_or(0.0)
    }

    /// Returns the `i`-th oldest history sample's per-stage budget fractions.
    #[must_use]
    pub fn history_stages_at(&self, i: usize) -> [f32; STAGES] {
        let len = usize::from(self.history_len).min(HISTORY_LEN);
        if i >= len || len == 0 {
            return [0.0; STAGES];
        }
        let head = usize::from(self.history_head) % HISTORY_LEN;
        let start = (head + HISTORY_LEN - len) % HISTORY_LEN;
        self.history_stage_fracs
            .get((start + i) % HISTORY_LEN)
            .copied()
            .unwrap_or([0.0; STAGES])
    }
}

/// Zero-allocation audio-thread profiler and output discontinuity scanner.
#[derive(Clone, Copy, Debug)]
pub struct PerfCollector {
    ema_alpha: f32,
    prev_out: [f32; 2],
    has_prev: bool,
    snapshot: PerfSnapshot,
}

impl Default for PerfCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl PerfCollector {
    /// Creates a fresh zero-allocation collector.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            ema_alpha: EMA_ALPHA,
            prev_out: [0.0; 2],
            has_prev: false,
            snapshot: PerfSnapshot {
                stages: [StageProfile {
                    avg_us: 0.0,
                    peak_us: 0.0,
                    budget_pct: 0.0,
                }; STAGES],
                total_avg_us: 0.0,
                total_peak_us: 0.0,
                total_cpu_pct: 0.0,
                peak_cpu_pct: 0.0,
                budget_us: 0.0,
                history_cpu_pct: [0.0; HISTORY_LEN],
                history_stage_fracs: [[0.0; STAGES]; HISTORY_LEN],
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
    /// Updates `click_count` and `max_delta` in place with zero allocations.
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

    /// Records one audio block's stage durations (ns), total duration (ns),
    /// frame count, sample rate (Hz), and active voice count.
    pub fn record_block(
        &mut self,
        stage_ns: [u64; STAGES],
        total_ns: u64,
        frames: usize,
        rate: f64,
        voices: u32,
    ) {
        let budget_us = if frames > 0 && rate > 0.0 {
            (frames as f64 * 1_000_000.0 / rate) as f32
        } else {
            0.0
        };
        let inv_budget_pct = if budget_us > 0.0 {
            100.0 / budget_us
        } else {
            0.0
        };
        let inv_budget_frac = if budget_us > 0.0 {
            1.0 / budget_us
        } else {
            0.0
        };

        let first = self.snapshot.blocks == 0;
        let alpha = self.ema_alpha;
        let mut fracs = [0.0f32; STAGES];

        for ((stage, &ns), frac) in self
            .snapshot
            .stages
            .iter_mut()
            .zip(&stage_ns)
            .zip(&mut fracs)
        {
            let us = ns as f32 * 1e-3;
            stage.avg_us = if first {
                us
            } else {
                stage.avg_us + alpha * (us - stage.avg_us)
            };
            if us > stage.peak_us {
                stage.peak_us = us;
            }
            stage.budget_pct = stage.avg_us * inv_budget_pct;
            *frac = us * inv_budget_frac;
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
        let block_cpu_pct = total_us * inv_budget_pct;
        self.snapshot.total_cpu_pct = self.snapshot.total_avg_us * inv_budget_pct;
        if block_cpu_pct > self.snapshot.peak_cpu_pct {
            self.snapshot.peak_cpu_pct = block_cpu_pct;
        }
        if budget_us > 0.0 && total_us > budget_us {
            self.snapshot.xrun_count = self.snapshot.xrun_count.saturating_add(1);
        }

        let idx = usize::from(self.snapshot.history_head) % HISTORY_LEN;
        if let Some(slot) = self.snapshot.history_cpu_pct.get_mut(idx) {
            *slot = block_cpu_pct;
        }
        if let Some(slot) = self.snapshot.history_stage_fracs.get_mut(idx) {
            *slot = fracs;
        }
        self.snapshot.history_head = ((idx + 1) % HISTORY_LEN) as u8;
        if usize::from(self.snapshot.history_len) < HISTORY_LEN {
            self.snapshot.history_len += 1;
        }
        self.snapshot.voices = voices;
        self.snapshot.blocks = self.snapshot.blocks.saturating_add(1);
    }

    /// Current snapshot (zero-copy borrow).
    #[must_use]
    pub const fn snapshot(&self) -> &PerfSnapshot {
        &self.snapshot
    }

    /// Resets sticky peak metrics (`peak_us`, `peak_cpu_pct`, `max_delta`).
    pub fn reset_peaks(&mut self) {
        for stage in &mut self.snapshot.stages {
            stage.peak_us = 0.0;
        }
        self.snapshot.total_peak_us = 0.0;
        self.snapshot.peak_cpu_pct = 0.0;
        self.snapshot.max_delta = 0.0;
    }
}

/// Lock-free atomic cells for publishing [`PerfSnapshot`] from the audio thread
/// to the UI thread with zero allocations and zero locks.
pub struct PerfCells {
    stage_avg_us: [AtomicU32; STAGES],
    stage_peak_us: [AtomicU32; STAGES],
    stage_budget_pct: [AtomicU32; STAGES],
    total_avg_us: AtomicU32,
    total_peak_us: AtomicU32,
    total_cpu_pct: AtomicU32,
    peak_cpu_pct: AtomicU32,
    budget_us: AtomicU32,
    history_cpu_pct: [AtomicU32; HISTORY_LEN],
    history_stage_fracs: [[AtomicU32; STAGES]; HISTORY_LEN],
    history_head: AtomicU32,
    history_len: AtomicU32,
    voices: AtomicU32,
    xrun_count: AtomicU64,
    click_count: AtomicU64,
    max_delta: AtomicU32,
    blocks: AtomicU64,
    fresh: AtomicBool,
}

impl Default for PerfCells {
    fn default() -> Self {
        Self::new()
    }
}

impl PerfCells {
    /// Creates zero-initialized atomic profiler cells.
    #[must_use]
    pub fn new() -> Self {
        Self {
            stage_avg_us: std::array::from_fn(|_| AtomicU32::new(0)),
            stage_peak_us: std::array::from_fn(|_| AtomicU32::new(0)),
            stage_budget_pct: std::array::from_fn(|_| AtomicU32::new(0)),
            total_avg_us: AtomicU32::new(0),
            total_peak_us: AtomicU32::new(0),
            total_cpu_pct: AtomicU32::new(0),
            peak_cpu_pct: AtomicU32::new(0),
            budget_us: AtomicU32::new(0),
            history_cpu_pct: std::array::from_fn(|_| AtomicU32::new(0)),
            history_stage_fracs: std::array::from_fn(|_| {
                std::array::from_fn(|_| AtomicU32::new(0))
            }),
            history_head: AtomicU32::new(0),
            history_len: AtomicU32::new(0),
            voices: AtomicU32::new(0),
            xrun_count: AtomicU64::new(0),
            click_count: AtomicU64::new(0),
            max_delta: AtomicU32::new(0),
            blocks: AtomicU64::new(0),
            fresh: AtomicBool::new(false),
        }
    }

    /// Publishes `snap` from the audio thread using relaxed atomic stores.
    /// Only updates the most recently written history slot to keep RT cost minimal.
    pub fn publish(&self, snap: &PerfSnapshot) {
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
        self.peak_cpu_pct
            .store(snap.peak_cpu_pct.to_bits(), Ordering::Relaxed);
        self.budget_us
            .store(snap.budget_us.to_bits(), Ordering::Relaxed);

        if snap.history_len > 0 {
            let last = (usize::from(snap.history_head) + HISTORY_LEN - 1) % HISTORY_LEN;
            if let (Some(dst), Some(&val)) = (
                self.history_cpu_pct.get(last),
                snap.history_cpu_pct.get(last),
            ) {
                dst.store(val.to_bits(), Ordering::Relaxed);
            }
            if let (Some(dst_row), Some(src_row)) = (
                self.history_stage_fracs.get(last),
                snap.history_stage_fracs.get(last),
            ) {
                for (dst, &val) in dst_row.iter().zip(src_row) {
                    dst.store(val.to_bits(), Ordering::Relaxed);
                }
            }
        }
        self.history_head
            .store(u32::from(snap.history_head), Ordering::Relaxed);
        self.history_len
            .store(u32::from(snap.history_len), Ordering::Relaxed);
        self.voices.store(snap.voices, Ordering::Relaxed);
        self.xrun_count.store(snap.xrun_count, Ordering::Relaxed);
        self.click_count.store(snap.click_count, Ordering::Relaxed);
        self.max_delta
            .store(snap.max_delta.to_bits(), Ordering::Relaxed);
        self.blocks.store(snap.blocks, Ordering::Relaxed);
        self.fresh.store(true, Ordering::Release);
    }

    /// Loads the latest snapshot on the UI thread (always returns a valid snapshot).
    #[must_use]
    pub fn load(&self) -> PerfSnapshot {
        let mut snap = PerfSnapshot::default();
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
        snap.peak_cpu_pct = f32::from_bits(self.peak_cpu_pct.load(Ordering::Relaxed));
        snap.budget_us = f32::from_bits(self.budget_us.load(Ordering::Relaxed));
        for (dst, src) in snap.history_cpu_pct.iter_mut().zip(&self.history_cpu_pct) {
            *dst = f32::from_bits(src.load(Ordering::Relaxed));
        }
        for (dst_row, src_row) in snap
            .history_stage_fracs
            .iter_mut()
            .zip(&self.history_stage_fracs)
        {
            for (dst, src) in dst_row.iter_mut().zip(src_row) {
                *dst = f32::from_bits(src.load(Ordering::Relaxed));
            }
        }
        snap.history_head = (self.history_head.load(Ordering::Relaxed) % HISTORY_LEN as u32) as u8;
        snap.history_len = self
            .history_len
            .load(Ordering::Relaxed)
            .min(HISTORY_LEN as u32) as u8;
        snap.voices = self.voices.load(Ordering::Relaxed);
        snap.xrun_count = self.xrun_count.load(Ordering::Relaxed);
        snap.click_count = self.click_count.load(Ordering::Relaxed);
        snap.max_delta = f32::from_bits(self.max_delta.load(Ordering::Relaxed));
        snap.blocks = self.blocks.load(Ordering::Relaxed);
        snap
    }

    /// Takes the latest snapshot if published since the last take.
    #[must_use]
    pub fn take(&self) -> Option<PerfSnapshot> {
        self.fresh
            .swap(false, Ordering::Acquire)
            .then(|| self.load())
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn collector_tracks_ema_peaks_xruns_and_ring_history() {
        let mut c = PerfCollector::new();
        // 480 frames at 48 kHz => 10_000 µs (10 ms) budget.
        let stage_ns = [
            100_000,   // 100 µs (1%)
            200_000,   // 200 µs (2%)
            2_000_000, // 2000 µs (20%)
            500_000,   // 500 µs (5%)
            300_000,   // 300 µs (3%)
            400_000,   // 400 µs (4%)
            100_000,   // 100 µs (1%)
        ];
        c.record_block(stage_ns, 3_600_000, 480, 48_000.0, 24);
        let s = c.snapshot();
        assert_eq!(s.blocks, 1);
        assert_eq!(s.voices, 24);
        assert_eq!(s.xrun_count, 0);
        assert!((s.budget_us - 10_000.0).abs() < 1e-2);
        assert!((s.total_cpu_pct - 36.0).abs() < 1e-2);
        assert!((s.stages[PerfStage::VoiceRender.index()].avg_us - 2000.0).abs() < 1e-2);
        assert!((s.stages[PerfStage::VoiceRender.index()].budget_pct - 20.0).abs() < 1e-2);
        assert_eq!(s.history_len, 1);
        assert!((s.history_cpu_at(0) - 36.0).abs() < 1e-2);

        // Record an XRUN block (12 ms > 10 ms budget).
        c.record_block(stage_ns, 12_000_000, 480, 48_000.0, 64);
        let s = c.snapshot();
        assert_eq!(s.xrun_count, 1);
        assert!((s.peak_cpu_pct - 120.0).abs() < 1e-2);
        assert_eq!(s.history_len, 2);
        assert!((s.history_cpu_at(1) - 120.0).abs() < 1e-2);
    }

    #[test]
    fn collector_wraps_64_block_ring_in_chronological_order() {
        let mut c = PerfCollector::new();
        for i in 0..80u64 {
            let total_ns = (i + 1) * 100_000; // 1%..80% of 10ms budget
            c.record_block([0; STAGES], total_ns, 480, 48_000.0, 1);
        }
        let s = c.snapshot();
        assert_eq!(usize::from(s.history_len), HISTORY_LEN);
        // Oldest retained is block index 16 => 17%
        assert!((s.history_cpu_at(0) - 17.0).abs() < 1e-2);
        // Newest retained is block index 79 => 80%
        assert!((s.history_cpu_at(HISTORY_LEN - 1) - 80.0).abs() < 1e-2);
    }

    #[test]
    fn collector_detects_clicks_across_block_boundaries() {
        let mut c = PerfCollector::new();
        let smooth = [[0.0, 0.0], [0.1, 0.1], [0.2, 0.2]];
        assert_eq!(c.scan_clicks(&smooth), 0);
        assert!((c.snapshot().max_delta - 0.1).abs() < 1e-5);

        // Jump of 0.5 on left channel across block boundary (> 0.35 threshold).
        let spike = [[0.7, 0.2], [0.7, 0.2]];
        assert_eq!(c.scan_clicks(&spike), 1);
        assert_eq!(c.snapshot().click_count, 1);
        assert!((c.snapshot().max_delta - 0.5).abs() < 1e-5);
    }

    #[test]
    fn perf_cells_roundtrip_lock_free() {
        let cells = PerfCells::new();
        assert!(cells.take().is_none());

        let mut c = PerfCollector::new();
        c.scan_clicks(&[[0.0, 0.0], [0.6, 0.0]]);
        c.record_block([50_000; STAGES], 350_000, 480, 48_000.0, 12);
        cells.publish(c.snapshot());

        let got = cells.take().unwrap();
        assert_eq!(got.voices, 12);
        assert_eq!(got.click_count, 1);
        assert!((got.max_delta - 0.6).abs() < 1e-5);
        assert_eq!(got.history_len, 1);
        assert!((got.history_cpu_at(0) - 3.5).abs() < 1e-2);
        assert!(cells.take().is_none());
    }
}
