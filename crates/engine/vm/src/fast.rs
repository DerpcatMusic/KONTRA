//! Compact 16-byte execution bytecode compiled once from a [`Program`].
//!
//! Keeps exact 1-to-1 instruction indices with [`Program::code`] so every jump
//! target, call address, and fault PC matches the source bytecode unchanged,
//! while cutting instruction footprint in half (4 ops per cache line vs 2) and
//! fusing common host/array/move/select sequences into zero-stack superinstructions.

use crate::Action;
use crate::program::{Bin, Cmp, Op, Returns, Src};

pub(crate) const KIND_CELL: u8 = 0;
pub(crate) const KIND_POLY: u8 = 1;
pub(crate) const KIND_INT: u8 = 2;

#[inline(always)]
pub(crate) const fn pack_src(src: Src) -> (u8, u32) {
    match src {
        Src::Cell(n) => (KIND_CELL, n),
        Src::Poly(n) => (KIND_POLY, n as u32),
        Src::Int(v) => (KIND_INT, v as u32),
    }
}

#[inline(always)]
pub(crate) const fn pack2(a: u8, b: u8) -> u8 {
    a | (b << 2)
}

#[inline(always)]
pub(crate) const fn pack3(a: u8, b: u8, c: u8) -> u8 {
    a | (b << 2) | (c << 4)
}

/// 16-byte compact instruction dispatched by the inner interpreter loop.
#[derive(Clone, Copy, Debug)]
pub(crate) enum FastOp {
    Int(i32),
    /// Index into [`FastCode::reals`].
    Real(u32),
    Text(u32),
    Pop,
    Dup,

    Load(u32),
    Store(u32),
    LoadAt {
        base: u32,
        len: u32,
    },
    StoreAt {
        base: u32,
        len: u32,
    },
    LoadPoly(u16),
    StorePoly(u16),
    StorePolyDefault(u16),

    TLoad(u32),
    TStore(u32),
    TLoadAt {
        base: u32,
        len: u32,
    },
    TStoreAt {
        base: u32,
        len: u32,
    },
    TFromInt,
    TFromReal,
    TConcat,

    IAdd,
    ISub,
    IMul,
    IDiv,
    IMod,
    IAnd,
    IOr,
    IXor,
    INeg,
    IBitNot,
    IShl,
    IShr,
    FAdd,
    FSub,
    FMul,
    FDiv,
    FMod,
    FNeg,
    ICmp(Cmp),
    FCmp(Cmp),
    Not,
    IntToReal,
    RealToInt(i32),

    Jump(u32),
    JumpIfZero(u32),
    LoopCheck {
        exit: u32,
    },
    LoopExit,
    Call(u32),
    Ret,
    Exit,
    Wait,
    Host {
        action: Action,
        ints: u8,
        texts: u8,
        returns: Returns,
    },

    // Compacted superinstructions (all <= 16 bytes):
    /// `Src(from) Dst(to)` — zero-stack cell/poly copy or constant init.
    Move {
        kinds: u8,
        from_val: u32,
        to_val: u32,
    },
    /// `Dup Int(val) ICmp(Eq) JumpIfZero(to)` — select/case arm dispatch.
    DupBranchEq {
        val: i32,
        to: u32,
    },
    /// `Host(action, 0, 0, Int) Dst(to)` — zero-stack 0-arg host query/call into cell/poly.
    HostStore0 {
        action: Action,
        to_kind: u8,
        to_val: u32,
    },
    /// `Src(arg) Host(action, 1, 0, Int) Dst(to)` — zero-stack 1-arg host query/call into cell/poly.
    HostStore1 {
        action: Action,
        kinds: u8,
        arg_val: u32,
        to_val: u32,
    },
    /// `Src(arg) Host(action, 1, 0, Nothing)` — zero-stack 1-arg void host call.
    HostCall1 {
        action: Action,
        arg_kind: u8,
        arg_val: u32,
    },
    /// `Host(action, ints, texts, Int|Real) Pop` — discard host return value without pushing.
    HostPop {
        action: Action,
        ints: u8,
        texts: u8,
    },
    /// `Src(idx) LoadAt(base, len) Dst(to)` — zero-stack array element read into cell/poly.
    LoadAtTo {
        base: u16,
        len: u16,
        kinds: u8,
        idx_val: u32,
        to_val: u32,
    },
    /// `Src(idx) Src(val) StoreAt(base, len)` — zero-stack array element write.
    StoreAtCell {
        base: u16,
        len: u16,
        kinds: u8,
        idx_val: u32,
        v_val: u32,
    },
    BinTo {
        bin: Bin,
        kinds: u8,
        a_val: u32,
        b_val: u32,
        to_val: u32,
    },
    Branch {
        cmp: Cmp,
        kinds: u8,
        a_val: u32,
        b_val: u32,
        to: u32,
    },
    Bin {
        bin: Bin,
        kinds: u8,
        a_val: u32,
        b_val: u32,
    },
    BranchTop {
        cmp: Cmp,
        b_kind: u8,
        b_val: u32,
        to: u32,
    },
    BinTop {
        bin: Bin,
        b_kind: u8,
        b_val: u32,
    },
    LoadAtCell {
        base: u32,
        len: u32,
        i: u32,
    },
    LoadAtBin {
        base: u16,
        len: u16,
        bin: Bin,
        kinds: u8,
        a_val: u32,
        b_val: u32,
    },
    LoadAtTop {
        base: u32,
        len: u32,
        bin: Bin,
        b_kind: u8,
        b_val: u32,
    },
    CmpJump {
        cmp: Cmp,
        to: u32,
    },
    BinStore {
        bin: Bin,
        to_kind: u8,
        to_val: u32,
    },
    BinBin {
        inner: Bin,
        outer: Bin,
    },
    LoopJump {
        top: u32,
        exit: u32,
    },
    /// `flags`: bits `0..2` = `x_kind`, bit `2` = loop-checked (`ops[top]` holds `LoopCheck { exit }`).
    NextTurn {
        flags: u8,
        x_val: u32,
        by: i32,
        top: u32,
    },
    CmpTop {
        cmp: Cmp,
        b_kind: u8,
        b_val: u32,
    },
    CmpAnd {
        cmp: Cmp,
    },
    CmpTopAnd {
        cmp: Cmp,
        b_kind: u8,
        b_val: u32,
    },
    AndJump {
        to: u32,
    },
    AndTopJump {
        b_kind: u8,
        b_val: u32,
        to: u32,
    },
    StoreAtSrc {
        base: u32,
        len: u32,
        v_kind: u8,
        v_val: u32,
    },
}

const _: () = assert!(std::mem::size_of::<FastOp>() == 16);

pub(crate) struct FastCode {
    pub(crate) ops: Box<[FastOp]>,
    pub(crate) reals: Box<[f64]>,
    pub(crate) src_ptr: usize,
    pub(crate) src_len: usize,
}

impl FastCode {
    #[must_use]
    pub(crate) fn compile(code: &[Op]) -> Self {
        let mut ops = Vec::with_capacity(code.len());
        let mut reals = Vec::new();
        for at in 0..code.len() {
            if let Some(fused) = fuse_extra(code, at) {
                ops.push(fused);
                continue;
            }
            let Some(&op) = code.get(at) else {
                continue;
            };
            ops.push(lower_one(op, &mut reals));
        }
        Self {
            ops: ops.into_boxed_slice(),
            reals: reals.into_boxed_slice(),
            src_ptr: code.as_ptr() as usize,
            src_len: code.len(),
        }
    }

    #[inline(always)]
    pub(crate) fn matches(&self, code: &[Op]) -> bool {
        self.src_ptr == code.as_ptr() as usize && self.src_len == code.len()
    }
}

/// Returns whether `code` contains any instruction that pushes onto the text stack.
pub(crate) fn uses_text_stack(code: &[Op]) -> bool {
    code.iter().any(|op| {
        matches!(
            op,
            Op::Text(_)
                | Op::TLoad(_)
                | Op::TStore(_)
                | Op::TLoadAt { .. }
                | Op::TStoreAt { .. }
                | Op::TFromInt
                | Op::TFromReal
                | Op::TConcat
                | Op::Host {
                    returns: Returns::Text,
                    ..
                }
        ) || matches!(op, Op::Host { texts, .. } if *texts > 0)
    })
}

#[inline]
fn plain_src(op: Op) -> Option<Src> {
    match op {
        Op::Load(n) => Some(Src::Cell(n)),
        Op::LoadPoly(n) => Some(Src::Poly(n)),
        Op::Int(v) => Some(Src::Int(v)),
        _ => None,
    }
}

#[inline]
fn plain_dst(op: Op) -> Option<Src> {
    match op {
        Op::Store(n) => Some(Src::Cell(n)),
        Op::StorePoly(n) => Some(Src::Poly(n)),
        _ => None,
    }
}

/// Additional high-value superinstructions applied on top of plain or already-fused `code`.
/// Because `kontra_vm::fuse` keeps plain ops in place after every fused op, any slot not
/// already replaced by a wider fused op (or a narrower fused op followed by a plain store)
/// can safely be folded here while keeping every jump target valid.
fn fuse_extra(code: &[Op], start: usize) -> Option<FastOp> {
    let at = |n: usize| code.get(start + n).copied();

    // 4-op select/case arm: `Dup, Int(val), ICmp(Eq), JumpIfZero(to)`
    // (When `code` is already fused by `kontra_vm::fuse`, `code[start+1]` may be
    // `Op::BranchTop { cmp: Eq, b: Int(val), to }`!)
    if let Some(Op::Dup) = at(0) {
        if let Some(Op::BranchTop {
            cmp: Cmp::Eq,
            b: Src::Int(val),
            to,
        }) = at(1)
        {
            return Some(FastOp::DupBranchEq { val, to });
        }
        if let (Some(Op::Int(val)), Some(Op::ICmp(Cmp::Eq)), Some(Op::JumpIfZero(to))) =
            (at(1), at(2), at(3))
        {
            return Some(FastOp::DupBranchEq { val, to });
        }
    }

    // 3-op: `LoadAtCell { base, len, i }, Dst(to)` (already fused at 0+1, plain Dst at 2)
    if let (Some(Op::LoadAtCell { base, len, i }), Some(dst_op)) = (at(0), at(2))
        && let Some(to) = plain_dst(dst_op)
        && let (Ok(b16), Ok(l16)) = (u16::try_from(base), u16::try_from(len))
    {
        let (tk, tv) = pack_src(to);
        return Some(FastOp::LoadAtTo {
            base: b16,
            len: l16,
            kinds: pack2(KIND_CELL, tk),
            idx_val: i,
            to_val: tv,
        });
    }

    // 3-op: `Src(idx), LoadAt { base, len }, Dst(to)` (plain or poly index)
    if let (Some(s0), Some(Op::LoadAt { base, len }), Some(dst_op)) = (at(0), at(1), at(2))
        && let (Some(idx), Some(to)) = (plain_src(s0), plain_dst(dst_op))
        && let (Ok(b16), Ok(l16)) = (u16::try_from(base), u16::try_from(len))
    {
        let (ik, iv) = pack_src(idx);
        let (tk, tv) = pack_src(to);
        return Some(FastOp::LoadAtTo {
            base: b16,
            len: l16,
            kinds: pack2(ik, tk),
            idx_val: iv,
            to_val: tv,
        });
    }

    // 3-op: `Src(idx), StoreAtSrc { base, len, v }` (when `fuse` folded ops 1..2)
    // or plain `Src(idx), Src(v), StoreAt { base, len }`.
    if let Some(s0) = at(0)
        && let Some(idx) = plain_src(s0)
    {
        if let Some(Op::StoreAtSrc { base, len, v }) = at(1)
            && let (Ok(b16), Ok(l16)) = (u16::try_from(base), u16::try_from(len))
        {
            let (ik, iv) = pack_src(idx);
            let (vk, vv) = pack_src(v);
            return Some(FastOp::StoreAtCell {
                base: b16,
                len: l16,
                kinds: pack2(ik, vk),
                idx_val: iv,
                v_val: vv,
            });
        }
        if let (Some(s1), Some(Op::StoreAt { base, len })) = (at(1), at(2))
            && let Some(v) = plain_src(s1)
            && let (Ok(b16), Ok(l16)) = (u16::try_from(base), u16::try_from(len))
        {
            let (ik, iv) = pack_src(idx);
            let (vk, vv) = pack_src(v);
            return Some(FastOp::StoreAtCell {
                base: b16,
                len: l16,
                kinds: pack2(ik, vk),
                idx_val: iv,
                v_val: vv,
            });
        }
    }

    // 3-op: `Src(arg), Host(action, 1, 0, Int), Dst(to)` (non-pure host query/call)
    if let (
        Some(s0),
        Some(Op::Host {
            action,
            ints: 1,
            texts: 0,
            returns: Returns::Int,
        }),
        Some(dst_op),
    ) = (at(0), at(1), at(2))
        && !action.is_pure()
        && !matches!(
            action,
            Action::WaitAsync | Action::WaitTicks | Action::ExposeControls
        )
        && let (Some(arg), Some(to)) = (plain_src(s0), plain_dst(dst_op))
    {
        let (ak, av) = pack_src(arg);
        let (tk, tv) = pack_src(to);
        return Some(FastOp::HostStore1 {
            action,
            kinds: pack2(ak, tk),
            arg_val: av,
            to_val: tv,
        });
    }

    // 2-op: `Host(action, 0, 0, Int), Dst(to)` (0-arg host query/call into cell/poly)
    if let (
        Some(Op::Host {
            action,
            ints: 0,
            texts: 0,
            returns: Returns::Int,
        }),
        Some(dst_op),
    ) = (at(0), at(1))
        && !action.is_pure()
        && action != Action::ExposeControls
        && let Some(to) = plain_dst(dst_op)
    {
        let (tk, tv) = pack_src(to);
        return Some(FastOp::HostStore0 {
            action,
            to_kind: tk,
            to_val: tv,
        });
    }

    // 2-op: `Src(arg), Host(action, 1, 0, Nothing)` (1-arg void host call)
    if let (
        Some(s0),
        Some(Op::Host {
            action,
            ints: 1,
            texts: 0,
            returns: Returns::Nothing,
        }),
    ) = (at(0), at(1))
        && !action.is_pure()
        && !matches!(
            action,
            Action::WaitAsync | Action::WaitTicks | Action::ExposeControls
        )
        && let Some(arg) = plain_src(s0)
    {
        let (ak, av) = pack_src(arg);
        return Some(FastOp::HostCall1 {
            action,
            arg_kind: ak,
            arg_val: av,
        });
    }

    // 2-op: `Host(action, ints, texts, Int|Real), Pop`
    if let (
        Some(Op::Host {
            action,
            ints,
            texts,
            returns: Returns::Int | Returns::Real,
        }),
        Some(Op::Pop),
    ) = (at(0), at(1))
        && !action.is_pure()
        && action != Action::ExposeControls
    {
        return Some(FastOp::HostPop {
            action,
            ints,
            texts,
        });
    }

    // 2-op: `Src(from), Dst(to)` — direct cell/poly/int assignment
    if let (Some(s0), Some(dst_op)) = (at(0), at(1))
        && let (Some(from), Some(to)) = (plain_src(s0), plain_dst(dst_op))
    {
        let (fk, fv) = pack_src(from);
        let (tk, tv) = pack_src(to);
        return Some(FastOp::Move {
            kinds: pack2(fk, tk),
            from_val: fv,
            to_val: tv,
        });
    }

    None
}

fn lower_one(op: Op, reals: &mut Vec<f64>) -> FastOp {
    match op {
        Op::Int(v) => FastOp::Int(v),
        Op::Real(v) => {
            let idx = u32::try_from(reals.len()).unwrap_or(u32::MAX);
            reals.push(v);
            FastOp::Real(idx)
        }
        Op::Text(n) => FastOp::Text(n),
        Op::Pop => FastOp::Pop,
        Op::Dup => FastOp::Dup,
        Op::Load(n) => FastOp::Load(n),
        Op::Store(n) => FastOp::Store(n),
        Op::LoadAt { base, len } => FastOp::LoadAt { base, len },
        Op::StoreAt { base, len } => FastOp::StoreAt { base, len },
        Op::LoadPoly(n) => FastOp::LoadPoly(n),
        Op::StorePoly(n) => FastOp::StorePoly(n),
        Op::StorePolyDefault(n) => FastOp::StorePolyDefault(n),
        Op::TLoad(n) => FastOp::TLoad(n),
        Op::TStore(n) => FastOp::TStore(n),
        Op::TLoadAt { base, len } => FastOp::TLoadAt { base, len },
        Op::TStoreAt { base, len } => FastOp::TStoreAt { base, len },
        Op::TFromInt => FastOp::TFromInt,
        Op::TFromReal => FastOp::TFromReal,
        Op::TConcat => FastOp::TConcat,
        Op::IAdd => FastOp::IAdd,
        Op::ISub => FastOp::ISub,
        Op::IMul => FastOp::IMul,
        Op::IDiv => FastOp::IDiv,
        Op::IMod => FastOp::IMod,
        Op::IAnd => FastOp::IAnd,
        Op::IOr => FastOp::IOr,
        Op::IXor => FastOp::IXor,
        Op::INeg => FastOp::INeg,
        Op::IBitNot => FastOp::IBitNot,
        Op::IShl => FastOp::IShl,
        Op::IShr => FastOp::IShr,
        Op::FAdd => FastOp::FAdd,
        Op::FSub => FastOp::FSub,
        Op::FMul => FastOp::FMul,
        Op::FDiv => FastOp::FDiv,
        Op::FMod => FastOp::FMod,
        Op::FNeg => FastOp::FNeg,
        Op::ICmp(c) => FastOp::ICmp(c),
        Op::FCmp(c) => FastOp::FCmp(c),
        Op::Not => FastOp::Not,
        Op::IntToReal => FastOp::IntToReal,
        Op::RealToInt(nan) => FastOp::RealToInt(nan),
        Op::Jump(to) => FastOp::Jump(to),
        Op::JumpIfZero(to) => FastOp::JumpIfZero(to),
        Op::LoopCheck { exit } => FastOp::LoopCheck { exit },
        Op::LoopExit => FastOp::LoopExit,
        Op::Call(to) => FastOp::Call(to),
        Op::Ret => FastOp::Ret,
        Op::Exit => FastOp::Exit,
        Op::Wait => FastOp::Wait,
        Op::Host {
            action,
            ints,
            texts,
            returns,
        } => FastOp::Host {
            action,
            ints,
            texts,
            returns,
        },
        Op::BinTo { bin, a, b, to } => {
            let (ak, av) = pack_src(a);
            let (bk, bv) = pack_src(b);
            let (tk, tv) = pack_src(to);
            FastOp::BinTo {
                bin,
                kinds: pack3(ak, bk, tk),
                a_val: av,
                b_val: bv,
                to_val: tv,
            }
        }
        Op::Branch { cmp, a, b, to } => {
            let (ak, av) = pack_src(a);
            let (bk, bv) = pack_src(b);
            FastOp::Branch {
                cmp,
                kinds: pack2(ak, bk),
                a_val: av,
                b_val: bv,
                to,
            }
        }
        Op::Bin { bin, a, b } => {
            let (ak, av) = pack_src(a);
            let (bk, bv) = pack_src(b);
            FastOp::Bin {
                bin,
                kinds: pack2(ak, bk),
                a_val: av,
                b_val: bv,
            }
        }
        Op::BranchTop { cmp, b, to } => {
            let (bk, bv) = pack_src(b);
            FastOp::BranchTop {
                cmp,
                b_kind: bk,
                b_val: bv,
                to,
            }
        }
        Op::BinTop { bin, b } => {
            let (bk, bv) = pack_src(b);
            FastOp::BinTop {
                bin,
                b_kind: bk,
                b_val: bv,
            }
        }
        Op::LoadAtCell { base, len, i } => FastOp::LoadAtCell { base, len, i },
        Op::LoadAtBin {
            base,
            len,
            bin,
            a,
            b,
        } => {
            let (ak, av) = pack_src(a);
            let (bk, bv) = pack_src(b);
            if let (Ok(b16), Ok(l16)) = (u16::try_from(base), u16::try_from(len)) {
                FastOp::LoadAtBin {
                    base: b16,
                    len: l16,
                    bin,
                    kinds: pack2(ak, bk),
                    a_val: av,
                    b_val: bv,
                }
            } else {
                // Rare >65535 cell array: fall back to `Bin`, executing the plain `LoadAt` next.
                FastOp::Bin {
                    bin,
                    kinds: pack2(ak, bk),
                    a_val: av,
                    b_val: bv,
                }
            }
        }
        Op::LoadAtTop { base, len, bin, b } => {
            let (bk, bv) = pack_src(b);
            FastOp::LoadAtTop {
                base,
                len,
                bin,
                b_kind: bk,
                b_val: bv,
            }
        }
        Op::CmpJump { cmp, to } => FastOp::CmpJump { cmp, to },
        Op::BinStore { bin, to } => {
            let (tk, tv) = pack_src(to);
            FastOp::BinStore {
                bin,
                to_kind: tk,
                to_val: tv,
            }
        }
        Op::BinBin { inner, outer } => FastOp::BinBin { inner, outer },
        Op::LoopJump { top, exit } => FastOp::LoopJump { top, exit },
        Op::NextTurn { x, by, top, check } => {
            let (xk, xv) = pack_src(x);
            FastOp::NextTurn {
                flags: xk | (u8::from(check.is_some()) << 2),
                x_val: xv,
                by,
                top,
            }
        }
        Op::CmpTop { cmp, b } => {
            let (bk, bv) = pack_src(b);
            FastOp::CmpTop {
                cmp,
                b_kind: bk,
                b_val: bv,
            }
        }
        Op::CmpAnd { cmp } => FastOp::CmpAnd { cmp },
        Op::CmpTopAnd { cmp, b } => {
            let (bk, bv) = pack_src(b);
            FastOp::CmpTopAnd {
                cmp,
                b_kind: bk,
                b_val: bv,
            }
        }
        Op::AndJump { to } => FastOp::AndJump { to },
        Op::AndTopJump { b, to } => {
            let (bk, bv) = pack_src(b);
            FastOp::AndTopJump {
                b_kind: bk,
                b_val: bv,
                to,
            }
        }
        Op::StoreAtSrc { base, len, v } => {
            let (vk, vv) = pack_src(v);
            FastOp::StoreAtSrc {
                base,
                len,
                v_kind: vk,
                v_val: vv,
            }
        }
    }
}
