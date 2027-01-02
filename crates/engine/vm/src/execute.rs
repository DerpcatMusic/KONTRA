//! The interpreter loop: runs one coroutine until it ends or waits.

use std::hash::{Hash, Hasher};
use std::hint::cold_path;

use crate::fast::{FastCode, FastOp, KIND_CELL, KIND_POLY};
use crate::{
    Action, Cmp, Coroutine, Faults, HostApi, HostCall, HostValue, LOOP_LIMIT, LOOP_PROBE, Program,
    Returns, Step, Text, pure,
};

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute(
    program: &Program,
    fast: &FastCode,
    cells: &mut [i64],
    texts: &mut [Text],
    poly: &mut [i64],
    poly_defaults: &mut [i64],
    text_out: &mut Text,
    c: &mut Coroutine,
    faults: &mut Faults,
    exposed_controls: &mut bool,
    host: &mut dyn HostApi,
) -> Step {
    // The position, stack depth, top value, and loop counters live in
    // registers while executing. Value `k` lives in slot `k + 1` (slot 0 is
    // spare, so a push never branches on an empty stack); the top's slot is
    // stale until `flush!` writes it back.
    let (mut pc, mut sp) = (c.pc, c.sp);
    let (mut loop_count, mut fuel) = (c.loop_count, c.fuel);
    let mut turns: u32 = 0;
    let code: &[FastOp] = &fast.ops;
    let groups = host.groups();
    let stack = &mut c.stack[..];
    let room = stack.len().saturating_sub(1);
    let mut tos = stack.get(sp).copied().unwrap_or(0);

    macro_rules! flush {
        () => {
            if let Some(slot) = stack.get_mut(sp) {
                *slot = tos;
            }
        };
    }
    macro_rules! leave {
        ($step:expr) => {{
            flush!();
            c.turns = turns;
            (c.pc, c.sp, c.loop_count, c.fuel) = (pc, sp, loop_count, fuel);
            return $step;
        }};
    }
    macro_rules! trap_bad_code {
        () => {{
            cold_path();
            faults.first_callback_entry.get_or_insert(c.entry);
            faults.bad_code += 1;
            leave!(Step::Done);
        }};
    }
    macro_rules! trap_overflow {
        () => {{
            cold_path();
            faults.first_callback_entry.get_or_insert(c.entry);
            faults.stack_overflow += 1;
            leave!(Step::Done);
        }};
    }
    macro_rules! pop {
        () => {{
            if sp == 0 {
                trap_bad_code!();
            }
            let v = tos;
            sp -= 1;
            tos = stack.get(sp).copied().unwrap_or(0);
            v
        }};
    }
    macro_rules! push {
        ($v:expr) => {{
            let v: i64 = $v;
            if sp >= room {
                trap_overflow!();
            }
            flush!();
            tos = v;
            sp += 1;
        }};
    }
    macro_rules! replace_tos {
        ($v:expr) => {{
            if sp == 0 {
                trap_bad_code!();
            }
            tos = $v;
        }};
    }
    macro_rules! pop_int {
        () => {
            pop!() as i32
        };
    }
    macro_rules! pop_real {
        () => {
            f64::from_bits(pop!() as u64)
        };
    }
    macro_rules! pop_text {
        () => {
            match c.texts.pop() {
                Some(v) => v,
                None => trap_bad_code!(),
            }
        };
    }
    macro_rules! push_text {
        ($v:expr) => {{
            if c.texts.len() == c.texts.capacity() {
                trap_overflow!();
            }
            c.texts.push($v);
        }};
    }
    macro_rules! slot_k {
        ($kind:expr, $val:expr) => {
            match $kind & 3 {
                KIND_CELL => cells.get($val as usize).copied().unwrap_or(0),
                KIND_POLY => poly.get($val as usize).copied().unwrap_or(0),
                _ => i64::from($val as i32),
            }
        };
    }
    macro_rules! src_k {
        ($kind:expr, $val:expr) => {
            slot_k!($kind, $val) as i32
        };
    }
    macro_rules! write_k {
        ($kind:expr, $val:expr, $v:expr) => {{
            let v: i64 = $v;
            let cell = match $kind & 3 {
                KIND_CELL => cells.get_mut($val as usize),
                KIND_POLY => poly.get_mut($val as usize),
                _ => None,
            };
            if let Some(cell) = cell {
                *cell = v;
            }
        }};
    }
    macro_rules! branch {
        ($cond:expr, $skip:expr, $to:expr) => {
            if $cond {
                pc += $skip;
            } else {
                pc = $to;
            }
        };
    }
    macro_rules! load_at {
        ($base:expr, $len:expr, $i:expr, $at:expr) => {{
            let i = $i;
            let v = match element($base, $len, i) {
                Some(at) => cells.get(at).copied().unwrap_or(0),
                None => {
                    record_oob(faults, c.entry, $at, $base, false, i);
                    0
                }
            };
            push!(v);
        }};
    }
    macro_rules! store_at {
        ($base:expr, $len:expr, $i:expr, $v:expr, $at:expr) => {{
            let (i, v) = ($i, $v);
            match element($base, $len, i).and_then(|at| cells.get_mut(at)) {
                Some(cell) => *cell = v,
                None => record_oob(faults, c.entry, $at, $base, false, i),
            }
        }};
    }
    macro_rules! loop_check {
        ($exit_expr:expr) => {{
            loop_count += 1;
            turns = turns.wrapping_add(1);
            if (loop_count >= LOOP_PROBE
                && (loop_count.is_power_of_two() || loop_count >= LOOP_LIMIT))
                || fuel != 0
            {
                cold_path();
                flush!();
                if let Some(step) = loop_check_slow(
                    $exit_expr,
                    &mut pc,
                    &mut loop_count,
                    &mut fuel,
                    cells,
                    texts,
                    poly,
                    stack.get(1..=sp).unwrap_or_default(),
                    &c.texts,
                    c.entry,
                    &mut c.hosted,
                    &mut c.loop_hash,
                    &mut c.waits,
                    faults,
                ) {
                    leave!(step);
                }
            }
        }};
    }
    let from_real = |v: f64| v.to_bits() as i64;

    loop {
        let Some(op) = code.get(pc as usize) else {
            trap_bad_code!();
        };
        pc += 1;
        match *op {
            FastOp::Int(v) => push!(i64::from(v)),
            FastOp::Real(idx) => {
                let v = fast.reals.get(idx as usize).copied().unwrap_or(0.0);
                push!(from_real(v));
            }
            FastOp::Text(n) => push_text!(
                program
                    .texts
                    .get(n as usize)
                    .copied()
                    .unwrap_or(Text::EMPTY)
            ),
            FastOp::Pop => {
                pop!();
            }
            FastOp::Dup => {
                if sp == 0 {
                    trap_bad_code!();
                }
                push!(tos);
            }
            FastOp::Load(n) => push!(cells.get(n as usize).copied().unwrap_or(0)),
            FastOp::Store(n) => {
                let v = pop!();
                if let Some(cell) = cells.get_mut(n as usize) {
                    *cell = v;
                }
            }
            FastOp::LoadAt { base, len } => {
                if sp == 0 {
                    trap_bad_code!();
                }
                let i = tos as i32;
                tos = match element(base, len, i) {
                    Some(at) => cells.get(at).copied().unwrap_or(0),
                    None => {
                        record_oob(faults, c.entry, pc - 1, base, false, i);
                        0
                    }
                };
            }
            FastOp::StoreAt { base, len } => {
                let v = pop!();
                store_at!(base, len, pop_int!(), v, pc - 1);
            }
            FastOp::LoadPoly(n) => push!(poly.get(usize::from(n)).copied().unwrap_or(0)),
            FastOp::StorePoly(n) => {
                let v = pop!();
                if let Some(cell) = poly.get_mut(usize::from(n)) {
                    *cell = v;
                }
            }
            FastOp::StorePolyDefault(n) => {
                let v = pop!();
                if let Some(default) = poly_defaults.get_mut(usize::from(n)) {
                    *default = v;
                }
                if let Some(cell) = poly.get_mut(usize::from(n)) {
                    *cell = v;
                }
            }
            FastOp::TLoad(n) => push_text!(texts.get(n as usize).copied().unwrap_or(Text::EMPTY)),
            FastOp::TStore(n) => {
                let t = pop_text!();
                if let Some(cell) = texts.get_mut(n as usize) {
                    *cell = t;
                }
            }
            FastOp::TLoadAt { base, len } => {
                let i = pop_int!();
                match element(base, len, i) {
                    Some(at) => push_text!(texts.get(at).copied().unwrap_or(Text::EMPTY)),
                    None => {
                        record_oob(faults, c.entry, pc - 1, base, true, i);
                        push_text!(Text::EMPTY);
                    }
                }
            }
            FastOp::TStoreAt { base, len } => {
                let t = pop_text!();
                let i = pop_int!();
                match element(base, len, i).and_then(|at| texts.get_mut(at)) {
                    Some(cell) => *cell = t,
                    None => record_oob(faults, c.entry, pc - 1, base, true, i),
                }
            }
            FastOp::TFromInt => {
                let mut t = Text::EMPTY;
                t.push_fmt(format_args!("{}", pop_int!()));
                push_text!(t);
            }
            FastOp::TFromReal => {
                let mut t = Text::EMPTY;
                t.push_real(pop_real!());
                push_text!(t);
            }
            FastOp::TConcat => {
                let b = pop_text!();
                let mut a = pop_text!();
                if !a.push(b.as_str()) {
                    cold_path();
                    faults.first_callback_entry.get_or_insert(c.entry);
                    faults.texts_cut += 1;
                }
                push_text!(a);
            }
            FastOp::IAdd => {
                let b = pop_int!();
                replace_tos!(i64::from((tos as i32).wrapping_add(b)));
            }
            FastOp::ISub => {
                let b = pop_int!();
                replace_tos!(i64::from((tos as i32).wrapping_sub(b)));
            }
            FastOp::IMul => {
                let b = pop_int!();
                replace_tos!(i64::from((tos as i32).wrapping_mul(b)));
            }
            FastOp::IDiv
            | FastOp::IMod
            | FastOp::IAnd
            | FastOp::IOr
            | FastOp::IXor
            | FastOp::IShl
            | FastOp::IShr => {
                let b = pop_int!();
                if sp == 0 {
                    trap_bad_code!();
                }
                let a = tos as i32;
                let v = match op {
                    FastOp::IDiv | FastOp::IMod if b == 0 => {
                        record_div_zero(faults, c.entry, pc - 1);
                        0
                    }
                    FastOp::IDiv => a.wrapping_div(b),
                    FastOp::IMod => a.wrapping_rem(b),
                    FastOp::IAnd => a & b,
                    FastOp::IOr => a | b,
                    FastOp::IXor => a ^ b,
                    FastOp::IShl => a.wrapping_shl(b as u32),
                    _ => a.wrapping_shr(b as u32),
                };
                tos = i64::from(v);
            }
            FastOp::INeg => replace_tos!(i64::from((tos as i32).wrapping_neg())),
            FastOp::IBitNot => replace_tos!(i64::from(!(tos as i32))),
            FastOp::FAdd | FastOp::FSub | FastOp::FMul | FastOp::FDiv | FastOp::FMod => {
                let b = pop_real!();
                if sp == 0 {
                    trap_bad_code!();
                }
                let a = f64::from_bits(tos as u64);
                let v = match op {
                    FastOp::FAdd => a + b,
                    FastOp::FSub => a - b,
                    FastOp::FMul => a * b,
                    FastOp::FDiv => a / b,
                    _ => a % b,
                };
                tos = from_real(v);
            }
            FastOp::FNeg => replace_tos!(from_real(-f64::from_bits(tos as u64))),
            FastOp::ICmp(cmp) => {
                let b = pop_int!();
                if sp == 0 {
                    trap_bad_code!();
                }
                tos = i64::from(compare(cmp, (tos as i32).cmp(&b)));
            }
            FastOp::FCmp(cmp) => {
                let b = pop_real!();
                if sp == 0 {
                    trap_bad_code!();
                }
                let ordering = f64::from_bits(tos as u64).partial_cmp(&b);
                tos = i64::from(
                    ordering.is_some_and(|o| compare(cmp, o))
                        || (cmp == Cmp::Ne && ordering.is_none()),
                );
            }
            FastOp::Not => replace_tos!(i64::from(tos == 0)),
            FastOp::IntToReal => replace_tos!(from_real(f64::from(tos as i32))),
            FastOp::RealToInt(nan) => {
                if sp == 0 {
                    trap_bad_code!();
                }
                let a = f64::from_bits(tos as u64);
                tos = i64::from(if a.is_nan() { nan } else { a as i32 });
            }
            FastOp::Jump(to) => pc = to,
            FastOp::JumpIfZero(to) => branch!(pop!() != 0, 0, to),
            FastOp::LoopCheck { exit } => loop_check!(exit),
            FastOp::LoopExit => c.loop_hash = 0,
            FastOp::Call(to) => {
                if c.frames.len() == c.frames.capacity() {
                    trap_overflow!();
                }
                c.frames.push(pc);
                pc = to;
            }
            FastOp::Ret => match c.frames.pop() {
                Some(back) => {
                    c.loop_hash = 0;
                    pc = back;
                }
                None => leave!(Step::Done),
            },
            FastOp::Exit => leave!(Step::Done),

            // ---- Superinstructions ----
            FastOp::Move {
                kinds,
                from_val,
                to_val,
            } => {
                let v = slot_k!(kinds, from_val);
                write_k!(kinds >> 2, to_val, v);
                pc += 1;
            }
            FastOp::DupBranchEq { val, to } => {
                if sp == 0 {
                    trap_bad_code!();
                }
                branch!((tos as i32) == val, 3, to);
            }
            FastOp::HostStore0 {
                action,
                to_kind,
                to_val,
            } => {
                if groups >= 0 && action == Action::NumGroups {
                    c.hosted = true;
                    write_k!(to_kind, to_val, groups);
                    pc += 1;
                    continue;
                }
                c.hosted |= action != Action::Message;
                if let Some(v) = host.query(action, &[]) {
                    write_k!(to_kind, to_val, i64::from(v));
                    pc += 1;
                    continue;
                }
                match host_call_slow(
                    action,
                    c.context,
                    c.no_wait,
                    &mut c.host_waiting,
                    &mut c.skip_host_wait,
                    &mut c.waits,
                    &[],
                    &[],
                    cells,
                    texts,
                    text_out,
                    host,
                ) {
                    HostCallOutcome::Wait(micros) => {
                        pc -= 1;
                        loop_count = 0;
                        leave!(Step::Wait(micros));
                    }
                    HostCallOutcome::Value(value) => {
                        let v = match value {
                            HostValue::Int(i) => i64::from(i),
                            _ => 0,
                        };
                        write_k!(to_kind, to_val, v);
                        pc += 1;
                    }
                }
            }
            FastOp::HostStore1 {
                action,
                kinds,
                arg_val,
                to_val,
            } => {
                c.hosted |= action != Action::Message;
                let arg = [slot_k!(kinds, arg_val)];
                if let Some(v) = host.query(action, &arg) {
                    write_k!(kinds >> 2, to_val, i64::from(v));
                    pc += 2;
                    continue;
                }
                match host_call_slow(
                    action,
                    c.context,
                    c.no_wait,
                    &mut c.host_waiting,
                    &mut c.skip_host_wait,
                    &mut c.waits,
                    &arg,
                    &[],
                    cells,
                    texts,
                    text_out,
                    host,
                ) {
                    HostCallOutcome::Wait(micros) => {
                        pc -= 1;
                        loop_count = 0;
                        leave!(Step::Wait(micros));
                    }
                    HostCallOutcome::Value(value) => {
                        let v = match value {
                            HostValue::Int(i) => i64::from(i),
                            _ => 0,
                        };
                        write_k!(kinds >> 2, to_val, v);
                        pc += 2;
                    }
                }
            }
            FastOp::HostCall1 {
                action,
                arg_kind,
                arg_val,
            } => {
                c.hosted |= action != Action::Message;
                let arg = [slot_k!(arg_kind, arg_val)];
                if host.query(action, &arg).is_some() {
                    pc += 1;
                    continue;
                }
                if let HostCallOutcome::Wait(micros) = host_call_slow(
                    action,
                    c.context,
                    c.no_wait,
                    &mut c.host_waiting,
                    &mut c.skip_host_wait,
                    &mut c.waits,
                    &arg,
                    &[],
                    cells,
                    texts,
                    text_out,
                    host,
                ) {
                    pc -= 1;
                    loop_count = 0;
                    leave!(Step::Wait(micros));
                }
                pc += 1;
            }
            FastOp::HostPop {
                action,
                ints,
                texts: text_args,
            } => {
                let (ints, text_args) = (usize::from(ints), usize::from(text_args));
                if sp < ints || c.texts.len() < text_args {
                    trap_bad_code!();
                }
                let int_from = sp - ints;
                let text_from = c.texts.len() - text_args;
                flush!();
                let args = stack.get(int_from + 1..=sp).unwrap_or_default();
                c.hosted |= action != Action::Message;
                if host.query(action, args).is_none() {
                    let targs = c.texts.get(text_from..).unwrap_or_default();
                    if let HostCallOutcome::Wait(micros) = host_call_slow(
                        action,
                        c.context,
                        c.no_wait,
                        &mut c.host_waiting,
                        &mut c.skip_host_wait,
                        &mut c.waits,
                        args,
                        targs,
                        cells,
                        texts,
                        text_out,
                        host,
                    ) {
                        pc -= 1;
                        loop_count = 0;
                        leave!(Step::Wait(micros));
                    }
                }
                sp = int_from;
                tos = stack.get(sp).copied().unwrap_or(0);
                if text_args != 0 {
                    c.texts.truncate(text_from);
                }
                pc += 1;
            }
            FastOp::LoadAtTo {
                base,
                len,
                kinds,
                idx_val,
                to_val,
            } => {
                let i = src_k!(kinds, idx_val);
                let v = match element(u32::from(base), u32::from(len), i) {
                    Some(at) => cells.get(at).copied().unwrap_or(0),
                    None => {
                        record_oob(faults, c.entry, pc, u32::from(base), false, i);
                        0
                    }
                };
                write_k!(kinds >> 2, to_val, v);
                pc += 2;
            }
            FastOp::StoreAtCell {
                base,
                len,
                kinds,
                idx_val,
                v_val,
            } => {
                let i = src_k!(kinds, idx_val);
                let v = slot_k!(kinds >> 2, v_val);
                store_at!(u32::from(base), u32::from(len), i, v, pc + 1);
                pc += 2;
            }
            FastOp::BinTo {
                bin,
                kinds,
                a_val,
                b_val,
                to_val,
            } => {
                let res = bin.apply(src_k!(kinds, a_val), src_k!(kinds >> 2, b_val));
                write_k!(kinds >> 4, to_val, i64::from(res));
                pc += 3;
            }
            FastOp::Branch {
                cmp,
                kinds,
                a_val,
                b_val,
                to,
            } => branch!(
                compare(cmp, src_k!(kinds, a_val).cmp(&src_k!(kinds >> 2, b_val))),
                3,
                to
            ),
            FastOp::Bin {
                bin,
                kinds,
                a_val,
                b_val,
            } => {
                push!(i64::from(
                    bin.apply(src_k!(kinds, a_val), src_k!(kinds >> 2, b_val))
                ));
                pc += 2;
            }
            FastOp::BranchTop {
                cmp,
                b_kind,
                b_val,
                to,
            } => branch!(compare(cmp, pop_int!().cmp(&src_k!(b_kind, b_val))), 2, to),
            FastOp::BinTop { bin, b_kind, b_val } => {
                replace_tos!(i64::from(bin.apply(tos as i32, src_k!(b_kind, b_val))));
                pc += 1;
            }
            FastOp::LoadAtCell { base, len, i } => {
                let idx = cells.get(i as usize).copied().unwrap_or(0) as i32;
                load_at!(base, len, idx, pc);
                pc += 1;
            }
            FastOp::LoadAtBin {
                base,
                len,
                bin,
                kinds,
                a_val,
                b_val,
            } => {
                let idx = bin.apply(src_k!(kinds, a_val), src_k!(kinds >> 2, b_val));
                load_at!(u32::from(base), u32::from(len), idx, pc + 2);
                pc += 3;
            }
            FastOp::LoadAtTop {
                base,
                len,
                bin,
                b_kind,
                b_val,
            } => {
                if sp == 0 {
                    trap_bad_code!();
                }
                let idx = bin.apply(tos as i32, src_k!(b_kind, b_val));
                tos = match element(base, len, idx) {
                    Some(at) => cells.get(at).copied().unwrap_or(0),
                    None => {
                        record_oob(faults, c.entry, pc + 1, base, false, idx);
                        0
                    }
                };
                pc += 2;
            }
            FastOp::CmpTop { cmp, b_kind, b_val } => {
                replace_tos!(i64::from(compare(
                    cmp,
                    (tos as i32).cmp(&src_k!(b_kind, b_val))
                )));
                pc += 1;
            }
            FastOp::CmpAnd { cmp } => {
                let (b, a) = (pop_int!(), pop_int!());
                replace_tos!(i64::from((tos as i32) & i32::from(compare(cmp, a.cmp(&b)))));
                pc += 1;
            }
            FastOp::CmpTopAnd { cmp, b_kind, b_val } => {
                let a = pop_int!();
                replace_tos!(i64::from(
                    (tos as i32) & i32::from(compare(cmp, a.cmp(&src_k!(b_kind, b_val))))
                ));
                pc += 2;
            }
            FastOp::AndJump { to } => {
                let (b, a) = (pop_int!(), pop_int!());
                branch!(a & b != 0, 1, to);
            }
            FastOp::AndTopJump { b_kind, b_val, to } => {
                branch!(pop_int!() & src_k!(b_kind, b_val) != 0, 2, to);
            }
            FastOp::CmpJump { cmp, to } => {
                let (b, a) = (pop_int!(), pop_int!());
                branch!(compare(cmp, a.cmp(&b)), 1, to);
            }
            FastOp::BinStore {
                bin,
                to_kind,
                to_val,
            } => {
                let (b, a) = (pop_int!(), pop_int!());
                write_k!(to_kind, to_val, i64::from(bin.apply(a, b)));
                pc += 1;
            }
            FastOp::BinBin { inner, outer } => {
                let (z, y) = (pop_int!(), pop_int!());
                replace_tos!(i64::from(outer.apply(tos as i32, inner.apply(y, z))));
                pc += 1;
            }
            FastOp::LoopJump { top, exit } => {
                pc = top + 1;
                loop_check!(exit);
            }
            FastOp::NextTurn {
                flags,
                x_val,
                by,
                top,
            } => {
                let cell = match flags & 3 {
                    KIND_CELL => cells.get_mut(x_val as usize),
                    KIND_POLY => poly.get_mut(x_val as usize),
                    _ => None,
                };
                if let Some(cell) = cell {
                    *cell = i64::from((*cell as i32).wrapping_add(by));
                }
                if flags & 4 != 0 {
                    pc = top + 1;
                    loop_check!(match code.get(top as usize) {
                        Some(&FastOp::LoopCheck { exit }) => exit,
                        _ => top,
                    });
                } else {
                    pc = top;
                }
            }
            FastOp::StoreAtSrc {
                base,
                len,
                v_kind,
                v_val,
            } => {
                let v = slot_k!(v_kind, v_val);
                store_at!(base, len, pop_int!(), v, pc);
                pc += 1;
            }
            FastOp::Wait => {
                let micros = pop!();
                loop_count = 0;
                c.host_waiting = false;
                if !c.no_wait && micros > 0 {
                    c.waits = c.waits.wrapping_add(1);
                    leave!(Step::Wait(micros as u64));
                }
            }
            FastOp::Host {
                action,
                ints,
                texts: text_args,
                returns,
            } => {
                if groups >= 0 && action == Action::NumGroups {
                    c.hosted = true;
                    push!(groups);
                    continue;
                }
                // Zero-flush fast path for 0-arg and 1-arg non-pure host queries.
                if text_args == 0 && !action.is_pure() && action != Action::ExposeControls {
                    if ints == 0 && returns == Returns::Int {
                        c.hosted |= action != Action::Message;
                        if let Some(v) = host.query(action, &[]) {
                            push!(i64::from(v));
                            continue;
                        }
                    } else if ints == 1 && returns == Returns::Int && sp >= 1 {
                        c.hosted |= action != Action::Message;
                        if let Some(v) = host.query(action, &[tos]) {
                            tos = i64::from(v);
                            continue;
                        }
                    }
                }
                let (ints, text_args) = (usize::from(ints), usize::from(text_args));
                if sp < ints || c.texts.len() < text_args {
                    trap_bad_code!();
                }
                if action == Action::ExposeControls {
                    *exposed_controls = true;
                }
                let int_from = sp - ints;
                let text_from = c.texts.len() - text_args;
                flush!();
                let args = stack.get(int_from + 1..=sp).unwrap_or_default();
                if action.is_pure()
                    && let Some(value) = pure::eval(action, args, cells)
                {
                    sp = int_from;
                    tos = stack.get(sp).copied().unwrap_or(0);
                    if text_args != 0 {
                        c.texts.truncate(text_from);
                    }
                    match (returns, value) {
                        (Returns::Nothing, _) => {}
                        (Returns::Int, HostValue::Int(v)) => push!(i64::from(v)),
                        (Returns::Real, HostValue::Real(v)) => push!(from_real(v)),
                        (Returns::Int, _) => push!(0),
                        (Returns::Real, _) => push!(from_real(0.0)),
                        (Returns::Text, _) => push_text!(Text::EMPTY),
                    }
                    continue;
                }
                c.hosted |= action != Action::Message;
                if let Some(v) = host.query(action, args) {
                    sp = int_from;
                    tos = stack.get(sp).copied().unwrap_or(0);
                    if text_args != 0 {
                        c.texts.truncate(text_from);
                    }
                    match returns {
                        Returns::Nothing => {}
                        Returns::Int => push!(i64::from(v)),
                        Returns::Real => push!(from_real(0.0)),
                        Returns::Text => push_text!(Text::EMPTY),
                    }
                    continue;
                }
                let targs = c.texts.get(text_from..).unwrap_or_default();
                let value = match host_call_slow(
                    action,
                    c.context,
                    c.no_wait,
                    &mut c.host_waiting,
                    &mut c.skip_host_wait,
                    &mut c.waits,
                    args,
                    targs,
                    cells,
                    texts,
                    text_out,
                    host,
                ) {
                    HostCallOutcome::Wait(micros) => {
                        pc -= 1;
                        loop_count = 0;
                        leave!(Step::Wait(micros));
                    }
                    HostCallOutcome::Value(v) => v,
                };
                sp = int_from;
                tos = stack.get(sp).copied().unwrap_or(0);
                if text_args != 0 {
                    c.texts.truncate(text_from);
                }
                match (returns, value) {
                    (Returns::Nothing, _) => {}
                    (Returns::Int, HostValue::Int(v)) => push!(i64::from(v)),
                    (Returns::Real, HostValue::Real(v)) => push!(from_real(v)),
                    (Returns::Text, HostValue::Text) => push_text!(*text_out),
                    (Returns::Int, _) => push!(0),
                    (Returns::Real, _) => push!(from_real(0.0)),
                    (Returns::Text, _) => push_text!(Text::EMPTY),
                }
            }
        }
    }
}

enum HostCallOutcome {
    Value(HostValue),
    Wait(u64),
}

#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn host_call_slow(
    action: Action,
    context: u64,
    no_wait: bool,
    host_waiting: &mut bool,
    skip_host_wait: &mut bool,
    waits: &mut u32,
    ints: &[i64],
    text_args: &[Text],
    cells: &mut [i64],
    texts: &mut [Text],
    text_out: &mut Text,
    host: &mut dyn HostApi,
) -> HostCallOutcome {
    text_out.clear();
    let value = host.call(HostCall {
        action,
        context,
        ints,
        texts: text_args,
        cells,
        text_cells: texts,
        text_out,
    });
    if let HostValue::Wait(micros) = value {
        if !no_wait && !std::mem::take(skip_host_wait) {
            cold_path();
            *host_waiting = true;
            *waits = waits.wrapping_add(1);
            return HostCallOutcome::Wait(micros);
        }
        *host_waiting = false;
    } else {
        *host_waiting = false;
        *skip_host_wait = false;
    }
    HostCallOutcome::Value(value)
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn loop_check_slow(
    exit: u32,
    pc: &mut u32,
    loop_count: &mut u32,
    fuel: &mut u32,
    cells: &[i64],
    texts: &[Text],
    poly: &[i64],
    stack: &[i64],
    text_stack: &[Text],
    entry: u32,
    hosted: &mut bool,
    loop_hash: &mut u64,
    waits: &mut u32,
    faults: &mut Faults,
) -> Option<Step> {
    let loop_probe_at = LOOP_PROBE
        .max(u32::try_from(cells.len() + poly.len()).unwrap_or(u32::MAX))
        .min(LOOP_LIMIT);
    if *loop_count >= loop_probe_at {
        let mut stuck = false;
        if loop_count.is_power_of_two() {
            *loop_hash = if std::mem::take(hosted) {
                0
            } else {
                let hash = state_hash(cells, texts, poly, stack, text_stack);
                stuck = hash == *loop_hash;
                hash
            };
        }
        if *loop_count >= LOOP_LIMIT {
            faults.first_callback_entry.get_or_insert(entry);
            faults.loop_limits += 1;
            *pc = exit;
        } else if stuck {
            faults.first_callback_entry.get_or_insert(entry);
            faults.loop_limits += 1;
            *loop_count = 0;
            *pc = exit;
        }
    }
    if *fuel != 0 {
        if *fuel == 1 {
            *fuel = 0;
            *waits = waits.wrapping_add(1);
            return Some(Step::Yield);
        }
        *fuel -= 1;
    }
    None
}

#[inline(always)]
fn element(base: u32, len: u32, index: i32) -> Option<usize> {
    let i = u32::try_from(index).ok().filter(|&i| i < len)?;
    Some(base as usize + i as usize)
}

#[inline(always)]
fn compare(cmp: Cmp, o: std::cmp::Ordering) -> bool {
    use std::cmp::Ordering::{Equal, Greater, Less};
    match cmp {
        Cmp::Eq => o == Equal,
        Cmp::Ne => o != Equal,
        Cmp::Lt => o == Less,
        Cmp::Le => o != Greater,
        Cmp::Gt => o == Greater,
        Cmp::Ge => o != Less,
    }
}

#[cold]
#[inline(never)]
fn record_oob(faults: &mut Faults, entry: u32, pc: u32, base: u32, text: bool, index: i32) {
    faults.first_callback_entry.get_or_insert(entry);
    faults.out_of_range += 1;
    faults.first_out_of_range_pc.get_or_insert(pc);
    faults.first_out_of_range.get_or_insert((base, text, index));
}

#[cold]
#[inline(never)]
fn record_div_zero(faults: &mut Faults, entry: u32, pc: u32) {
    faults.first_callback_entry.get_or_insert(entry);
    faults.divide_by_zero += 1;
    faults.first_divide_by_zero.get_or_insert(pc);
}

#[cold]
#[inline(never)]
fn state_hash(
    cells: &[i64],
    texts: &[Text],
    poly: &[i64],
    stack: &[i64],
    text_stack: &[Text],
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cells.hash(&mut h);
    poly.hash(&mut h);
    stack.hash(&mut h);
    for t in texts.iter().chain(text_stack) {
        t.as_str().hash(&mut h);
    }
    h.finish()
}
