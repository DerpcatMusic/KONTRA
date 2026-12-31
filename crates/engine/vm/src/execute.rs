//! The interpreter loop: runs one coroutine until it ends or waits.

use std::hash::{Hash, Hasher};
use std::hint::cold_path;

use crate::{
    Action, Cmp, Coroutine, Faults, HostApi, HostCall, HostValue, LOOP_LIMIT, LOOP_PROBE, Op,
    Program, Returns, Src, Step, Text, pure,
};

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute(
    program: &Program,
    cells: &mut [i64],
    texts: &mut [Text],
    poly: &mut [i64],
    poly_defaults: &mut [i64],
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
    let code: &[Op] = &program.code;
    let groups = host.groups();
    let stack = &mut c.stack[..];
    let room = stack.len().saturating_sub(1);
    let mut tos = stack.get(sp).copied().unwrap_or(0);
    // Reused across `Op::Host` calls so non-text host actions avoid zeroing
    // 322 bytes on every iteration (`text_out.clear()` is a 2-byte store).
    let mut text_out = Text::EMPTY;
    let loop_probe_at = LOOP_PROBE
        .max(u32::try_from(cells.len() + poly.len()).unwrap_or(u32::MAX))
        .min(LOOP_LIMIT);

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
    // Updates TOS in place without a redundant stack memory load/store pair.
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
    // A fused op's operand: the slot value its plain op would have pushed.
    macro_rules! slot {
        ($s:expr) => {
            match $s {
                Src::Cell(n) => cells.get(n as usize).copied().unwrap_or(0),
                Src::Poly(n) => poly.get(usize::from(n)).copied().unwrap_or(0),
                Src::Int(v) => i64::from(v),
            }
        };
    }
    macro_rules! src {
        ($s:expr) => {
            slot!($s) as i32
        };
    }
    macro_rules! write_src {
        ($to:expr, $val:expr) => {{
            let v: i64 = $val;
            let cell = match $to {
                Src::Cell(n) => cells.get_mut(n as usize),
                Src::Poly(n) => poly.get_mut(usize::from(n)),
                Src::Int(_) => None,
            };
            if let Some(cell) = cell {
                *cell = v;
            }
        }};
    }
    macro_rules! load_at {
        ($base:expr, $len:expr, $idx:expr, $fault_pc:expr) => {{
            let i: i32 = $idx;
            match element($base, $len, i) {
                Some(at) => push!(cells.get(at).copied().unwrap_or(0)),
                None => {
                    record_oob(faults, c.entry, $fault_pc, $base, false, i);
                    push!(0);
                }
            }
        }};
    }
    macro_rules! store_at {
        ($base:expr, $len:expr, $idx:expr, $val:expr, $fault_pc:expr) => {{
            let (i, v): (i32, i64) = ($idx, $val);
            match element($base, $len, i).and_then(|at| cells.get_mut(at)) {
                Some(cell) => *cell = v,
                None => record_oob(faults, c.entry, $fault_pc, $base, false, i),
            }
        }};
    }
    macro_rules! branch {
        ($cond:expr, $skip:expr, $to:expr) => {
            pc = if $cond { pc + $skip } else { $to }
        };
    }
    // `loop_check(exit)`: counts a turn, leaving at the limit or when stuck.
    macro_rules! loop_check {
        ($exit:expr) => {{
            let exit: u32 = $exit;
            loop_count += 1;
            c.turns = c.turns.wrapping_add(1);
            if loop_count >= loop_probe_at {
                cold_path();
                let mut stuck = false;
                if loop_count.is_power_of_two() {
                    c.loop_hash = if std::mem::take(&mut c.hosted) {
                        0
                    } else {
                        flush!();
                        let hash = state_hash(
                            cells,
                            texts,
                            poly,
                            stack.get(1..=sp).unwrap_or_default(),
                            &c.texts,
                        );
                        stuck = hash == c.loop_hash;
                        hash
                    };
                }
                if loop_count >= LOOP_LIMIT {
                    faults.first_callback_entry.get_or_insert(c.entry);
                    faults.loop_limits += 1;
                    pc = exit;
                } else if stuck {
                    faults.first_callback_entry.get_or_insert(c.entry);
                    faults.loop_limits += 1;
                    loop_count = 0;
                    pc = exit;
                }
            }
            if fuel != 0 {
                cold_path();
                if fuel == 1 {
                    fuel = 0;
                    c.waits = c.waits.wrapping_add(1);
                    leave!(Step::Yield);
                }
                fuel -= 1;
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
            Op::Int(v) => push!(i64::from(v)),
            Op::Real(v) => push!(from_real(v)),
            Op::Text(n) => push_text!(
                program
                    .texts
                    .get(n as usize)
                    .copied()
                    .unwrap_or(Text::EMPTY)
            ),
            Op::Pop => {
                pop!();
            }
            Op::Dup => {
                if sp == 0 {
                    trap_bad_code!();
                }
                push!(tos);
            }
            Op::Load(n) => push!(cells.get(n as usize).copied().unwrap_or(0)),
            Op::Store(n) => {
                let v = pop!();
                if let Some(cell) = cells.get_mut(n as usize) {
                    *cell = v;
                }
            }
            Op::LoadAt { base, len } => {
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
            Op::StoreAt { base, len } => {
                let v = pop!();
                store_at!(base, len, pop_int!(), v, pc - 1);
            }
            Op::LoadPoly(n) => push!(poly.get(usize::from(n)).copied().unwrap_or(0)),
            Op::StorePoly(n) => {
                let v = pop!();
                if let Some(cell) = poly.get_mut(usize::from(n)) {
                    *cell = v;
                }
            }
            Op::StorePolyDefault(n) => {
                let v = pop!();
                if let Some(default) = poly_defaults.get_mut(usize::from(n)) {
                    *default = v;
                }
                if let Some(cell) = poly.get_mut(usize::from(n)) {
                    *cell = v;
                }
            }
            Op::TLoad(n) => push_text!(texts.get(n as usize).copied().unwrap_or(Text::EMPTY)),
            Op::TStore(n) => {
                let t = pop_text!();
                if let Some(cell) = texts.get_mut(n as usize) {
                    *cell = t;
                }
            }
            Op::TLoadAt { base, len } => {
                let i = pop_int!();
                match element(base, len, i) {
                    Some(at) => push_text!(texts.get(at).copied().unwrap_or(Text::EMPTY)),
                    None => {
                        record_oob(faults, c.entry, pc - 1, base, true, i);
                        push_text!(Text::EMPTY);
                    }
                }
            }
            Op::TStoreAt { base, len } => {
                let t = pop_text!();
                let i = pop_int!();
                match element(base, len, i).and_then(|at| texts.get_mut(at)) {
                    Some(cell) => *cell = t,
                    None => record_oob(faults, c.entry, pc - 1, base, true, i),
                }
            }
            Op::TFromInt => {
                let mut t = Text::EMPTY;
                t.push_fmt(format_args!("{}", pop_int!()));
                push_text!(t);
            }
            Op::TFromReal => {
                let mut t = Text::EMPTY;
                t.push_real(pop_real!());
                push_text!(t);
            }
            Op::TConcat => {
                let b = pop_text!();
                let mut a = pop_text!();
                if !a.push(b.as_str()) {
                    cold_path();
                    faults.first_callback_entry.get_or_insert(c.entry);
                    faults.texts_cut += 1;
                }
                push_text!(a);
            }
            Op::IAdd => {
                let b = pop_int!();
                replace_tos!(i64::from((tos as i32).wrapping_add(b)));
            }
            Op::ISub => {
                let b = pop_int!();
                replace_tos!(i64::from((tos as i32).wrapping_sub(b)));
            }
            Op::IMul => {
                let b = pop_int!();
                replace_tos!(i64::from((tos as i32).wrapping_mul(b)));
            }
            Op::IDiv | Op::IMod | Op::IAnd | Op::IOr | Op::IXor | Op::IShl | Op::IShr => {
                let b = pop_int!();
                if sp == 0 {
                    trap_bad_code!();
                }
                let a = tos as i32;
                let v = match op {
                    Op::IDiv | Op::IMod if b == 0 => {
                        record_div_zero(faults, c.entry, pc - 1);
                        0
                    }
                    Op::IDiv => a.wrapping_div(b),
                    Op::IMod => a.wrapping_rem(b),
                    Op::IAnd => a & b,
                    Op::IOr => a | b,
                    Op::IXor => a ^ b,
                    Op::IShl => a.wrapping_shl(b as u32),
                    _ => a.wrapping_shr(b as u32),
                };
                tos = i64::from(v);
            }
            Op::INeg => replace_tos!(i64::from((tos as i32).wrapping_neg())),
            Op::IBitNot => replace_tos!(i64::from(!(tos as i32))),
            Op::FAdd | Op::FSub | Op::FMul | Op::FDiv | Op::FMod => {
                let b = pop_real!();
                if sp == 0 {
                    trap_bad_code!();
                }
                let a = f64::from_bits(tos as u64);
                let v = match op {
                    Op::FAdd => a + b,
                    Op::FSub => a - b,
                    Op::FMul => a * b,
                    Op::FDiv => a / b,
                    _ => a % b,
                };
                tos = from_real(v);
            }
            Op::FNeg => replace_tos!(from_real(-f64::from_bits(tos as u64))),
            Op::ICmp(cmp) => {
                let b = pop_int!();
                if sp == 0 {
                    trap_bad_code!();
                }
                tos = i64::from(compare(cmp, (tos as i32).cmp(&b)));
            }
            Op::FCmp(cmp) => {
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
            Op::Not => replace_tos!(i64::from(tos == 0)),
            Op::IntToReal => replace_tos!(from_real(f64::from(tos as i32))),
            Op::RealToInt(nan) => {
                if sp == 0 {
                    trap_bad_code!();
                }
                let a = f64::from_bits(tos as u64);
                tos = i64::from(if a.is_nan() { nan } else { a as i32 });
            }
            Op::Jump(to) => pc = to,
            Op::JumpIfZero(to) => branch!(pop!() != 0, 0, to),
            Op::LoopCheck { exit } => loop_check!(exit),
            Op::LoopExit => c.loop_hash = 0,
            Op::Call(to) => {
                if c.frames.len() == c.frames.capacity() {
                    trap_overflow!();
                }
                c.frames.push(pc);
                pc = to;
            }
            Op::Ret => match c.frames.pop() {
                Some(back) => {
                    c.loop_hash = 0;
                    pc = back;
                }
                None => leave!(Step::Done),
            },
            Op::Exit => leave!(Step::Done),
            Op::BinTo { bin, a, b, to } => {
                write_src!(to, i64::from(bin.apply(src!(a), src!(b))));
                pc += 3;
            }
            Op::Branch { cmp, a, b, to } => branch!(compare(cmp, src!(a).cmp(&src!(b))), 3, to),
            Op::Bin { bin, a, b } => {
                push!(i64::from(bin.apply(src!(a), src!(b))));
                pc += 2;
            }
            Op::BranchTop { cmp, b, to } => branch!(compare(cmp, pop_int!().cmp(&src!(b))), 2, to),
            Op::BinTop { bin, b } => {
                replace_tos!(i64::from(bin.apply(tos as i32, src!(b))));
                pc += 1;
            }
            Op::LoadAtCell { base, len, i } => {
                load_at!(base, len, src!(Src::Cell(i)), pc);
                pc += 1;
            }
            Op::LoadAtBin {
                base,
                len,
                bin,
                a,
                b,
            } => {
                load_at!(base, len, bin.apply(src!(a), src!(b)), pc + 2);
                pc += 3;
            }
            Op::LoadAtTop { base, len, bin, b } => {
                if sp == 0 {
                    trap_bad_code!();
                }
                let idx = bin.apply(tos as i32, src!(b));
                tos = match element(base, len, idx) {
                    Some(at) => cells.get(at).copied().unwrap_or(0),
                    None => {
                        record_oob(faults, c.entry, pc + 1, base, false, idx);
                        0
                    }
                };
                pc += 2;
            }
            Op::CmpTop { cmp, b } => {
                replace_tos!(i64::from(compare(cmp, (tos as i32).cmp(&src!(b)))));
                pc += 1;
            }
            Op::CmpAnd { cmp } => {
                let (b, a) = (pop_int!(), pop_int!());
                replace_tos!(i64::from((tos as i32) & i32::from(compare(cmp, a.cmp(&b)))));
                pc += 1;
            }
            Op::CmpTopAnd { cmp, b } => {
                let a = pop_int!();
                replace_tos!(i64::from(
                    (tos as i32) & i32::from(compare(cmp, a.cmp(&src!(b))))
                ));
                pc += 2;
            }
            Op::AndJump { to } => {
                let (b, a) = (pop_int!(), pop_int!());
                branch!(a & b != 0, 1, to);
            }
            Op::AndTopJump { b, to } => branch!(pop_int!() & src!(b) != 0, 2, to),
            Op::CmpJump { cmp, to } => {
                let (b, a) = (pop_int!(), pop_int!());
                branch!(compare(cmp, a.cmp(&b)), 1, to);
            }
            Op::BinStore { bin, to } => {
                let (b, a) = (pop_int!(), pop_int!());
                write_src!(to, i64::from(bin.apply(a, b)));
                pc += 1;
            }
            Op::BinBin { inner, outer } => {
                let (z, y) = (pop_int!(), pop_int!());
                replace_tos!(i64::from(outer.apply(tos as i32, inner.apply(y, z))));
                pc += 1;
            }
            Op::LoopJump { top, exit } => {
                pc = top + 1;
                loop_check!(exit);
            }
            Op::NextTurn { x, by, top, check } => {
                write_src!(x, i64::from(src!(x).wrapping_add(by)));
                match check {
                    Some(exit) => {
                        pc = top + 1;
                        loop_check!(exit);
                    }
                    None => pc = top,
                }
            }
            Op::StoreAtSrc { base, len, v } => {
                let v = slot!(v);
                store_at!(base, len, pop_int!(), v, pc);
                pc += 1;
            }
            Op::Wait => {
                let micros = pop!();
                loop_count = 0;
                c.host_waiting = false;
                if !c.no_wait && micros > 0 {
                    c.waits = c.waits.wrapping_add(1);
                    leave!(Step::Wait(micros as u64));
                }
            }
            Op::Host {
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
                // Fast path: pure builtins and zero-side-effect host queries skip
                // constructing the 324-byte `Text::EMPTY` output slot on the stack.
                if let Some(value) = action
                    .is_pure()
                    .then(|| pure::eval(action, args, cells))
                    .flatten()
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
                // A message changes nothing the loop can read.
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
                text_out.clear();
                let value = host.call(HostCall {
                    action,
                    context: c.context,
                    ints: args,
                    texts: c.texts.get(text_from..).unwrap_or_default(),
                    cells,
                    text_cells: texts,
                    text_out: &mut text_out,
                });
                if let HostValue::Wait(micros) = value {
                    if !c.no_wait && !std::mem::take(&mut c.skip_host_wait) {
                        cold_path();
                        c.host_waiting = true;
                        pc -= 1;
                        loop_count = 0;
                        c.waits = c.waits.wrapping_add(1);
                        leave!(Step::Wait(micros));
                    }
                    c.host_waiting = false;
                } else {
                    c.host_waiting = false;
                    c.skip_host_wait = false;
                }
                sp = int_from;
                tos = stack.get(sp).copied().unwrap_or(0);
                if text_args != 0 {
                    c.texts.truncate(text_from);
                }
                match (returns, value) {
                    (Returns::Nothing, _) => {}
                    (Returns::Int, HostValue::Int(v)) => push!(i64::from(v)),
                    (Returns::Real, HostValue::Real(v)) => push!(from_real(v)),
                    (Returns::Text, HostValue::Text) => push_text!(text_out),
                    (Returns::Int, _) => push!(0),
                    (Returns::Real, _) => push!(from_real(0.0)),
                    (Returns::Text, _) => push_text!(Text::EMPTY),
                }
            }
        }
    }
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

/// State a loop iteration can change: if equal at two checkpoints, the loop
/// can never exit and the limit applies now instead of after ten million turns.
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
