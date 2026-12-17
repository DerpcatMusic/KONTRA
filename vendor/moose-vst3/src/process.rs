//! Audio block processing, latency and tail on [`Vst3Instance`].

use crate::backend::{ProcessArgs, Vst3Block, Vst3NativeEvent};
use crate::instance::{Vst3Instance, Vst3Scratch};
use crate::lifecycle::vst3_process_mode;

use moose_core::bus_routing::{BusActivation, BusRouting, MAX_AUDIO_BUSES};
use moose_core::cast::{len_u32, sample_pos_i64};
use moose_core::chunked_process::{ChunkedProcess, process_chunked_with_bus_routing_and_catalog};
use moose_core::events::TransportInfo;
use moose_core::export::PluginExport;
use moose_core::host_queue::HostSignal;
use moose_core::process::ProcessStatus;
use moose_core::rt::{RtSection, audit};
use moose_core::wrapper::{apply_queued_state, run_audio_block_latched};
use moose_params::Params;
use moose_params::sample::Sample;
use std::sync::atomic::Ordering;

impl<P: PluginExport> Vst3Instance<P> {
    /// Shared audio process body generic over the host wire precision `H` (`f32` or `f64`).
    ///
    /// # Safety
    /// Channel pointers in `args.inputs` / `args.outputs` must be valid for
    /// `args.num_frames` samples of `H`.
    #[allow(clippy::too_many_lines)]
    pub(crate) unsafe fn process_block<H: Sample>(
        &self,
        audio: &mut Vst3Scratch<P>,
        args: &mut ProcessArgs<'_>,
    ) -> bool {
        let nf = args.num_frames as usize;
        let num_input_channels = len_u32(args.inputs.len());
        let num_output_channels = len_u32(args.outputs.len());
        let inputs: *const *const H = args.inputs.as_ptr().cast();
        let outputs: *mut *mut H = args.outputs.as_mut_ptr().cast();

        // SAFETY: The caller guarantees every non-null channel pointer in `args` is valid for
        // `num_frames` samples of `H` and stays exclusive for this call. Each dereference below
        // stays inside `num_input_channels`/`num_output_channels` and `num_frames`.
        let ok = run_audio_block_latched::<P, ()>(&self.panic_latch, "VST3", || unsafe {
            let num_frames = nf;

            if !audio.prepared || self.panic_latch.is_failed() {
                for ch in 0..num_output_channels as usize {
                    let ptr = *outputs.add(ch);
                    if !ptr.is_null() {
                        std::ptr::write_bytes(ptr, 0, num_frames);
                    }
                }
                audio.event_list.clear();
                audio.output_events.clear();
                audio.output_events.clear_overflow();
                return;
            }

            // Strictly wait-free plugin entry.
            self.processing.store(true, Ordering::Release);
            let Some(mut plugin) = self.plugin.try_enter() else {
                for ch in 0..num_output_channels as usize {
                    let ptr = *outputs.add(ch);
                    if !ptr.is_null() {
                        std::ptr::write_bytes(ptr, 0, num_frames);
                    }
                }
                audio.event_list.clear();
                audio.output_events.clear();
                audio.output_events.clear_overflow();
                return;
            };

            self.pending_state.record_audio_block();
            if apply_queued_state(&mut *plugin, &self.pending_state).is_some_and(|r| r.is_ok()) {
                self.host_queue.signal(HostSignal::PARAM_RESCAN);
            }

            let _rt = RtSection::enter();
            let scr = &mut *audio;

            debug_assert_eq!(scr.input_num_frames as usize, num_frames);
            debug_assert!(
                num_frames <= scr.max_block_size,
                "host violated VST3 contract: process() got {num_frames} frames \
                 but setupProcessing declared max {}",
                scr.max_block_size
            );
            let mut audio_buffer = scr.scratch.build(
                inputs,
                outputs,
                num_input_channels,
                num_output_channels,
                len_u32(num_frames),
                P::supports_in_place(),
            );
            let mut bus_routing = BusRouting::new();
            debug_assert!(args.in_bus_channels.len() <= MAX_AUDIO_BUSES);
            for (index, &channels) in args.in_bus_channels.iter().enumerate() {
                let pushed = bus_routing.push_input(
                    channels,
                    if args.in_bus_active & (1_u32 << index) == 0 {
                        BusActivation::Inactive
                    } else {
                        BusActivation::Active
                    },
                );
                debug_assert!(pushed);
            }
            debug_assert!(args.out_bus_channels.len() <= MAX_AUDIO_BUSES);
            for (index, &channels) in args.out_bus_channels.iter().enumerate() {
                let pushed = bus_routing.push_output(
                    channels,
                    if args.out_bus_active & (1_u32 << index) == 0 {
                        BusActivation::Inactive
                    } else {
                        BusActivation::Active
                    },
                );
                debug_assert!(pushed);
            }

            scr.event_list.ensure_sorted_by_offset();

            let transport = match args.transport {
                None => TransportInfo::default(),
                Some(t) => TransportInfo {
                    playing: t.playing,
                    recording: t.recording,
                    tempo: t.tempo,
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    time_sig_num: t.time_sig_num as u8,
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    time_sig_den: t.time_sig_den as u8,
                    position_samples: sample_pos_i64(t.position_samples),
                    position_seconds: if scr.sample_rate > 0.0 {
                        t.position_samples / scr.sample_rate
                    } else {
                        0.0
                    },
                    position_beats: t.position_beats,
                    bar_start_beats: t.bar_start_beats,
                    loop_active: t.cycle_active,
                    loop_start_beats: t.cycle_start_beats,
                    loop_end_beats: t.cycle_end_beats,
                },
            };

            scr.output_events.clear();
            scr.output_events.clear_overflow();
            self.transport_slot.write(&transport);

            let mut transport_snap = transport;
            let chunk_args = ChunkedProcess {
                events: &scr.event_list,
                sub_event_scratch: &mut scr.sub_event_scratch,
                transport: &mut transport_snap,
                sample_rate: scr.sample_rate,
                process_mode: vst3_process_mode(args.process_mode),
                output_events: &mut scr.output_events,
                params_fn: None,
                meters_fn: None,
                latency_change_request: None,
                param_infos: &self.param_infos,
                automation: self.automation,
            };
            let status = process_chunked_with_bus_routing_and_catalog(
                &mut *plugin,
                self.params_arc.as_ref() as &dyn Params,
                &mut audio_buffer,
                chunk_args,
                bus_routing,
                &self.param_infos,
            );
            scr.output_events.ensure_sorted_by_offset();
            let _ = audio_buffer;
            scr.scratch
                .finish_widening(outputs, num_output_channels, len_u32(num_frames));

            if std::mem::take(&mut scr.param_changed_this_block) && self.feedback.has_waker() {
                self.host_queue
                    .signal(moose_core::host_queue::HostSignal::EDITOR_WAKE);
            }

            // VST3 has no per-block `ProcessStatus` return code; `IAudioProcessor::getTailSamples`
            // returning `kInfiniteTail` (`0xFFFF_FFFF`) is the only mechanism that stops hosts
            // (e.g. FL Studio Smart Disable) from suspending a plugin that returned
            // `ProcessStatus::KeepAlive`. Publish tail atomically and wait-free from the audio
            // thread because VST3 hosts query `getTailSamples` directly without a host-callback
            // notification.
            let effective_tail = match status {
                ProcessStatus::KeepAlive => vst3::Steinberg::Vst::kInfiniteTail,
                _ => plugin.tail(),
            };
            self.delay
                .observe_latency_and_signal(plugin.latency(), &self.host_queue);
            self.delay.publish_tail(effective_tail);
        })
        .is_some();

        if !ok {
            // SAFETY: Same contract: each non-null output channel holds `nf` writable samples, so
            // zeroing them stays in bounds.
            unsafe {
                for ch in 0..num_output_channels as usize {
                    let ptr = *outputs.add(ch);
                    if !ptr.is_null() {
                        std::ptr::write_bytes(ptr, 0, nf);
                    }
                }
            }
            audio.event_list.clear();
            audio.output_events.clear();
            audio.output_events.clear_overflow();
            audio.param_changed_this_block = false;
        }
        ok
    }
}

/// One audio block's exclusive handle: the audio-state guard is taken once
/// in [`Vst3Instance::audio_block_impl`] and every ingest, render and emit
/// step of the block goes through it.
pub(crate) struct InstanceBlock<'a, P: PluginExport> {
    pub(crate) inst: &'a Vst3Instance<P>,
    pub(crate) audio: &'a mut Vst3Scratch<P>,
}

impl<P: PluginExport> Vst3Instance<P> {
    /// Run one block under a single wait-free `try_enter` of the audio state.
    /// `None` without calling `f` when another thread (a host overlapping a
    /// lifecycle call with `process`) holds it: the whole block is skipped, so
    /// no step ever mixes this block's events with another call's state.
    pub(crate) fn audio_block_impl<R>(
        &self,
        num_frames: u32,
        f: impl FnOnce(&mut InstanceBlock<'_, P>) -> R,
    ) -> Option<R> {
        let mut audio = self.audio.try_enter()?;
        Self::begin_input_events_impl(&mut audio, num_frames);
        Some(f(&mut InstanceBlock {
            inst: self,
            audio: &mut audio,
        }))
    }
}

impl<P: PluginExport> Vst3Block for InstanceBlock<'_, P> {
    fn push_input_event(&mut self, event: &Vst3NativeEvent, data: Option<&[u8]>) -> u32 {
        Vst3Instance::<P>::push_input_event_impl(self.audio, event, data)
    }

    fn push_param_change(
        &mut self,
        id: u32,
        sample_offset: i32,
        plain: f64,
        from_offset: i32,
        from_plain: f64,
    ) -> bool {
        self.inst.push_param_change_impl(
            self.audio,
            id,
            sample_offset,
            plain,
            from_offset,
            from_plain,
        )
    }

    unsafe fn process_f32(&mut self, args: &mut ProcessArgs<'_>) -> bool {
        // SAFETY: `process_f32`'s contract is `process_block`'s.
        unsafe { self.inst.process_block::<f32>(self.audio, args) }
    }

    unsafe fn process_f64(&mut self, args: &mut ProcessArgs<'_>) -> bool {
        // SAFETY: `process_f64`'s contract is `process_block`'s.
        unsafe { self.inst.process_block::<f64>(self.audio, args) }
    }

    fn begin_output_events(&mut self) {
        self.inst.begin_output_events_impl(self.audio);
    }

    fn next_output_event(&mut self, out: &mut Vst3NativeEvent) -> u32 {
        Vst3Instance::<P>::next_output_event_impl(self.audio, out)
    }

    fn commit_output_event(&mut self) {
        Vst3Instance::<P>::commit_output_event_impl(self.audio);
    }

    fn finish_output_events(&mut self, status: u32) {
        Vst3Instance::<P>::finish_output_events_impl(self.audio, status);
    }

    fn for_each_output_param(&mut self, f: &mut dyn FnMut(u32, i32, f64) -> bool) {
        for (id, offset, value) in self.inst.output_params_impl(self.audio) {
            if !f(id, offset, value) {
                return;
            }
        }
    }
}

/// Test-only smoke helper for the `rt-paranoid` CI gate: drives a few
/// real process blocks through this wrapper's per-block glue via
/// [`Vst3Instance::process_block`], returning the steady-state audio-thread
/// allocation count (0 = clean). Not public API.
#[doc(hidden)]
#[must_use]
pub fn rt_paranoid_smoke<P: PluginExport>() -> u32 {
    const FRAMES: u32 = 512;
    const CH: u32 = 2;
    let frames = FRAMES as usize;

    let inst = Vst3Instance::<P>::create(moose_core::info::HostIdentity::new(
        moose_core::info::HostFormat::Vst3,
    ))
    .expect("vst3 smoke: create returned None (plugin construction failed)");
    assert!(inst.prepare_impl(48_000.0, FRAMES, 0));

    let in_left = vec![0.5f32; frames];
    let in_right = vec![0.5f32; frames];
    let mut out_left = vec![0f32; frames];
    let mut out_right = vec![0f32; frames];
    let in_ptrs = [
        in_left.as_ptr().cast::<std::ffi::c_void>(),
        in_right.as_ptr().cast::<std::ffi::c_void>(),
    ];
    let mut out_ptrs = [
        out_left.as_mut_ptr().cast::<std::ffi::c_void>(),
        out_right.as_mut_ptr().cast::<std::ffi::c_void>(),
    ];
    let bus_channels = [CH];

    let mut count = 0;
    for _ in 0..3 {
        let ((), n) = audit(|| {
            let mut args = ProcessArgs {
                inputs: &in_ptrs,
                outputs: &mut out_ptrs,
                in_bus_channels: &bus_channels,
                in_bus_active: 1,
                out_bus_channels: &bus_channels,
                out_bus_active: 1,
                num_frames: FRAMES,
                transport: None,
                process_mode: 0,
            };
            let _ = inst.audio_block_impl(FRAMES, |block| {
                // SAFETY: `in_ptrs` / `out_ptrs` point to valid `FRAMES`-sample `f32` buffers.
                unsafe { block.process_f32(&mut args) }
            });
        });
        count = n;
    }

    assert!(
        out_left.iter().any(|s| s.abs() > 0.0),
        "vst3 smoke: process did not run (output stayed zero)"
    );
    count
}

#[cfg(test)]
mod tail_tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use moose_core::buffer::AudioBuffer;
    use moose_core::bus::BusLayout;
    use moose_core::config::AudioConfig;
    use moose_core::events::EventList;
    use moose_core::export::PluginExport;
    use moose_core::info::PluginInfo;
    use moose_core::meters::MeterStore;
    use moose_core::plugin::PluginRuntime;
    use moose_core::process::{ProcessContext, ProcessStatus};
    use moose_core::snapshot::SnapshotSlot;
    use moose_params::DynamicParams;
    use vst3::Steinberg::Vst::kInfiniteTail;

    use crate::backend::{ProcessArgs, Vst3Backend, Vst3Block};
    use crate::instance::Vst3Instance;

    static TAIL_MODE_KEEP_ALIVE: AtomicBool = AtomicBool::new(false);
    static REPORTED_TAIL: AtomicU32 = AtomicU32::new(0);

    struct TailTestPlugin {
        params: Arc<DynamicParams<1>>,
        meters: Arc<MeterStore>,
        snapshot: Arc<SnapshotSlot>,
    }

    impl PluginRuntime for TailTestPlugin {
        type Sample = f32;

        fn info() -> PluginInfo {
            crate::host_value_fixture::TestPlugin::info()
        }

        fn bus_layouts() -> Vec<BusLayout> {
            vec![BusLayout::stereo()]
        }

        fn reset(&mut self, _config: &AudioConfig) {}

        fn tail(&self) -> u32 {
            REPORTED_TAIL.load(Ordering::SeqCst)
        }

        fn process(
            &mut self,
            buffer: &mut AudioBuffer<f32>,
            _events: &EventList,
            _ctx: &mut ProcessContext<'_>,
        ) -> ProcessStatus {
            for ch in 0..buffer.num_output_channels() {
                buffer.output(ch).fill(0.0);
            }
            if TAIL_MODE_KEEP_ALIVE.load(Ordering::SeqCst) {
                ProcessStatus::KeepAlive
            } else {
                ProcessStatus::Normal
            }
        }
    }

    impl PluginExport for TailTestPlugin {
        type Params = DynamicParams<1>;

        fn create() -> Self {
            Self {
                params: Arc::new(DynamicParams::new()),
                meters: MeterStore::new(),
                snapshot: SnapshotSlot::new(),
            }
        }

        fn params(&self) -> &Self::Params {
            &self.params
        }

        fn params_arc(&self) -> Arc<Self::Params> {
            Arc::clone(&self.params)
        }

        fn meter_store(&self) -> Arc<MeterStore> {
            Arc::clone(&self.meters)
        }

        fn snapshot_slot(&self) -> Arc<SnapshotSlot> {
            Arc::clone(&self.snapshot)
        }
    }

    fn run_block(inst: &Vst3Instance<TailTestPlugin>) {
        let in_l = [0.0f32; 16];
        let in_r = [0.0f32; 16];
        let mut out_l = [0.0f32; 16];
        let mut out_r = [0.0f32; 16];
        let in_ptrs = [
            in_l.as_ptr().cast::<std::ffi::c_void>(),
            in_r.as_ptr().cast::<std::ffi::c_void>(),
        ];
        let mut out_ptrs = [
            out_l.as_mut_ptr().cast::<std::ffi::c_void>(),
            out_r.as_mut_ptr().cast::<std::ffi::c_void>(),
        ];
        let bus_channels = [2u32];
        let mut args = ProcessArgs {
            inputs: &in_ptrs,
            outputs: &mut out_ptrs,
            in_bus_channels: &bus_channels,
            in_bus_active: 1,
            out_bus_channels: &bus_channels,
            out_bus_active: 1,
            num_frames: 16,
            transport: None,
            process_mode: 0,
        };
        assert!(
            inst.audio_block_impl(16, |block| {
                // SAFETY: `in_ptrs` and `out_ptrs` point to valid 16-sample `f32` buffers.
                unsafe { block.process_f32(&mut args) }
            })
            .unwrap_or(false)
        );
    }

    #[test]
    fn keep_alive_and_infinite_tail_report_vst3_k_infinite_tail() {
        // 1. Plugin declaring `u32::MAX` tail preserves `kInfiniteTail` (`0xFFFF_FFFF`).
        TAIL_MODE_KEEP_ALIVE.store(false, Ordering::SeqCst);
        REPORTED_TAIL.store(u32::MAX, Ordering::SeqCst);
        let inst_inf = Vst3Instance::<TailTestPlugin>::create(crate::lifecycle::vst3_test_host())
            .expect("create");
        assert!(inst_inf.prepare_impl(48_000.0, 64, 0));
        assert_eq!(inst_inf.get_tail(), kInfiniteTail);
        assert_eq!(kInfiniteTail, 0xFFFF_FFFF);

        // 2. Plugin with `tail() == 0` returning `ProcessStatus::KeepAlive` immediately publishes
        //    `kInfiniteTail` without waiting for a UI-thread drain, and restores `0` once it
        //    returns `ProcessStatus::Normal`.
        REPORTED_TAIL.store(0, Ordering::SeqCst);
        TAIL_MODE_KEEP_ALIVE.store(false, Ordering::SeqCst);
        let inst = Vst3Instance::<TailTestPlugin>::create(crate::lifecycle::vst3_test_host())
            .expect("create");
        assert!(inst.prepare_impl(48_000.0, 64, 0));
        assert_eq!(inst.get_tail(), 0);

        TAIL_MODE_KEEP_ALIVE.store(true, Ordering::SeqCst);
        run_block(&inst);
        assert_eq!(
            inst.get_tail(),
            kInfiniteTail,
            "ProcessStatus::KeepAlive must report VST3 kInfiniteTail so Smart Disable never suspends the plugin"
        );

        TAIL_MODE_KEEP_ALIVE.store(false, Ordering::SeqCst);
        run_block(&inst);
        assert_eq!(
            inst.get_tail(),
            0,
            "returning ProcessStatus::Normal restores plugin.tail()"
        );
    }
}
