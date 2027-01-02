#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::hint::black_box;
use std::time::Instant;

use kontra_lua::{Callbacks, compile, probe};
use kontra_vm::{Action, Foreign, HostApi, HostCall, HostValue, Step};

struct FastHost {
    event_id: i32,
    note: i32,
    vel: i32,
    cc_num: i32,
    cc_val: i32,
    calls: u64,
}

impl FastHost {
    fn new() -> Self {
        Self {
            event_id: 1,
            note: 60,
            vel: 100,
            cc_num: 1,
            cc_val: 64,
            calls: 0,
        }
    }
}

impl HostApi for FastHost {
    fn query(&mut self, action: Action, ints: &[i64]) -> Option<i32> {
        match action {
            Action::EventId => Some(self.event_id),
            Action::EventNote => Some(self.note),
            Action::EventVelocity => Some(self.vel),
            Action::CcNum => Some(self.cc_num),
            Action::Cc => Some(self.cc_val),
            Action::NumGroups => Some(8),
            Action::KeyDown => Some(i32::from(
                ints.first().copied().unwrap_or(0) == self.note as i64,
            )),
            _ => None,
        }
    }

    fn call(&mut self, call: HostCall<'_>) -> HostValue {
        self.calls += 1;
        match call.action {
            Action::EventId => HostValue::Int(self.event_id),
            Action::EventNote => HostValue::Int(self.note),
            Action::EventVelocity => HostValue::Int(self.vel),
            Action::CcNum => HostValue::Int(self.cc_num),
            Action::Cc => HostValue::Int(self.cc_val),
            Action::PlayNote => HostValue::Int(self.event_id + 1),
            Action::MidiChannel => HostValue::Int(0),
            Action::GetEventPar => HostValue::Int(64),
            _ => HostValue::Int(1),
        }
    }
}

const SCRIPT: &str = r#"
local count = 0
local last_cc = 0
function onNote(e)
    count = count + 1
    local id = playNote(e.note, e.velocity)
    if id then
        changeTune(id, (e.velocity - 64) * 0.01)
        changeVolume(id, 0.9)
    end
end

function onRelease(e)
    count = count + 1
end

function onController(e)
    last_cc = e.controller + e.value
    if e.controller == 1 then
        isKeyDown(60)
    end
end
"#;

const LOOP_SCRIPT: &str = r#"
local total = 0
function onNote(e)
    local s = 0
    for i = 1, 200 do
        s = s + (isKeyDown(i % 128) and 1 or 0) + (i * 3)
    end
    total = total + s + e.note
end
"#;

fn stats_ns(mut times: Vec<u64>) -> (u64, u64, u64, u64, f64) {
    times.sort_unstable();
    let n = times.len();
    let p50 = times[n / 2];
    let p99 = times[(n * 99) / 100];
    let p999 = times[(n * 999) / 1000];
    let max = *times.last().unwrap_or(&0);
    let mean = times.iter().sum::<u64>() as f64 / n as f64;
    (p50, p99, p999, max, mean)
}

fn main() {
    println!("=== Luau Callback & FFI Bridge Release Benchmark ===");
    let compiled = compile(SCRIPT, &[], &[]).unwrap();
    let mut machine = compiled.machine();
    let mut host = FastHost::new();

    // Init
    if let Some(co) = machine.start(Callbacks::INIT, 0) {
        assert_eq!(machine.run(co, &mut host), Step::Done);
    }

    // Warmup
    for i in 0..200u32 {
        host.event_id = i as i32 + 1;
        host.note = 48 + (i % 36) as i32;
        if let Some(co) = machine.start(Callbacks::NOTE, u64::from(i) + 1) {
            machine.run(co, &mut host);
        }
    }

    // 1. onNote + onRelease pairs
    let _ = probe::take();
    let pairs = 5_000usize;
    let mut times = Vec::with_capacity(pairs);
    let t0 = Instant::now();
    for i in 0..pairs {
        if i % 8 == 0 {
            machine.begin_block();
        }
        host.event_id = i as i32 + 1000;
        host.note = 48 + (i % 36) as i32;
        host.vel = 1 + (i % 127) as i32;
        let s = Instant::now();
        let c1 = machine.start(Callbacks::NOTE, i as u64 + 1000).unwrap();
        assert_eq!(machine.run(c1, &mut host), Step::Done);
        let c2 = machine.start(Callbacks::RELEASE, i as u64 + 1000).unwrap();
        assert_eq!(machine.run(c2, &mut host), Step::Done);
        times.push(s.elapsed().as_nanos() as u64);
    }
    let seen = probe::take();
    let elapsed_s = t0.elapsed().as_secs_f64();
    let (p50, p99, p999, max, mean) = stats_ns(times);
    println!(
        "{:<28} hot : {:8.0} pairs/s | mean={mean:7.1} ns  p50={p50:6}  p99={p99:6}  p999={p999:7}  max={max}  allocs/pair={:.1}",
        "lua_onNote_plus_onRelease",
        pairs as f64 / elapsed_s,
        seen.allocs as f64 / pairs as f64
    );

    // 2. onController dense CC burst
    let _ = probe::take();
    let n_cc = 5_000usize;
    let mut times = Vec::with_capacity(n_cc);
    let t0 = Instant::now();
    for i in 0..n_cc {
        if i % 8 == 0 {
            machine.begin_block();
        }
        host.cc_num = if i % 2 == 0 { 1 } else { 11 };
        host.cc_val = (i & 127) as i32;
        let s = Instant::now();
        let c = machine.start(Callbacks::CONTROLLER, 1).unwrap();
        assert_eq!(machine.run(c, &mut host), Step::Done);
        times.push(s.elapsed().as_nanos() as u64);
    }
    let seen = probe::take();
    let elapsed_s = t0.elapsed().as_secs_f64();
    let (p50, p99, p999, max, mean) = stats_ns(times);
    println!(
        "{:<28} hot : {:8.0} cb/s    | mean={mean:7.1} ns  p50={p50:6}  p99={p99:6}  p999={p999:7}  max={max}  allocs/cb={:.1}",
        "lua_onController",
        n_cc as f64 / elapsed_s,
        seen.allocs as f64 / n_cc as f64
    );

    // 3. Tight Luau loop + 200 host queries per callback (stresses __host + interrupt)
    let compiled_loop = compile(LOOP_SCRIPT, &[], &[]).unwrap();
    let mut loop_m = compiled_loop.machine();
    for _ in 0..20 {
        let c = loop_m.start(Callbacks::NOTE, 1).unwrap();
        assert_eq!(loop_m.run(c, &mut host), Step::Done);
    }
    let n_loop = 2_000usize;
    let mut times = Vec::with_capacity(n_loop);
    let t0 = Instant::now();
    for i in 0..n_loop {
        if i % 8 == 0 {
            loop_m.begin_block();
        }
        let s = Instant::now();
        let c = loop_m.start(Callbacks::NOTE, 1).unwrap();
        assert_eq!(loop_m.run(c, &mut host), Step::Done);
        times.push(s.elapsed().as_nanos() as u64);
    }
    let elapsed_s = t0.elapsed().as_secs_f64();
    let (p50, p99, p999, max, mean) = stats_ns(times);
    println!(
        "{:<28} hot : {:8.0} cb/s    | mean={mean:7.1} ns  p50={p50:6}  p99={p99:6}  p999={p999:7}  max={max}",
        "lua_loop200_host_queries",
        n_loop as f64 / elapsed_s
    );

    // 4. control_mod dispatch (zero-alloc path)
    let ctl_src = r#"
local g = Program.layers[1].keygroups[1]
g:setParameter("Gain", 1.0)
"#;
    if let Ok(ctl_c) = compile(ctl_src, &[], &[]) {
        let mut cm = ctl_c.machine();
        for _ in 0..50 {
            if let Some(co) = cm.control(1, 0.5, 0) {
                cm.run(co, &mut host);
            }
        }
        let _ = probe::take();
        let n_ctl = 5_000usize;
        let mut times = Vec::with_capacity(n_ctl);
        let t0 = Instant::now();
        for i in 0..n_ctl {
            let s = Instant::now();
            if let Some(co) = cm.control(1, (i % 100) as f64 * 0.01, 0) {
                black_box(cm.run(co, &mut host));
            }
            times.push(s.elapsed().as_nanos() as u64);
        }
        let seen = probe::take();
        let elapsed_s = t0.elapsed().as_secs_f64();
        let (p50, p99, p999, max, mean) = stats_ns(times);
        println!(
            "{:<28} hot : {:8.0} cb/s    | mean={mean:7.1} ns  p50={p50:6}  p99={p99:6}  p999={p999:7}  max={max}  allocs={}",
            "lua_control_dispatch",
            n_ctl as f64 / elapsed_s,
            seen.allocs
        );
    }
    black_box(host.calls);
}
