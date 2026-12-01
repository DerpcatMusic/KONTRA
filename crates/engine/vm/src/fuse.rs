//! Superinstructions: common runs of stack ops folded into one dispatch.
//!
//! A fused op replaces only the first op of its run and then skips the rest,
//! which stay in place. Addresses never move, so jump targets, call fixups
//! and code positions in faults are unchanged, and a jump into the middle of
//! a run still executes the plain ops. A fused op does exactly what its run
//! does, except that it never holds its operands on the stack.

use crate::program::{Bin, Op, Src};

impl Op {
    /// The plain op `src` stands for.
    const fn src(self) -> Option<Src> {
        match self {
            Self::Load(n) => Some(Src::Cell(n)),
            Self::LoadPoly(n) => Some(Src::Poly(n)),
            Self::Int(v) => Some(Src::Int(v)),
            _ => None,
        }
    }

    /// The binary integer op that never faults.
    const fn bin(self) -> Option<Bin> {
        match self {
            Self::IAdd => Some(Bin::Add),
            Self::ISub => Some(Bin::Sub),
            Self::IMul => Some(Bin::Mul),
            Self::IAnd => Some(Bin::And),
            Self::IOr => Some(Bin::Or),
            Self::IXor => Some(Bin::Xor),
            Self::IShl => Some(Bin::Shl),
            Self::IShr => Some(Bin::Shr),
            _ => None,
        }
    }

    /// A store `dst` stands for.
    const fn dst(self) -> Option<Src> {
        match self {
            Self::Store(n) => Some(Src::Cell(n)),
            Self::StorePoly(n) => Some(Src::Poly(n)),
            _ => None,
        }
    }
}

/// `code` with every run [`fused`] matches at its start replaced; same length.
#[must_use]
pub fn fuse(code: &[Op]) -> Vec<Op> {
    (code.iter().enumerate())
        .map(|(at, &op)| fused(code, at).unwrap_or(op))
        .collect()
}

/// The fused op for the run that starts at `start`, longest first.
fn fused(code: &[Op], start: usize) -> Option<Op> {
    let at = |n: usize| code.get(start + n).copied();
    let src = |n: usize| at(n).and_then(Op::src);
    let bin = |n: usize| at(n).and_then(Op::bin);
    let dst = |n: usize| at(n).and_then(Op::dst);
    let branch = |n: usize| match (at(n), at(n + 1)) {
        (Some(Op::ICmp(cmp)), Some(Op::JumpIfZero(to))) => Some((cmp, to)),
        _ => None,
    };
    let loop_exit = |top: u32| match code.get(top as usize) {
        Some(&Op::LoopCheck { exit }) => Some(exit),
        _ => None,
    };

    // 5-op: x k ± store(x) jump
    if let (Some(x), Some(Src::Int(k)), Some(b), Some(to), Some(Op::Jump(top))) =
        (src(0), src(1), bin(2), dst(3), at(4))
        && x == to
        && let Some(by) = match b {
            Bin::Add => Some(k),
            Bin::Sub => Some(k.wrapping_neg()),
            _ => None,
        }
    {
        return Some(Op::NextTurn {
            x,
            by,
            top,
            check: loop_exit(top),
        });
    }
    // 4-op & 3-op runs with two leading Src operands: `a b ...`
    if let (Some(a), Some(b)) = (src(0), src(1)) {
        if let Some(op) = bin(2) {
            if let Some(to) = dst(3) {
                return Some(Op::BinTo { bin: op, a, b, to });
            }
            if let Some(Op::LoadAt { base, len }) = at(3) {
                return Some(Op::LoadAtBin {
                    base,
                    len,
                    bin: op,
                    a,
                    b,
                });
            }
            return Some(Op::Bin { bin: op, a, b });
        }
        if let Some((cmp, to)) = branch(2) {
            return Some(Op::Branch { cmp, a, b, to });
        }
    }
    // 3-op runs with one leading Src operand: `b ...`
    if let Some(b) = src(0) {
        match (at(1), at(2)) {
            (Some(Op::ICmp(cmp)), Some(Op::IAnd)) => return Some(Op::CmpTopAnd { cmp, b }),
            (Some(Op::IAnd), Some(Op::JumpIfZero(to))) => return Some(Op::AndTopJump { b, to }),
            (Some(Op::ICmp(cmp)), Some(Op::JumpIfZero(to))) => {
                return Some(Op::BranchTop { cmp, b, to });
            }
            (Some(op), Some(Op::LoadAt { base, len })) if let Some(bin) = op.bin() => {
                return Some(Op::LoadAtTop { base, len, bin, b });
            }
            _ => {}
        }
    }
    // 2-op runs and LoopJump
    match (at(0), at(1)) {
        (Some(op), Some(Op::ICmp(cmp))) if let Some(b) = op.src() => Some(Op::CmpTop { cmp, b }),
        (Some(Op::ICmp(cmp)), Some(Op::IAnd)) => Some(Op::CmpAnd { cmp }),
        (Some(Op::IAnd), Some(Op::JumpIfZero(to))) => Some(Op::AndJump { to }),
        (Some(op), Some(next)) if let (Some(b), Some(bin)) = (op.src(), next.bin()) => {
            Some(Op::BinTop { bin, b })
        }
        (Some(Op::Load(i)), Some(Op::LoadAt { base, len })) => {
            Some(Op::LoadAtCell { base, len, i })
        }
        (Some(op), Some(Op::StoreAt { base, len })) if let Some(v) = op.src() => {
            Some(Op::StoreAtSrc { base, len, v })
        }
        (Some(Op::ICmp(cmp)), Some(Op::JumpIfZero(to))) => Some(Op::CmpJump { cmp, to }),
        (Some(op), Some(next)) if let (Some(bin), Some(to)) = (op.bin(), next.dst()) => {
            Some(Op::BinStore { bin, to })
        }
        (Some(op), Some(next)) if let (Some(inner), Some(outer)) = (op.bin(), next.bin()) => {
            Some(Op::BinBin { inner, outer })
        }
        (Some(Op::Jump(top)), _) => loop_exit(top).map(|exit| Op::LoopJump { top, exit }),
        _ => None,
    }
}

impl Bin {
    /// `a ⊕ b` on 32-bit integers, wrapping as the plain op does.
    #[must_use]
    pub const fn apply(self, a: i32, b: i32) -> i32 {
        match self {
            Self::Add => a.wrapping_add(b),
            Self::Sub => a.wrapping_sub(b),
            Self::Mul => a.wrapping_mul(b),
            Self::And => a & b,
            Self::Or => a | b,
            Self::Xor => a ^ b,
            Self::Shl => a.wrapping_shl(b as u32),
            Self::Shr => a.wrapping_shr(b as u32),
        }
    }
}
