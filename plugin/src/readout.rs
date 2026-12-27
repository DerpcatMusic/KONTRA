//! The header's load readout: the audio thread's CPU and its slowest block,
//! the disk's streaming
//! rate, sample and process memory. Taken twice a second from counters, so
//! a figure is a mean over that span (as v2's `src/ui/mod.rs` meters) and
//! an idle rack reads a steady 0.

use std::time::{Duration, Instant};

#[cfg(test)]
use kontra_host::rack::Rack;
use kontra_protocol::Stats;

const EVERY: Duration = Duration::from_millis(500);
const MB: f64 = 1_048_576.0;

/// What the header shows, and the counters it was taken from.
#[derive(Clone, Debug, Default)]
pub struct Readout {
    at: Option<Instant>,
    busy: (u64, u64),
    read: u64,
    /// Percent of the audio thread's real time spent rendering.
    pub cpu: f64,
    /// The slowest block of the last span, in percent of its own real
    /// time: past 100 the host heard a dropout.
    pub peak: f64,
    /// The slowest block's share of its real time since the last look.
    slowest: f64,
    pub disk_mbs: f64,
    pub cache_mb: u32,
    /// The samples' preloaded pages.
    pub samples_mb: u32,
    /// The whole process; `None` where the platform is not read.
    pub process_mb: Option<u32>,
}

impl Readout {
    /// Takes a new look when half a second passed since the last.
    /// Counts the slowest block of `fresh` stats, once each: every block
    /// counts, not just the one before a look.
    pub fn peak(&mut self, fresh: &Stats, rate: u32) {
        self.slowest = self.slowest.max(fresh.slowest.share(f64::from(rate)));
    }

    #[cfg(test)]
    pub fn sample(&mut self, stats: &Stats, rack: &Rack) {
        let stream = rack.store().stats();
        let pinned_bytes = rack.store().pinned_bytes();
        self.sample_stats(stats, stream, pinned_bytes);
    }

    pub fn sample_stats(
        &mut self,
        stats: &Stats,
        stream: kontra_host::rack::StreamStats,
        pinned_bytes: u64,
    ) {
        let now = Instant::now();
        let since = self.at.map(|t| now - t);
        if since.is_some_and(|s| s < EVERY) {
            return;
        }
        self.at = Some(now);
        let busy = (stats.busy_ns, stats.span_ns);
        let (work, span) = (
            busy.0.saturating_sub(self.busy.0),
            busy.1.saturating_sub(self.busy.1),
        );
        self.busy = busy;
        let load = if span > 0 {
            work as f64 / span as f64 * 100.0
        } else {
            0.0
        };
        let read = stream.bytes_read.saturating_sub(self.read) as f64 / MB;
        self.read = stream.bytes_read;
        let rate = since.map_or(0.0, |s| read / s.as_secs_f64());
        // Eased, as v2's: one preempted block is scheduling, not work.
        self.cpu = settle(self.cpu * 0.5 + load * 0.5, 0.5);
        self.peak = std::mem::take(&mut self.slowest) * 100.0;
        self.disk_mbs = settle(self.disk_mbs * 0.5 + rate * 0.5, 0.05);
        self.cache_mb = mb(stream.cache_bytes);
        self.samples_mb = mb(pinned_bytes);
        self.process_mb = resident().map(mb);
    }

    /// As the header prints it, for redraw detection.
    pub fn shown(&self) -> (i64, i64, i64, u32, Option<u32>) {
        let cpu = self.cpu.round() as i64;
        let peak = self.peak.round() as i64;
        let disk = (self.disk_mbs * 10.0).round() as i64;
        (cpu, peak, disk, self.samples_mb, self.process_mb)
    }
}

fn settle(v: f64, floor: f64) -> f64 {
    if v < floor { 0.0 } else { v }
}

fn mb(bytes: u64) -> u32 {
    u32::try_from(bytes >> 20).unwrap_or(u32::MAX)
}

/// The process's resident / physical-footprint bytes.
#[cfg(target_os = "linux")]
fn resident() -> Option<u64> {
    // `/proc/self/status` reports `VmRSS` directly in kibibytes regardless of
    // host page size (4 KiB x86_64, 16 KiB ARM64/Asahi, 64 KiB ARM64).
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kib: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return kib.checked_mul(1024);
        }
    }
    None
}

#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "macOS physical footprint requires proc_pid_rusage FFI"
)]
fn resident() -> Option<u64> {
    use std::ffi::c_void;

    const RUSAGE_INFO_V2: i32 = 2;

    #[repr(C)]
    struct RusageInfoV2 {
        ri_uuid: [u8; 16],
        ri_user_time: u64,
        ri_system_time: u64,
        ri_pkg_idle_wkups: u64,
        ri_interrupt_wkups: u64,
        ri_pageins: u64,
        ri_wired_size: u64,
        ri_resident_size: u64,
        ri_phys_footprint: u64,
        ri_proc_start_abstime: u64,
        ri_proc_exit_abstime: u64,
        ri_child_user_time: u64,
        ri_child_system_time: u64,
        ri_child_pkg_idle_wkups: u64,
        ri_child_interrupt_wkups: u64,
        ri_child_pageins: u64,
        ri_child_elapsed_abstime: u64,
        ri_diskio_bytesread: u64,
        ri_diskio_byteswritten: u64,
    }

    unsafe extern "C" {
        fn getpid() -> i32;
        fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut c_void) -> i32;
    }

    // SAFETY: `RusageInfoV2` is POD integers; all-zero is valid and matches
    // XNU's `rusage_info_v2` layout for `RUSAGE_INFO_V2`.
    let mut info = unsafe { std::mem::zeroed::<RusageInfoV2>() };
    // SAFETY: `getpid()` returns the current PID and `&mut info` points to a
    // writable `RusageInfoV2` buffer valid for the duration of the call.
    let rc = unsafe {
        proc_pid_rusage(
            getpid(),
            RUSAGE_INFO_V2,
            std::ptr::from_mut(&mut info).cast(),
        )
    };
    if rc == 0 {
        let bytes = if info.ri_phys_footprint > 0 {
            info.ri_phys_footprint
        } else {
            info.ri_resident_size
        };
        (bytes > 0).then_some(bytes)
    } else {
        None
    }
}

#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "Windows working-set readout requires K32GetProcessMemoryInfo FFI"
)]
fn resident() -> Option<u64> {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            ppsmemcounters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    let size = u32::try_from(std::mem::size_of::<ProcessMemoryCounters>()).ok()?;
    let mut counters = ProcessMemoryCounters {
        cb: size,
        ..ProcessMemoryCounters::default()
    };
    // SAFETY: `GetCurrentProcess` returns a valid pseudo-handle requiring no
    // close; `counters` is a writable `ProcessMemoryCounters` of `size` bytes
    // with `cb == size` as required by `K32GetProcessMemoryInfo`.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) };
    (ok != 0 && counters.working_set_size > 0).then_some(counters.working_set_size as u64)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn resident() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_host::rack::{Store, StoreConfig};

    #[test]
    fn the_readout_is_the_audio_threads_mean_load_over_its_span() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (rack, mut audio) = Rack::new(48_000, store, 480);
        // Must work even with detailed stage profiling explicitly off!
        rack.set_perf_profiling(false);
        for _ in 0..100 {
            audio.process(480, &[]);
        }
        let stats = rack.stats().unwrap();
        assert_eq!(stats.span_ns, 1_000_000_000);
        assert!(stats.busy_ns > 0 && stats.busy_ns < stats.span_ns);
        assert_eq!(stats.slowest.frames, 480);
        assert!(stats.slowest.ns > 0 && stats.slowest.share(48_000.0) < 1.0);
        assert_eq!(stats.perf.blocks, 0);
        let mut r = Readout::default();
        let at = |busy_ns, span_ns| Stats {
            busy_ns,
            span_ns,
            ..stats
        };
        r.sample(&at(0, 0), &rack);
        r.at = r.at.map(|t| t - EVERY);
        r.sample(&at(500_000_000, 1_000_000_000), &rack);
        // Eased half way to 50%.
        assert_eq!(r.cpu, 25.0);
        // The slowest block of the span, a fifth of its 10 ms.
        let slow = kontra_protocol::Slowest {
            ns: 2_000_000,
            frames: 480,
        };
        let slow = Stats {
            slowest: slow,
            ..at(500_000_000, 1_000_000_000)
        };
        r.peak(&slow, 48_000);
        r.at = r.at.map(|t| t - EVERY);
        r.sample(&slow, &rack);
        assert!((r.peak - 20.0).abs() < 1e-9, "{}", r.peak);
        // No fresh stats since: the next span shows no peak, though the
        // editor still holds the last stats.
        r.at = r.at.map(|t| t - EVERY);
        r.sample(&slow, &rack);
        assert_eq!(r.peak, 0.0);
        assert_eq!(r.cache_mb, 128);
        if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            assert!(r.process_mb.is_some_and(|m| m > 0));
        }
    }

    #[test]
    fn resident_reports_positive_bytes_on_supported_platforms() {
        let bytes = resident();
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        assert!(
            bytes.is_some_and(|b| b > 0),
            "expected resident() > 0 bytes, got {bytes:?}"
        );
        #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
        assert_eq!(bytes, None);
    }

    #[test]
    fn cpu_and_peak_rise_under_load_and_decay_cleanly_to_idle_when_voices_stop() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (rack, _audio) = Rack::new(48_000, store, 256);
        let mut r = Readout::default();
        let block_span_ns = 500_000_000u64; // 500 ms per 2 Hz housekeeping window
        let mut busy_acc = 0u64;
        let mut span_acc = 0u64;

        // Baseline sample at t = 0.
        r.sample(&Stats::default(), &rack);

        // Phase 1: heavy active audio load (~60% mean CPU, 75% peak block).
        for _ in 0..4 {
            busy_acc += 300_000_000; // 60% of 500 ms
            span_acc += block_span_ns;
            let s = Stats {
                busy_ns: busy_acc,
                span_ns: span_acc,
                slowest: kontra_protocol::Slowest {
                    ns: 4_000_000, // 75% of 5.333 ms (256 @ 48 kHz)
                    frames: 256,
                },
                ..Stats::default()
            };
            r.peak(&s, 48_000);
            r.at = r.at.map(|t| t - EVERY);
            r.sample(&s, &rack);
        }
        assert!(
            r.cpu > 50.0 && r.cpu <= 60.0,
            "CPU should rise near 60% under load, got {}",
            r.cpu
        );
        assert!(
            r.peak > 70.0,
            "Peak should reflect slowest active block, got {}",
            r.peak
        );

        // Phase 2: voices stop -> 2 Hz housekeeping ticks continue with ~0.1% idle load.
        // CPU and Peak must decay smoothly back down to 0% (settled below 0.5%) instead
        // of freezing at the last active reading.
        let mut prev_cpu = r.cpu;
        for step in 0..10 {
            busy_acc += 500_000; // 0.1% of 500 ms
            span_acc += block_span_ns;
            let s = Stats {
                busy_ns: busy_acc,
                span_ns: span_acc,
                slowest: kontra_protocol::Slowest {
                    ns: 5_000, // ~0.09% of 5.333 ms
                    frames: 256,
                },
                ..Stats::default()
            };
            r.peak(&s, 48_000);
            r.at = r.at.map(|t| t - EVERY);
            r.sample(&s, &rack);
            assert!(
                r.cpu <= prev_cpu,
                "step {step}: CPU must monotonically decay when voices stop ({} -> {})",
                prev_cpu,
                r.cpu
            );
            prev_cpu = r.cpu;
        }
        assert_eq!(r.cpu, 0.0, "CPU should settle cleanly to 0% at <0.5% idle");
        assert!(
            r.peak < 0.2,
            "Peak should decay cleanly to idle (~0.09%), got {}",
            r.peak
        );
    }
}
