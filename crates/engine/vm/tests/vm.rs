#![cfg(test)]

use kontra_vm::{
    Action, Cmp, HostApi, HostCall, HostValue, Instance, Op, Program, Returns, Step, Text,
};

/// Records host calls; `GetEventPar` returns the sum of its ints, `GroupName` echoes its text.
#[derive(Default)]
struct Host {
    calls: Vec<(Action, u64, Vec<i64>, Vec<String>)>,
}

impl HostApi for Host {
    fn call(&mut self, call: HostCall<'_>) -> HostValue {
        self.calls.push((
            call.action,
            call.context,
            call.ints.to_vec(),
            call.texts.iter().map(|t| t.as_str().to_owned()).collect(),
        ));
        match call.action {
            Action::GetEventPar => HostValue::Int(call.ints.iter().sum::<i64>() as i32),
            Action::GroupName => match call.texts.first() {
                Some(t) => {
                    *call.text_out = *t;
                    HostValue::Text
                }
                None => HostValue::Nothing,
            },
            _ => HostValue::Nothing,
        }
    }
}

fn program(code: Vec<Op>) -> Program {
    Program {
        code,
        cells: 16,
        text_cells: 4,
        poly_cells: 2,
        max_depth: 8,
        max_stack: 32,
        ..Program::default()
    }
}

fn run(p: &Program, host: &mut Host) -> (Instance, Step) {
    let mut vm = Instance::new(p, 4);
    let co = vm.start(0, 7).unwrap();
    let step = vm.run(p, co, host);
    (vm, step)
}

#[test]
fn a_while_loop_sums_and_wraps_at_32_bits() {
    // cell0 = 0; cell1 = 0; while cell0 < 10 { cell1 += cell0; cell0 += 1 }; cell2 = MAX + 1
    let p = program(vec![
        Op::Int(0),
        Op::Store(0),
        Op::Int(0),
        Op::Store(1),               // 0..3
        Op::LoopCheck { exit: 18 }, // 4
        Op::Load(0),
        Op::Int(10),
        Op::ICmp(Cmp::Lt),
        Op::JumpIfZero(18),
        Op::Load(1),
        Op::Load(0),
        Op::IAdd,
        Op::Store(1), // 9..12
        Op::Load(0),
        Op::Int(1),
        Op::IAdd,
        Op::Store(0), // 13..16
        Op::Jump(4),  // 17
        Op::LoopExit, // 18
        Op::Int(i32::MAX),
        Op::Int(1),
        Op::IAdd,
        Op::Store(2),
        Op::Exit,
    ]);
    let (vm, step) = run(&p, &mut Host::default());
    assert_eq!(step, Step::Done);
    assert_eq!(vm.cell(1), Some(45));
    assert_eq!(vm.cell(2), Some(i64::from(i32::MIN)), "wraps like KSP");
}

#[test]
fn a_loop_that_cannot_exit_leaves_early_and_the_callback_continues() {
    let p = program(vec![
        Op::LoopCheck { exit: 2 }, // 0
        Op::Jump(0),               // 1
        Op::LoopExit,              // 2
        Op::Int(5),
        Op::Store(0),
        Op::Exit,
    ]);
    let t = std::time::Instant::now();
    let (vm, step) = run(&p, &mut Host::default());
    assert_eq!(step, Step::Done);
    assert_eq!(vm.cell(0), Some(5));
    assert_eq!(vm.faults().loop_limits, 1);
    assert!(
        t.elapsed().as_millis() < 50,
        "left at the first stuck check, not after 10M turns"
    );
}

/// The stuck-loop check reads every cell, so it waits until the loops have
/// turned as often as there are cells: a short loop in a script with big
/// tables costs what it costs with small ones (it once cost ms per callback).
#[test]
fn a_short_loop_costs_the_same_beside_a_big_table() {
    // cell0 = 0; while cell0 < 5000 { cell0 += 1 }
    let code = vec![
        Op::Int(0),
        Op::Store(0),
        Op::LoopCheck { exit: 12 }, // 2
        Op::Load(0),
        Op::Int(5_000),
        Op::ICmp(Cmp::Lt),
        Op::JumpIfZero(12),
        Op::Load(0),
        Op::Int(1),
        Op::IAdd,
        Op::Store(0),
        Op::Jump(2),
        Op::LoopExit, // 12
        Op::Exit,
    ];
    let time = |cells: usize| {
        let p = Program {
            cells,
            ..program(code.clone())
        };
        let mut vm = Instance::new(&p, 4);
        let co = vm.start(0, 7).unwrap();
        let t = std::time::Instant::now();
        assert_eq!(vm.run(&p, co, &mut Host::default()), Step::Done);
        assert_eq!((vm.cell(0), vm.faults().loop_limits), (Some(5_000), 0));
        t.elapsed()
    };
    let small = (0..3).map(|_| time(16)).min().unwrap();
    let big = (0..3).map(|_| time(2_000_000)).min().unwrap();
    assert!(
        big < 4 * small + std::time::Duration::from_millis(2),
        "{big:?} vs {small:?}"
    );
}

#[test]
fn wait_suspends_and_resume_continues_where_it_left() {
    let p = program(vec![
        Op::Int(1),
        Op::Store(0),
        Op::Int(2_000),
        Op::Wait,
        Op::Int(2),
        Op::Store(0),
        Op::Exit,
    ]);
    let mut vm = Instance::new(&p, 2);
    let mut host = Host::default();
    let co = vm.start(0, 0).unwrap();
    assert_eq!(vm.run(&p, co, &mut host), Step::Wait(2_000));
    assert_eq!(vm.cell(0), Some(1));
    assert_eq!(vm.busy(), 1);
    assert_eq!(vm.run(&p, co, &mut host), Step::Done);
    assert_eq!(vm.cell(0), Some(2));
    assert_eq!(vm.busy(), 0);
}

#[test]
fn host_calls_get_their_arguments_and_context_and_return_values() {
    let p = program(vec![
        Op::Int(3),
        Op::Int(4),
        Op::Host {
            action: Action::GetEventPar,
            ints: 2,
            texts: 0,
            returns: Returns::Int,
        },
        Op::Store(0),
        Op::Text(0),
        Op::Int(42),
        Op::TFromInt,
        Op::TConcat,
        Op::Host {
            action: Action::GroupName,
            ints: 0,
            texts: 1,
            returns: Returns::Text,
        },
        Op::TStore(0),
        Op::Exit,
    ]);
    let mut p = p;
    p.texts = vec![Text::from_str_cut("v=").0];
    let mut host = Host::default();
    let (vm, _) = run(&p, &mut host);
    assert_eq!(vm.cell(0), Some(7));
    assert_eq!(vm.text(0).map(Text::as_str), Some("v=42"));
    assert_eq!(host.calls[0], (Action::GetEventPar, 7, vec![3, 4], vec![]));
}

#[test]
fn out_of_range_and_divide_by_zero_are_counted_not_fatal() {
    let p = program(vec![
        Op::Int(9),
        Op::LoadAt { base: 0, len: 4 },
        Op::Store(5),
        Op::Int(-1),
        Op::Int(1),
        Op::StoreAt { base: 0, len: 4 },
        Op::Int(7),
        Op::Int(0),
        Op::IDiv,
        Op::Store(6),
        Op::Int(2),
        Op::Int(11),
        Op::StoreAt { base: 0, len: 4 },
        Op::Exit,
    ]);
    let (vm, step) = run(&p, &mut Host::default());
    assert_eq!(step, Step::Done);
    assert_eq!(
        (vm.faults().out_of_range, vm.faults().divide_by_zero),
        (2, 1)
    );
    assert_eq!(vm.faults().first_out_of_range_pc, Some(1));
    assert_eq!(vm.faults().first_out_of_range, Some((0, false, 9)));
    assert_eq!(vm.faults().first_divide_by_zero, Some(8));
    assert_eq!(vm.cell(2), Some(11), "the in-range write landed");
}

#[test]
fn fused_oob_reports_same_pc_as_plain_code() {
    let cases: [(&str, Vec<Op>, u32); 4] = [
        (
            "StoreAtSrc",
            vec![
                Op::Int(7),
                Op::Int(9),
                Op::StoreAt { base: 0, len: 3 },
                Op::Exit,
            ],
            2,
        ),
        (
            "LoadAtCell",
            vec![
                Op::Int(7),
                Op::Store(4),
                Op::Load(4),
                Op::LoadAt { base: 0, len: 3 },
                Op::Pop,
                Op::Exit,
            ],
            3,
        ),
        (
            "LoadAtBin",
            vec![
                Op::Int(5),
                Op::Int(2),
                Op::IAdd,
                Op::LoadAt { base: 0, len: 3 },
                Op::Pop,
                Op::Exit,
            ],
            3,
        ),
        (
            "LoadAtTop",
            vec![
                Op::Int(5),
                Op::Int(2),
                Op::IMul,
                Op::Int(1),
                Op::IAdd,
                Op::LoadAt { base: 0, len: 3 },
                Op::Pop,
                Op::Exit,
            ],
            5,
        ),
    ];
    for (name, code, expected_pc) in cases {
        let plain = program(code.clone());
        let fused = program(kontra_vm::fuse(&code));
        let (vm_plain, _) = run(&plain, &mut Host::default());
        let (vm_fused, _) = run(&fused, &mut Host::default());
        assert_eq!(
            vm_plain.faults().first_out_of_range_pc,
            Some(expected_pc),
            "{name}: plain pc"
        );
        assert_eq!(
            vm_fused.faults(),
            vm_plain.faults(),
            "{name}: fused faults must match plain"
        );
    }
}

#[test]
fn calls_return_and_exit_ends_from_any_depth() {
    let p = program(vec![
        Op::Call(4),
        Op::Int(1),
        Op::Store(0),
        Op::Exit, // 0..3
        Op::Call(7),
        Op::Int(2),
        Op::Store(1), // 4..6: never reaches 5
        Op::Exit,     // 7: function body
    ]);
    let (vm, step) = run(&p, &mut Host::default());
    assert_eq!(step, Step::Done);
    assert_eq!((vm.cell(0), vm.cell(1)), (Some(0), Some(0)));
}

#[test]
fn polyphonic_cells_belong_to_each_callback() {
    let p = program(vec![
        Op::Host {
            action: Action::IgnoreEvent,
            ints: 0,
            texts: 0,
            returns: Returns::Nothing,
        },
        Op::LoadPoly(0),
        Op::Int(1),
        Op::IAdd,
        Op::Dup,
        Op::StorePoly(0),
        Op::Store(0),
        Op::Int(10),
        Op::Wait,
        Op::LoadPoly(0),
        Op::Store(1),
        Op::Exit,
    ]);
    let mut vm = Instance::new(&p, 2);
    let mut host = Host::default();
    let a = vm.start(0, 1).unwrap();
    let b = vm.start(0, 2).unwrap();
    assert_eq!(vm.run(&p, a, &mut host), Step::Wait(10));
    assert_eq!(vm.run(&p, b, &mut host), Step::Wait(10));
    assert_eq!(
        vm.cell(0),
        Some(1),
        "each callback has its own polyphonic cell"
    );
    assert!(vm.start(0, 3).is_none() && vm.faults().no_coroutine == 1);
    vm.run(&p, a, &mut host);
    assert_eq!(vm.cell(1), Some(1));
}

#[test]
fn reals_compute_and_convert() {
    let p = program(vec![
        Op::Real(1.5),
        Op::Int(2),
        Op::IntToReal,
        Op::FMul,
        Op::RealToInt(0),
        Op::Store(0),
        Op::Real(f64::NAN),
        Op::Real(1.0),
        Op::FCmp(Cmp::Ne),
        Op::Store(1),
        Op::Exit,
    ]);
    let (vm, _) = run(&p, &mut Host::default());
    assert_eq!(vm.cell(0), Some(3));
    assert_eq!(vm.cell(1), Some(1));
}

/// Fused comparison and mask runs give the cells the plain ops give.
#[test]
fn fused_compare_and_mask_runs_match_the_plain_ops() {
    // cell3 = 1 & (cell0 < 5); cell4 = (3 < cell0) cmp-and 6 ...; branches on `and`.
    let code = vec![
        Op::Int(6),
        Op::Store(0),
        Op::Int(1),
        Op::Load(0),
        Op::Int(5),
        Op::ICmp(Cmp::Lt), // 1 cmp-top
        Op::IAnd,
        Op::Store(3), // 1 & 0 = 0
        Op::Int(7),
        Op::Load(0),
        Op::Int(5),
        Op::ICmp(Cmp::Gt),
        Op::IAnd,
        Op::Store(4), // 7 & 1 = 1
        Op::Load(0),
        Op::Int(2),
        Op::IAnd,
        Op::JumpIfZero(21),
        Op::Int(9),
        Op::Store(5),
        Op::Exit,
        Op::Int(8), // 21: not reached
        Op::Store(5),
        Op::Exit,
    ];
    let plain = program(code.clone());
    let fused = program(kontra_vm::fuse(&code));
    assert_ne!(plain.code, fused.code);
    let (a, _) = run(&plain, &mut Host::default());
    let (b, _) = run(&fused, &mut Host::default());
    for cell in 0..8 {
        assert_eq!(a.cell(cell), b.cell(cell), "cell {cell}");
    }
    assert_eq!(b.cell(3), Some(0));
    assert_eq!(b.cell(4), Some(1));
    assert_eq!(b.cell(5), Some(9));
}

#[test]
fn executable_bytecode_binds_vm_to_immutable_program() {
    use kontra_vm::{Executable, Vm};
    for value in [41, 99] {
        let executable =
            Executable::bytecode(program(vec![Op::Int(value), Op::Store(0), Op::Exit]));
        let mut vm = Vm::new(&executable, 4);
        assert!(vm.is_bound_to(&executable));
        drop(executable);
        let co = vm.start(0, 1).expect("start");
        assert_eq!(vm.run(co, &mut Host::default()), Step::Done);
        assert_eq!(vm.cell(0), Some(i64::from(value)));
    }
}
