#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::hint::black_box;
use std::time::Instant;

use kontra_ksp::CallbackKind;
use kontra_vm::{Action, HostApi, HostCall, HostValue, Instance, Step};

struct FastHost {
    event_id: i32,
    note: i32,
    vel: i32,
    cc_num: i32,
    cc_val: i32,
    engine_pars: [i32; 64],
    allowed: u64,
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
            engine_pars: [500_000; 64],
            allowed: u64::MAX,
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
            Action::NumGroups => Some(16),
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
            Action::AllowGroup => {
                let g = call.ints.first().copied().unwrap_or(0) as u32;
                if g < 64 {
                    self.allowed |= 1u64 << g;
                }
                HostValue::Nothing
            }
            Action::DisallowGroup => {
                let g = call.ints.first().copied().unwrap_or(0) as u32;
                if g < 64 {
                    self.allowed &= !(1u64 << g);
                } else {
                    self.allowed = 0;
                }
                HostValue::Nothing
            }
            Action::SetEnginePar => {
                let idx = (call.ints.first().copied().unwrap_or(0) as usize) & 63;
                self.engine_pars[idx] = call.ints.get(1).copied().unwrap_or(0) as i32;
                HostValue::Nothing
            }
            Action::GetEnginePar => {
                let idx = (call.ints.first().copied().unwrap_or(0) as usize) & 63;
                HostValue::Int(self.engine_pars[idx])
            }
            Action::ChangeTune | Action::ChangeVol | Action::ChangePan | Action::IgnoreEvent => {
                HostValue::Nothing
            }
            Action::PlayNote => HostValue::Int(self.event_id + 1),
            _ => HostValue::Int(0),
        }
    }
}

const SCRIPT: &str = r#"
on init
    declare $i := 0
    declare $rr := 0
    declare $acc := 0
    declare $last_cc := 0
    declare $mod_val := 0
    declare $pitch_ofs := 0
    declare polyphonic $p_note
    declare polyphonic $p_vel
    declare polyphonic $p_grp
    declare %vel_table[128]
    declare %key_map[128]
    declare %cc_smooth[128]
    $i := 0
    while ($i < 128)
        %vel_table[$i] := ($i * 7874) + 1000
        %key_map[$i] := $i mod 8
        %cc_smooth[$i] := 64
        inc($i)
    end while
end on

on note
    $p_note := $EVENT_NOTE
    $p_vel := $EVENT_VELOCITY
    $p_grp := %key_map[$p_note]
    disallow_group($ALL_GROUPS)
    allow_group($p_grp)
    allow_group(($p_grp + $rr) mod 8)
    $rr := ($rr + 1) mod 4
    change_tune($EVENT_ID, $pitch_ofs + (%vel_table[$p_vel] / 1000), 1)
    change_vol($EVENT_ID, (%vel_table[$p_vel] - 500000) / 100, 1)
    set_engine_par($ENGINE_PAR_CUTOFF, %vel_table[$p_vel], $p_grp, 0, -1)
    $acc := $acc + get_engine_par($ENGINE_PAR_CUTOFF, $p_grp, 0, -1)
end on

on release
    $acc := $acc + $p_note + $p_vel + $p_grp
end on

on controller
    $last_cc := $CC_NUM
    $mod_val := %CC[$last_cc]
    %cc_smooth[$last_cc] := (%cc_smooth[$last_cc] * 3 + $mod_val) / 4
    select ($last_cc)
        case 1
            set_engine_par($ENGINE_PAR_CUTOFF, %cc_smooth[1] * 7874, 0, 0, -1)
        case 7
            set_engine_par($ENGINE_PAR_VOLUME, %cc_smooth[7] * 7874, 0, -1, -1)
        case 11
            set_engine_par($ENGINE_PAR_RESONANCE, %cc_smooth[11] * 7874, 0, 0, -1)
        case 64
            $pitch_ofs := %cc_smooth[64] * 10
        case 74
            set_engine_par($ENGINE_PAR_CUTOFF, %cc_smooth[74] * 7874, 1, 0, -1)
    end select
end on

on listener
    $i := 0
    $acc := 0
    while ($i < 32)
        $acc := $acc + %vel_table[$i] + %cc_smooth[$i]
        inc($i)
    end while
end on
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
    println!("=== KSP Compile & VM Execution Release Benchmark ===");
    println!(
        "size_of::<kontra_vm::Op>() = {} bytes",
        std::mem::size_of::<kontra_vm::Op>()
    );

    // 1. KSP compile throughput
    let compile_iters = 500usize;
    let t0 = Instant::now();
    for _ in 0..compile_iters {
        black_box(kontra_ksp::compile(black_box(SCRIPT), &[]).unwrap());
    }
    let compile_us = t0.elapsed().as_secs_f64() * 1e6 / compile_iters as f64;
    println!(
        "{:<28}     : mean={compile_us:7.1} us/compile",
        "ksp_compile"
    );

    let script = kontra_ksp::compile(SCRIPT, &[]).unwrap();
    let init = script.callback(CallbackKind::Init, None).unwrap();
    let note = script.callback(CallbackKind::Note, None).unwrap();
    let release = script.callback(CallbackKind::Release, None).unwrap();
    let cc = script.callback(CallbackKind::Controller, None).unwrap();
    let listener = script.callback(CallbackKind::Listener, None).unwrap();

    let mut vm = Instance::new(&script.program, 64);
    let mut host = FastHost::new();
    let co = vm.start(init, 1).unwrap();
    assert_eq!(vm.run(&script.program, co, &mut host), Step::Done);

    // Warmup
    for i in 0..500u32 {
        host.event_id = i as i32 + 1;
        host.note = 36 + (i % 64) as i32;
        host.vel = 1 + (i % 127) as i32;
        let co = vm.start(note, u64::from(i) + 1).unwrap();
        vm.run(&script.program, co, &mut host);
    }

    // 2. on note + on release (10,000 note pairs)
    let pairs = 10_000usize;
    let mut times = Vec::with_capacity(pairs);
    let t0 = Instant::now();
    for i in 0..pairs {
        host.event_id = (i as i32) + 1000;
        host.note = 36 + (i % 64) as i32;
        host.vel = 1 + (i % 127) as i32;
        let ev = (i as u64) + 1000;
        let s = Instant::now();
        let c1 = vm.start(note, ev).unwrap();
        black_box(vm.run(&script.program, c1, &mut host));
        let c2 = vm.start(release, ev).unwrap();
        black_box(vm.run(&script.program, c2, &mut host));
        times.push(s.elapsed().as_nanos() as u64);
    }
    let elapsed_s = t0.elapsed().as_secs_f64();
    let (p50, p99, p999, max, mean) = stats_ns(times);
    println!(
        "{:<28} hot : {:8.0} pairs/s | mean={mean:6.1} ns  p50={p50:5}  p99={p99:5}  p999={p999:6}  max={max}",
        "vm_on_note_plus_release",
        pairs as f64 / elapsed_s
    );

    // 3. on controller dense burst (20,000 callbacks, cycling CCs 1/7/11/64/74)
    let ccs = [1, 7, 11, 64, 74];
    let n_cc = 20_000usize;
    let mut times = Vec::with_capacity(n_cc);
    let t0 = Instant::now();
    for i in 0..n_cc {
        host.cc_num = ccs[i % ccs.len()];
        host.cc_val = (i & 127) as i32;
        let s = Instant::now();
        let c = vm.start(cc, 1).unwrap();
        black_box(vm.run(&script.program, c, &mut host));
        times.push(s.elapsed().as_nanos() as u64);
    }
    let elapsed_s = t0.elapsed().as_secs_f64();
    let (p50, p99, p999, max, mean) = stats_ns(times);
    println!(
        "{:<28} hot : {:8.0} cb/s    | mean={mean:6.1} ns  p50={p50:5}  p99={p99:5}  p999={p999:6}  max={max}",
        "vm_on_controller_select",
        n_cc as f64 / elapsed_s
    );

    // 4. on listener tight array/arithmetic loop (20,000 callbacks)
    let n_lis = 20_000usize;
    let mut times = Vec::with_capacity(n_lis);
    let t0 = Instant::now();
    for _ in 0..n_lis {
        let s = Instant::now();
        let c = vm.start(listener, 1).unwrap();
        black_box(vm.run(&script.program, c, &mut host));
        times.push(s.elapsed().as_nanos() as u64);
    }
    let elapsed_s = t0.elapsed().as_secs_f64();
    let (p50, p99, p999, max, mean) = stats_ns(times);
    println!(
        "{:<28} hot : {:8.0} cb/s    | mean={mean:6.1} ns  p50={p50:5}  p99={p99:5}  p999={p999:6}  max={max}",
        "vm_on_listener_loop32",
        n_lis as f64 / elapsed_s
    );

    // 5. Cold-cache thrash: 64 instances + 144 MiB eviction stride
    let mut instances: Vec<Instance> = (0..64)
        .map(|_| {
            let mut inst = Instance::new(&script.program, 64);
            let co = inst.start(init, 1).unwrap();
            inst.run(&script.program, co, &mut host);
            inst
        })
        .collect();
    let mut thrash = vec![0u64; 18 * 1024 * 1024]; // 144 MiB
    let mut times = Vec::with_capacity(2048);
    let mut acc = 0u64;
    for i in 0..2048usize {
        // Evict L1/L2/L3 across a 64 KiB slice of the 144 MiB buffer
        let base = (i * 8192) % (thrash.len() - 8192);
        for off in (0..8192).step_by(8) {
            thrash[base + off] = thrash[base + off].wrapping_add(1);
            acc = acc.wrapping_add(thrash[base + off]);
        }
        let inst = &mut instances[i & 63];
        host.event_id = i as i32 + 100;
        host.note = 48 + (i % 36) as i32;
        host.vel = 1 + (i % 127) as i32;
        let s = Instant::now();
        let c = inst.start(note, i as u64 + 100).unwrap();
        black_box(inst.run(&script.program, c, &mut host));
        times.push(s.elapsed().as_nanos() as u64);
    }
    black_box(acc);
    let (p50, p99, p999, max, mean) = stats_ns(times);
    println!(
        "{:<28} cold: mean={mean:6.1} ns  p50={p50:5}  p99={p99:5}  p999={p999:6}  max={max} (calls={})",
        "vm_on_note_cold_144MiB", host.calls
    );
}
