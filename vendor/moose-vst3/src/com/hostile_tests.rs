//! A hostile host: calls that break the VST3 contract, or that a correct
//! wrapper must survive. Each test fails on the code before the fix it names.

use super::*;
use crate::instance::{EditorScaleState, Vst3Instance};
use moose_test_fixtures::host_value_fixture::TestPlugin;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

const FRAMES: i32 = 16;

fn stereo_out(_: u32, output: bool, bus: u32) -> u32 {
    if output && bus == 0 { 2 } else { 0 }
}

fn stereo_out_desc() -> PluginDescriptor {
    PluginDescriptor {
        num_outputs: 2,
        max_outputs: 2,
        output_bus_kinds: vec![0],
        ..descriptor()
    }
}

fn setup(com: &Component) -> tresult {
    let mut setup = ProcessSetup {
        processMode: 0,
        symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
        maxSamplesPerBlock: FRAMES,
        sampleRate: 48_000.0,
    };
    // SAFETY: `com` is live and `setup` is a local.
    unsafe { com.setupProcessing(&raw mut setup) }
}

/// A stereo output block the host owns; `data` points into `self`, so the
/// value must stay where it is while `data` is used.
struct Block {
    samples: [[f32; FRAMES as usize]; 2],
    channels: [*mut f32; 2],
    bus: AudioBusBuffers,
    data: ProcessData,
}

impl Block {
    fn new() -> Box<Self> {
        // SAFETY: `AudioBusBuffers` and `ProcessData` are plain-old-data SDK structs (integers and
        // raw pointers), so all-zero is a valid value.
        let mut b = Box::new(unsafe {
            Self {
                samples: [[1.0; FRAMES as usize]; 2],
                channels: [std::ptr::null_mut(); 2],
                bus: std::mem::zeroed(),
                data: std::mem::zeroed(),
            }
        });
        let [l, r] = &mut b.samples;
        b.channels = [l.as_mut_ptr(), r.as_mut_ptr()];
        b.bus.numChannels = 2;
        b.bus.__field0.channelBuffers32 = b.channels.as_mut_ptr();
        b.data.symbolicSampleSize = SymbolicSampleSizes_::kSample32 as i32;
        b.data.numSamples = FRAMES;
        b.data.numOutputs = 1;
        b.data.outputs = &raw mut b.bus;
        b
    }
}

// --- Parameter-change host objects ----------------------------------------

struct Queue {
    id: u32,
    points: Vec<(i32, f64)>,
    added: std::sync::Mutex<Vec<(i32, f64)>>,
}
impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}
impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id
    }
    unsafe fn getPointCount(&self) -> i32 {
        self.points.len() as i32
    }
    unsafe fn getPoint(&self, index: i32, offset: *mut i32, value: *mut f64) -> tresult {
        let Some(&(o, v)) = self.points.get(index as usize) else {
            return kResultFalse;
        };
        // SAFETY: The component passes writable `offset` / `value` slots.
        unsafe {
            offset.write(o);
            value.write(v);
        }
        kResultOk
    }
    unsafe fn addPoint(&self, offset: i32, value: f64, index: *mut i32) -> tresult {
        let mut added = self.added.lock().unwrap();
        added.push((offset, value));
        // SAFETY: The component passes a writable index slot.
        unsafe { index.write(added.len() as i32 - 1) };
        kResultOk
    }
}

/// Input changes (`queues`) or an output list that grows on `addParameterData`.
struct Changes(std::sync::Mutex<Vec<ComWrapper<Queue>>>);
impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}
impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> i32 {
        self.0.lock().unwrap().len() as i32
    }
    unsafe fn getParameterData(&self, index: i32) -> *mut IParamValueQueue {
        self.0
            .lock()
            .unwrap()
            .get(index as usize)
            .and_then(ComWrapper::as_com_ref::<IParamValueQueue>)
            .map_or(std::ptr::null_mut(), |q| q.as_ptr())
    }
    unsafe fn addParameterData(
        &self,
        id: *const ParamID,
        index: *mut i32,
    ) -> *mut IParamValueQueue {
        let mut queues = self.0.lock().unwrap();
        // SAFETY: The component passes a readable id and a writable index.
        let id = unsafe { *id };
        let at = queues.iter().position(|q| q.id == id).unwrap_or_else(|| {
            queues.push(ComWrapper::new(Queue {
                id,
                points: Vec::new(),
                added: std::sync::Mutex::new(Vec::new()),
            }));
            queues.len() - 1
        });
        // SAFETY: as above.
        unsafe { index.write(at as i32) };
        queues[at]
            .as_com_ref::<IParamValueQueue>()
            .map_or(std::ptr::null_mut(), |q| q.as_ptr())
    }
}

fn changes(queues: &[(u32, &[(i32, f64)])]) -> ComWrapper<Changes> {
    ComWrapper::new(Changes(std::sync::Mutex::new(
        queues
            .iter()
            .map(|&(id, points)| {
                ComWrapper::new(Queue {
                    id,
                    points: points.to_vec(),
                    added: std::sync::Mutex::new(Vec::new()),
                })
            })
            .collect(),
    )))
}

fn changes_ptr(c: &ComWrapper<Changes>) -> *mut IParameterChanges {
    c.as_com_ref::<IParameterChanges>().unwrap().as_ptr()
}

// --- 1. String128 is read in bounds ----------------------------------------

mod string128 {
    use super::*;

    static PARSED_UNITS: AtomicUsize = AtomicUsize::new(0);

    #[derive(Default)]
    struct B;
    impl Vst3Backend for B {
        fn param_parse(&self, _: u32, text: &str) -> Option<f64> {
            PARSED_UNITS.store(text.encode_utf16().count(), SeqCst);
            Some(0.0)
        }
    }

    /// A host `String128` with no terminator, followed by more text in
    /// readable memory (so reading past it is observable, not UB).
    #[repr(C)]
    struct Unterminated {
        string: String128,
        beyond: [TChar; 129],
    }

    #[test]
    fn unterminated_string128_is_read_to_128_units_not_past_them() {
        let params = vec![ParamDescriptor {
            id: 7,
            ..ParamDescriptor::default()
        }];
        let com = component(registration::<B>(descriptor(), params));
        let mut text = Unterminated {
            string: [u16::from(b'a'); 128],
            beyond: [u16::from(b'b'); 129],
        };
        text.beyond[128] = 0;
        let mut normalized = -1.0;
        assert_eq!(
            // SAFETY: `com` is live; `text` holds 128 units then more readable units.
            unsafe { com.getParamValueByString(7, text.string.as_mut_ptr(), &raw mut normalized) },
            kResultOk
        );
        assert_eq!(PARSED_UNITS.load(SeqCst), 128);
    }
}

// --- 2. Configuration is refused while active or processing ---------------

mod contract {
    use super::*;

    /// Renders and returns.
    #[derive(Default)]
    struct Plain;
    impl Vst3Backend for Plain {
        fn audio_block(&self, _: u32, block: &mut dyn FnMut(&mut dyn Vst3Block)) -> bool {
            block(&mut ());
            true
        }
    }

    /// Parks its first block until released, to hold a `process` open. Only
    /// the test that arms it uses this backend, so no other test's block can
    /// take its channels.
    static PARK: std::sync::Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>> =
        std::sync::Mutex::new(None);

    #[derive(Default)]
    struct Parking;
    impl Vst3Backend for Parking {
        fn audio_block(&self, _: u32, block: &mut dyn FnMut(&mut dyn Vst3Block)) -> bool {
            block(&mut Parking);
            true
        }
    }
    impl Vst3Block for Parking {
        unsafe fn process_f32(&mut self, _: &mut ProcessArgs<'_>) -> bool {
            // Take, then release the lock before blocking: never hold a
            // guard across `recv` (an `if let` scrutinee temporary lives
            // through the whole then-block).
            let park = PARK.lock().unwrap().take();
            if let Some((entered, release)) = park {
                entered.send(()).unwrap();
                release.recv().unwrap();
            }
            true
        }
    }

    fn stereo<B: Vst3Backend + Default>() -> &'static Registration {
        registration_with(stereo_out_desc(), boxed::<B>, stereo_out, Vec::new())
    }

    fn arrange(com: &Component) -> tresult {
        let mut stereo: SpeakerArrangement = SpeakerArr::kStereo;
        // SAFETY: `com` is live and `stereo` is a local array of one.
        unsafe { com.setBusArrangements(std::ptr::null_mut(), 0, &raw mut stereo, 1) }
    }

    #[test]
    fn setup_and_arrangements_are_refused_while_active_and_process_while_inactive() {
        let com = component(stereo::<Plain>());
        assert_eq!(setup(&com), kResultOk);
        assert_eq!(arrange(&com), kResultOk);
        let mut block = Block::new();
        // SAFETY: `com` is live; `block.data` points into `block`.
        assert_eq!(unsafe { com.process(&raw mut block.data) }, kResultFalse);
        assert_eq!(block.samples[0][0], 1.0, "inactive process touched nothing");

        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.setActive(1) }, kResultOk);
        assert_eq!(setup(&com), kResultFalse);
        assert_eq!(arrange(&com), kResultFalse);
        // SAFETY: as above.
        assert_eq!(unsafe { com.process(&raw mut block.data) }, kResultOk);

        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.setActive(0) }, kResultOk);
        assert_eq!(setup(&com), kResultOk);
        assert_eq!(arrange(&com), kResultOk);
    }

    #[test]
    fn setup_is_refused_while_a_block_is_still_running_after_deactivation() {
        let com = component(stereo::<Parking>());
        assert_eq!(setup(&com), kResultOk);
        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.setActive(1) }, kResultOk);
        let processor = com.to_com_ptr::<IAudioProcessor>().unwrap();
        let raw = processor.as_ptr() as usize;

        let (entered_tx, entered) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        *PARK.lock().unwrap() = Some((entered_tx, release_rx));
        let audio = std::thread::spawn(move || {
            let mut block = Block::new();
            // SAFETY: `raw` is a live `IAudioProcessor` the test keeps alive until `join`.
            let processor = unsafe { ComRef::from_raw(raw as *mut IAudioProcessor) }.unwrap();
            // SAFETY: as above; `block.data` points into `block`.
            unsafe { processor.process(&raw mut block.data) }
        });
        entered.recv_timeout(Duration::from_secs(5)).unwrap();

        // A second, overlapping `process` must not share the block's scratch.
        let mut other = Block::new();
        // SAFETY: `com` is live; `other.data` points into `other`.
        assert_eq!(unsafe { com.process(&raw mut other.data) }, kResultFalse);
        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.setActive(0) }, kResultOk);
        assert_eq!(
            setup(&com),
            kResultFalse,
            "the running block still owns scratch"
        );

        release.send(()).unwrap();
        assert_eq!(audio.join().unwrap(), kResultOk);
        assert_eq!(setup(&com), kResultOk);
    }
}

// --- 3. One guard per block: an overlap skips the whole block -------------

mod single_guard {
    use super::*;

    struct Shared(Arc<Vst3Instance<TestPlugin>>);
    impl Vst3Backend for Shared {
        fn prepare(&self, rate: f64, frames: u32, mode: i32) -> bool {
            self.0.prepare(rate, frames, mode)
        }
        fn audio_block(&self, frames: u32, block: &mut dyn FnMut(&mut dyn Vst3Block)) -> bool {
            self.0.audio_block(frames, block)
        }
        fn param_get_value(&self, id: u32) -> f64 {
            self.0.param_get_value(id)
        }
        fn param_set_value(&self, id: u32, value: f64) {
            self.0.param_set_value(id, value);
        }
        fn param_denormalize(&self, id: u32, normalized: f64) -> f64 {
            self.0.param_denormalize(id, normalized)
        }
    }

    static INSTANCE: std::sync::Mutex<Option<Arc<Vst3Instance<TestPlugin>>>> =
        std::sync::Mutex::new(None);

    fn make() -> Box<dyn Vst3Backend> {
        let inst = Arc::new(
            Vst3Instance::<TestPlugin>::create(crate::lifecycle::vst3_test_host()).expect("create"),
        );
        *INSTANCE.lock().unwrap() = Some(Arc::clone(&inst));
        Box::new(Shared(inst))
    }

    #[test]
    fn overlapping_lifecycle_call_skips_the_whole_block_without_blocking() {
        let reg = registration_with(stereo_out_desc(), make, stereo_out, Vec::new());
        let com = component(reg);
        let inst = INSTANCE.lock().unwrap().take().expect("instance");
        assert_eq!(setup(&com), kResultOk);
        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.setActive(1) }, kResultOk);
        let id = inst.param_infos.iter().next().expect("a parameter").id;
        let before = inst.param_get_value(id);

        // A lifecycle call (e.g. `prepare` on another thread) holds the audio state.
        let held = inst.audio.enter();
        let processor = com.to_com_ptr::<IAudioProcessor>().unwrap();
        let raw = processor.as_ptr() as usize;
        let (done_tx, done) = mpsc::channel();
        let audio = std::thread::spawn(move || {
            let input = changes(&[(id, &[(2, 0.25), (9, 0.75)])]);
            let mut block = Block::new();
            block.data.inputParameterChanges = changes_ptr(&input);
            // SAFETY: `raw` is a live `IAudioProcessor` kept alive until `join`; `block.data`
            // points into `block`.
            let result = unsafe {
                ComRef::from_raw(raw as *mut IAudioProcessor)
                    .unwrap()
                    .process(&raw mut block.data)
            };
            done_tx.send(()).unwrap();
            (result, block.samples)
        });
        let finished = done.recv_timeout(Duration::from_secs(5));
        drop(held);
        let (result, samples) = audio.join().unwrap();
        finished.expect("process blocked on the held audio state");
        assert_eq!(result, kResultOk);
        assert!(
            samples.iter().flatten().all(|&s| s == 0.0),
            "skipped block is silent"
        );

        // Nothing of the skipped block reached the plugin's event list...
        assert!(inst.audio.enter().event_list.is_empty());
        // ...but the host's final value still landed.
        let expected = inst.param_denormalize(id, 0.75);
        assert_ne!(before, expected);
        assert_eq!(inst.param_get_value(id), expected);
    }
}

// --- 4. Output parameters go out in one pass ------------------------------

mod output_params {
    use super::*;

    const COUNT: u32 = 4096;
    static PASSES: AtomicU32 = AtomicU32::new(0);

    #[derive(Default)]
    struct B;
    impl Vst3Backend for B {
        fn audio_block(&self, _: u32, block: &mut dyn FnMut(&mut dyn Vst3Block)) -> bool {
            block(&mut B);
            true
        }
    }
    impl Vst3Block for B {
        fn for_each_output_param(&mut self, f: &mut dyn FnMut(u32, i32, f64) -> bool) {
            PASSES.fetch_add(1, SeqCst);
            for i in 0..COUNT {
                if !f(
                    i,
                    (i % FRAMES as u32) as i32,
                    f64::from(i) / f64::from(COUNT),
                ) {
                    return;
                }
            }
        }
    }

    #[test]
    fn every_output_param_is_written_in_a_single_pass() {
        let com = component(registration_with(
            stereo_out_desc(),
            boxed::<B>,
            stereo_out,
            Vec::new(),
        ));
        assert_eq!(setup(&com), kResultOk);
        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.setActive(1) }, kResultOk);
        let out = changes(&[]);
        let mut block = Block::new();
        block.data.outputParameterChanges = changes_ptr(&out);
        // SAFETY: `com` is live; `block.data` points into `block`.
        assert_eq!(unsafe { com.process(&raw mut block.data) }, kResultOk);
        assert_eq!(PASSES.load(SeqCst), 1);
        let queues = out.0.lock().unwrap();
        assert_eq!(queues.len(), COUNT as usize);
        for (i, q) in queues.iter().enumerate() {
            assert_eq!(q.id, i as u32);
            assert_eq!(q.added.lock().unwrap().len(), 1);
        }
    }
}

// --- 5. A panic at the COM boundary latches the instance ------------------

mod panic_latch {
    use super::*;

    static TAIL_CALLS: AtomicU32 = AtomicU32::new(0);

    #[derive(Default)]
    struct B;
    impl Vst3Backend for B {
        fn get_latency(&self) -> u32 {
            panic!("plugin bug in latency");
        }
        fn get_tail(&self) -> u32 {
            TAIL_CALLS.fetch_add(1, SeqCst);
            7
        }
    }

    #[test]
    fn com_panic_is_contained_and_latches_later_calls_off() {
        let com = component(registration::<B>(descriptor(), Vec::new()));
        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.getTailSamples() }, 7);
        assert!(!com.host.com_latch.is_failed());
        // A panic here used to unwind into the `extern "system"` thunk and abort.
        // SAFETY: as above.
        assert_eq!(unsafe { com.getLatencySamples() }, 0);
        assert!(com.host.com_latch.is_failed());
        // Later calls no longer reach possibly half-mutated state.
        // SAFETY: as above.
        assert_eq!(unsafe { com.getTailSamples() }, 0);
        assert_eq!(TAIL_CALLS.load(SeqCst), 1);
        // SAFETY: as above.
        assert_eq!(unsafe { com.setActive(1) }, kInternalError);
    }
}

// --- 6. Negative point offsets never reach the ramp division --------------

mod negative_offset {
    use super::*;

    static SEEN: std::sync::Mutex<Vec<(i32, f64, i32, f64)>> = std::sync::Mutex::new(Vec::new());

    #[derive(Default)]
    struct B;
    impl Vst3Backend for B {
        fn audio_block(&self, _: u32, block: &mut dyn FnMut(&mut dyn Vst3Block)) -> bool {
            block(&mut B);
            true
        }
        fn param_get_value(&self, _: u32) -> f64 {
            0.5
        }
    }
    impl Vst3Block for B {
        fn push_param_change(
            &mut self,
            _: u32,
            offset: i32,
            plain: f64,
            from_offset: i32,
            from_plain: f64,
        ) -> bool {
            SEEN.lock()
                .unwrap()
                .push((offset, plain, from_offset, from_plain));
            true
        }
    }

    #[test]
    fn negative_sample_offset_is_clamped_to_block_start() {
        let com = component(registration_with(
            stereo_out_desc(),
            boxed::<B>,
            stereo_out,
            Vec::new(),
        ));
        assert_eq!(setup(&com), kResultOk);
        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.setActive(1) }, kResultOk);
        // -1 made the first-point ramp divide by `offset + 1 == 0`.
        let input = changes(&[(3, &[(-1, 1.0)]), (4, &[(i32::MIN, 0.0)])]);
        let mut block = Block::new();
        block.data.inputParameterChanges = changes_ptr(&input);
        // SAFETY: `com` is live; `block.data` points into `block`.
        assert_eq!(unsafe { com.process(&raw mut block.data) }, kResultOk);
        let seen = SEEN.lock().unwrap();
        assert_eq!(seen.len(), 2);
        for &(offset, plain, from_offset, from_plain) in seen.iter() {
            assert_eq!(offset, 0);
            assert!(plain.is_finite() && from_plain.is_finite(), "{seen:?}");
            assert_eq!(from_offset, 0);
        }
    }
}

// --- 7. 5.0 and 7.0 speaker arrangements ----------------------------------

mod surround {
    use super::*;

    fn five(_: u32, output: bool, bus: u32) -> u32 {
        if output && bus == 0 { 5 } else { 0 }
    }
    fn seven(_: u32, output: bool, bus: u32) -> u32 {
        if output && bus == 0 { 7 } else { 0 }
    }

    fn arrangement(width: u32, bus: BusFn) -> SpeakerArrangement {
        let com = component(registration_with(
            PluginDescriptor {
                num_outputs: width,
                max_outputs: width,
                output_bus_kinds: vec![0],
                ..descriptor()
            },
            boxed::<Fake>,
            bus,
            Vec::new(),
        ));
        let mut arr = 0;
        assert_eq!(
            // SAFETY: `com` is live and `arr` is a local out slot.
            unsafe { com.getBusArrangement(BusDirections_::kOutput as i32, 0, &raw mut arr) },
            kResultOk
        );
        let mut proposed = arr;
        assert_eq!(
            // SAFETY: `com` is live and `proposed` is a local array of one.
            unsafe { com.setBusArrangements(std::ptr::null_mut(), 0, &raw mut proposed, 1) },
            kResultOk
        );
        arr
    }

    #[test]
    fn five_and_seven_channel_buses_use_the_sdk_layouts() {
        assert_eq!(arrangement(5, five), SpeakerArr::k50);
        assert_eq!(arrangement(7, seven), SpeakerArr::k70Music);
    }
}

// --- 8. Context menus on a Retina display ---------------------------------

#[test]
fn retina_context_menu_point_stays_in_logical_view_coordinates() {
    let scale = EditorScaleState::default();
    // The open editor reports a 2x backing scale; the host sent no content scale.
    scale.order.set_window(2.0);
    assert_eq!(scale.logical_to_view_point(100, 50, true), (100, 50));
    assert_eq!(scale.logical_to_view_point(100, 50, false), (200, 100));
}

// --- 9. Process-context requirements --------------------------------------

#[test]
fn process_context_requirements_include_system_time() {
    use IProcessContextRequirements_::Flags_::*;
    let com = component(registration::<Fake>(descriptor(), Vec::new()));
    // SAFETY: `com` is live.
    let flags = unsafe { com.getProcessContextRequirements() };
    for flag in [
        kNeedSystemTime,
        kNeedContinousTimeSamples,
        kNeedTransportState,
    ] {
        assert_ne!(flags & flag as u32, 0, "flag {flag:#x}");
    }
}

// --- 10. Main-thread tokens are never live on two threads -----------------

#[test]
fn main_gate_refuses_a_second_thread_and_nests_on_the_first() {
    let gate = Arc::new(crate::instance::MainGate::default());
    let outer = gate.enter().expect("free gate");
    let inner = gate.enter().expect("same-thread re-entry nests");
    let other = Arc::clone(&gate);
    assert!(
        std::thread::spawn(move || other.enter().is_none())
            .join()
            .unwrap()
    );
    drop(inner);
    let other = Arc::clone(&gate);
    assert!(
        std::thread::spawn(move || other.enter().is_none())
            .join()
            .unwrap(),
        "still held by the outer guard"
    );
    drop(outer);
    let other = Arc::clone(&gate);
    assert!(
        std::thread::spawn(move || other.enter().is_some())
            .join()
            .unwrap()
    );
}

// --- 11. Mechanical audio-path RT guard: zero blocking `.enter()` calls ---

/// Every spelling of a blocking `PluginCell` entry.
const BLOCKING_ENTERS: [&str; 3] = [".enter()", "enter_plugin(", "PluginCell::enter("];

fn assert_no_blocking_enter(name: &str, code: &str) {
    for needle in BLOCKING_ENTERS {
        assert!(
            !code.contains(needle),
            "{name} must never block on `{needle}` on the audio path (only `try_enter()`)"
        );
    }
}

#[test]
fn audio_path_modules_contain_no_blocking_enter_calls() {
    for (name, src) in [
        ("process.rs", include_str!("../process.rs")),
        ("input_events.rs", include_str!("../input_events.rs")),
        ("output_events.rs", include_str!("../output_events.rs")),
    ] {
        // Strip unit-test tails if any.
        let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
        assert_no_blocking_enter(name, prod);
    }
    // `reset_impl` runs from `setProcessing(false)`, which hosts may call on
    // the audio thread.
    let lifecycle = include_str!("../lifecycle.rs");
    let reset = lifecycle
        .split("fn reset_impl")
        .nth(1)
        .and_then(|rest| rest.split("\n    pub(crate) fn ").next())
        .expect("lifecycle.rs defines reset_impl");
    assert!(
        reset.contains("try_enter()"),
        "the guard found reset_impl's body"
    );
    assert_no_blocking_enter("lifecycle.rs::reset_impl", reset);
}

// --- 12. Teardown after a latched panic still lets go ---------------------

mod latched_teardown {
    use super::*;

    static CLOSES: AtomicU32 = AtomicU32::new(0);
    static DROPPED: AtomicBool = AtomicBool::new(false);

    #[derive(Default)]
    struct B;
    impl Drop for B {
        fn drop(&mut self) {
            DROPPED.store(true, SeqCst);
        }
    }
    impl Vst3Backend for B {
        fn gui_has_editor(&self) -> bool {
            true
        }
        unsafe fn gui_open(&self, _: *mut c_void) -> bool {
            panic!("editor bug in open");
        }
        fn gui_close(&self) {
            CLOSES.fetch_add(1, SeqCst);
        }
    }

    struct Handler;
    impl Class for Handler {
        type Interfaces = (IComponentHandler,);
    }
    impl IComponentHandlerTrait for Handler {
        unsafe fn beginEdit(&self, _: ParamID) -> tresult {
            kResultOk
        }
        unsafe fn performEdit(&self, _: ParamID, _: ParamValue) -> tresult {
            kResultOk
        }
        unsafe fn endEdit(&self, _: ParamID) -> tresult {
            kResultOk
        }
        unsafe fn restartComponent(&self, _: int32) -> tresult {
            kResultOk
        }
    }

    #[test]
    fn teardown_after_a_latched_panic_closes_the_editor_and_frees_the_host() {
        let com = component(registration::<B>(descriptor(), Vec::new()));
        let host = Arc::downgrade(&com.host);
        let handler = ComWrapper::new(Handler);
        let hp = handler.as_com_ref::<IComponentHandler>().unwrap().as_ptr();
        let frame = ComWrapper::new(Frame(FrameCore::new(100, 100)));
        let fp = frame.as_com_ref::<IPlugFrame>().unwrap().as_ptr();
        let (handler_refs, frame_refs) = (refs(hp), refs(fp));
        // SAFETY: `com` is live and `hp` is the test's live handler.
        assert_eq!(unsafe { com.setComponentHandler(hp) }, kResultOk);
        // SAFETY: `com` is live; the view pointer is owned by `ComPtr`.
        let view = unsafe { ComPtr::from_raw(com.createView(c"editor".as_ptr())) }.unwrap();
        // SAFETY: `view` is live and `fp` is the test's live frame.
        assert_eq!(unsafe { view.setFrame(fp) }, kResultOk);
        assert!(refs(hp) > handler_refs && refs(fp) > frame_refs);

        let mut parent_token = 0u8;
        let parent: *mut c_void = (&raw mut parent_token).cast();
        assert_eq!(
            // SAFETY: `view` is live; `parent` stands in for the host window.
            unsafe { view.attached(parent, PLATFORM.as_ptr()) },
            kInternalError
        );
        assert!(com.host.com_latch.is_failed());

        // The host tears down in order; every step must still let go.
        // SAFETY: `view` is live.
        assert_eq!(unsafe { view.removed() }, kResultOk);
        assert_eq!(CLOSES.load(SeqCst), 1, "editor closed despite the latch");
        // SAFETY: `view` is live; null clears the frame.
        assert_eq!(unsafe { view.setFrame(std::ptr::null_mut()) }, kResultOk);
        assert_eq!(refs(fp), frame_refs, "frame reference released");
        assert_eq!(
            // SAFETY: `com` is live; null clears the handler.
            unsafe { com.setComponentHandler(std::ptr::null_mut()) },
            kResultOk
        );
        assert_eq!(refs(hp), handler_refs, "handler reference released");
        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.terminate() }, kResultOk);

        drop(view);
        drop(com);
        assert!(host.upgrade().is_none(), "Host::drop ran");
        assert!(DROPPED.load(SeqCst), "the plugin backend was dropped");
        assert_eq!(CLOSES.load(SeqCst), 1, "no second close");
    }
}

// --- 13. A panic inside `process` leaves no `PROCESSING` pointer ----------

mod processing_unwind {
    use super::*;

    #[derive(Default)]
    struct B;
    impl Vst3Backend for B {
        fn audio_block(&self, _: u32, _: &mut dyn FnMut(&mut dyn Vst3Block)) -> bool {
            panic!("render bug");
        }
    }

    #[test]
    fn a_panicking_block_unwinds_the_processing_pointer() {
        let com = component(registration_with(
            stereo_out_desc(),
            boxed::<B>,
            stereo_out,
            Vec::new(),
        ));
        assert_eq!(setup(&com), kResultOk);
        // SAFETY: `com` is live.
        assert_eq!(unsafe { com.setActive(1) }, kResultOk);
        let mut block = Block::new();
        assert!(super::super::super::component::processing_is_clear());
        // SAFETY: `com` is live; `block.data` points into `block`.
        assert_eq!(unsafe { com.process(&raw mut block.data) }, kInternalError);
        assert!(
            super::super::super::component::processing_is_clear(),
            "a dangling `*const Host` survived the unwind"
        );
    }
}

// --- 14. Suspended flushes in a 64-bit session ----------------------------

mod flush64 {
    use super::*;

    /// Parks the first parameter read until released (one test uses it).
    static PARK: std::sync::Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>> =
        std::sync::Mutex::new(None);

    #[derive(Default)]
    struct B;
    impl Vst3Backend for B {
        fn param_get_value(&self, _: u32) -> f64 {
            let park = PARK.lock().unwrap().take();
            if let Some((entered, release)) = park {
                entered.send(()).unwrap();
                release.recv().unwrap();
            }
            0.0
        }
    }

    fn setup64(com: &Component) -> tresult {
        let mut setup = ProcessSetup {
            processMode: 0,
            symbolicSampleSize: SymbolicSampleSizes_::kSample64 as i32,
            maxSamplesPerBlock: FRAMES,
            sampleRate: 48_000.0,
        };
        // SAFETY: `com` is live and `setup` is a local.
        unsafe { com.setupProcessing(&raw mut setup) }
    }

    #[test]
    fn zeroed_flush_runs_in_a_64_bit_session_and_holds_off_setup() {
        let desc = PluginDescriptor {
            supports_f64: true,
            ..stereo_out_desc()
        };
        let com = component(registration_with(desc, boxed::<B>, stereo_out, Vec::new()));
        assert_eq!(setup64(&com), kResultOk);
        // A zero-initialized `ProcessData` (`symbolicSampleSize` 0 is
        // `kSample32`), as hosts send for an inactive flush.
        // SAFETY: `ProcessData` is plain-old-data; all-zero is valid.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        // SAFETY: `com` is live; `data` is a local.
        assert_eq!(unsafe { com.process(&raw mut data) }, kResultOk);

        // A flush still holds off configuration while it runs.
        let processor = com.to_com_ptr::<IAudioProcessor>().unwrap();
        let raw = processor.as_ptr() as usize;
        let (entered_tx, entered) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        *PARK.lock().unwrap() = Some((entered_tx, release_rx));
        let audio = std::thread::spawn(move || {
            let input = changes(&[(3, &[(0, 0.5)])]);
            // SAFETY: as above.
            let mut data: ProcessData = unsafe { std::mem::zeroed() };
            data.inputParameterChanges = changes_ptr(&input);
            // SAFETY: `raw` is a live `IAudioProcessor` the test keeps alive until `join`.
            unsafe {
                ComRef::from_raw(raw as *mut IAudioProcessor)
                    .unwrap()
                    .process(&raw mut data)
            }
        });
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(setup64(&com), kResultFalse, "the flush owns the config");
        release.send(()).unwrap();
        assert_eq!(audio.join().unwrap(), kResultOk);
        assert_eq!(setup64(&com), kResultOk);
    }
}

// --- 15. Units follow live parameter groups -------------------------------

mod live_units {
    use super::*;

    static MOVED: AtomicBool = AtomicBool::new(false);

    #[derive(Default)]
    struct B;
    impl Vst3Backend for B {
        fn param_presentation(&self, id: u32) -> Option<ParamPresentation> {
            (id == 2 && MOVED.load(SeqCst)).then(|| ParamPresentation {
                name: "Two".into(),
                group: Some("Mod/LFO".into()),
                ..ParamPresentation::default()
            })
        }
        fn param_presentation_revision(&self) -> u64 {
            u64::from(MOVED.load(SeqCst))
        }
    }

    struct Handler;
    impl Class for Handler {
        type Interfaces = (IComponentHandler,);
    }
    impl IComponentHandlerTrait for Handler {
        unsafe fn beginEdit(&self, _: ParamID) -> tresult {
            kResultOk
        }
        unsafe fn performEdit(&self, _: ParamID, _: ParamValue) -> tresult {
            kResultOk
        }
        unsafe fn endEdit(&self, _: ParamID) -> tresult {
            kResultOk
        }
        unsafe fn restartComponent(&self, _: int32) -> tresult {
            kResultOk
        }
    }

    fn params() -> Vec<ParamDescriptor> {
        [1, 2]
            .map(|id| ParamDescriptor {
                id,
                group: "Osc".into(),
                ..ParamDescriptor::default()
            })
            .into()
    }

    /// `(id, parent, name)` of every unit, in host index order.
    fn units(com: &Component) -> Vec<(i32, i32, String)> {
        // SAFETY: `com` is live; `info` is a local out slot.
        (0..unsafe { com.getUnitCount() })
            .map(|index| {
                // SAFETY: `UnitInfo` is plain-old-data; all-zero is valid.
                let mut info: UnitInfo = unsafe { std::mem::zeroed() };
                // SAFETY: as above.
                assert_eq!(unsafe { com.getUnitInfo(index, &raw mut info) }, kResultOk);
                // SAFETY: `info.name` is a local, NUL-terminated `String128`.
                let name = unsafe { crate::com::utf16_from(info.name.as_ptr(), info.name.len()) };
                (info.id, info.parentUnitId, name)
            })
            .collect()
    }

    fn unit_of(com: &Component, index: i32) -> i32 {
        // SAFETY: `ParameterInfo` is plain-old-data; all-zero is valid.
        let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
        assert_eq!(
            // SAFETY: `com` is live; `info` is a local out slot.
            unsafe { com.getParameterInfo(index, &raw mut info) },
            kResultOk
        );
        info.unitId
    }

    fn id_of(units: &[(i32, i32, String)], name: &str) -> (i32, i32) {
        let (id, parent, _) = units.iter().find(|u| u.2 == name).unwrap();
        (*id, *parent)
    }

    #[test]
    fn moving_a_parameter_between_groups_updates_units_and_info() {
        let com = component(registration::<B>(descriptor(), params()));
        let handler = ComWrapper::new(Handler);
        let hp = handler.as_com_ref::<IComponentHandler>().unwrap().as_ptr();
        // SAFETY: `com` is live and `hp` is the test's live handler.
        assert_eq!(unsafe { com.setComponentHandler(hp) }, kResultOk);
        let before = units(&com);
        assert_eq!(before.len(), 2);
        let (osc, _) = id_of(&before, "Osc");
        assert_eq!((unit_of(&com, 0), unit_of(&com, 1)), (osc, osc));

        MOVED.store(true, SeqCst);
        com.host.check_presentation();
        com.host.flush_pending_restart();
        let after = units(&com);
        assert_eq!(after.len(), 4, "{after:?}");
        let (lfo, lfo_parent) = id_of(&after, "LFO");
        let (modulation, _) = id_of(&after, "Mod");
        assert_eq!(id_of(&after, "Osc").0, osc, "untouched units keep their id");
        assert_eq!(lfo_parent, modulation);
        assert_eq!((unit_of(&com, 0), unit_of(&com, 1)), (osc, lfo));

        // Ids are a function of the groups alone.
        let again = component(registration::<B>(descriptor(), params()));
        assert_eq!(units(&again), after);
        assert_eq!(
            // SAFETY: `com` is live; null clears the handler.
            unsafe { com.setComponentHandler(std::ptr::null_mut()) },
            kResultOk
        );
    }
}
