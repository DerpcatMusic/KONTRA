//! Observed calls across the VM–host boundary. The audio thread updates
//! fixed storage in place. Only inspector queries collect ranked vectors.
use crate::Action;

/// Maximum distinct unhandled script actions carried in a bounded
/// [`RuntimeGapSnapshot`].
pub const MAX_RUNTIME_GAP_ACTIONS: usize = 32;

/// Maximum distinct parameter gap entries tracked in the host and carried in
/// a bounded [`RuntimeGapSnapshot`].
pub const MAX_RUNTIME_GAP_PARS: usize = 64;

/// Why an observed parameter access was recorded as a runtime gap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ParGapKind {
    /// Parameter read, write, or display was left unanswered.
    Unanswered,
    /// Parameter value was stored for readback only without a DSP target.
    HeldOnly,
}

/// One observed parameter gap address, classification, calling slot, and count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParGap {
    /// `[par, group, slot, generic]` address passed by the script.
    pub address: [i32; 4],
    /// Whether the access was unanswered or held-only.
    pub kind: ParGapKind,
    /// Compiled runtime script slot that made the call, when active.
    pub script: Option<u8>,
    /// Number of observed calls for this `(script, address, kind)`.
    pub calls: u32,
}

impl ParGap {
    pub(crate) const EMPTY: Self = Self {
        address: [0; 4],
        kind: ParGapKind::Unanswered,
        script: None,
        calls: 0,
    };
}

/// One observed unhandled script action, its calling slot mask, and call count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnhandledActionGap {
    pub action: Action,
    pub calls: u32,
    /// Bitmask of compiled runtime script slots (`0..32`) that triggered it.
    pub slot_mask: u32,
}

impl UnhandledActionGap {
    const EMPTY: Self = Self {
        action: Action::Abs,
        calls: 0,
        slot_mask: 0,
    };
}

/// Bounded, zero-allocation snapshot of observed runtime script gaps with
/// explicit overflow counters when tables saturate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeGapSnapshot {
    unhandled_actions: [UnhandledActionGap; MAX_RUNTIME_GAP_ACTIONS],
    unhandled_actions_len: usize,
    /// Distinct unhandled action kinds omitted beyond [`MAX_RUNTIME_GAP_ACTIONS`].
    pub unhandled_actions_omitted_kinds: u32,
    /// Total calls across omitted unhandled action kinds.
    pub unhandled_actions_omitted_calls: u64,
    par_gaps: [ParGap; MAX_RUNTIME_GAP_PARS],
    par_gaps_len: usize,
    /// Parameter gap calls omitted after [`MAX_RUNTIME_GAP_PARS`] filled.
    pub par_gaps_overflow_calls: u64,
    pub par_calls: u64,
}

impl Default for RuntimeGapSnapshot {
    fn default() -> Self {
        Self {
            unhandled_actions: [UnhandledActionGap::EMPTY; MAX_RUNTIME_GAP_ACTIONS],
            unhandled_actions_len: 0,
            unhandled_actions_omitted_kinds: 0,
            unhandled_actions_omitted_calls: 0,
            par_gaps: [ParGap::EMPTY; MAX_RUNTIME_GAP_PARS],
            par_gaps_len: 0,
            par_gaps_overflow_calls: 0,
            par_calls: 0,
        }
    }
}

impl RuntimeGapSnapshot {
    #[must_use]
    pub fn unhandled_actions(&self) -> &[UnhandledActionGap] {
        self.unhandled_actions
            .get(..self.unhandled_actions_len)
            .unwrap_or(&[])
    }

    #[must_use]
    pub fn par_gaps(&self) -> &[ParGap] {
        self.par_gaps.get(..self.par_gaps_len).unwrap_or(&[])
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.unhandled_actions_len == 0
            && self.unhandled_actions_omitted_kinds == 0
            && self.par_gaps_len == 0
            && self.par_gaps_overflow_calls == 0
    }

    #[must_use]
    pub fn unanswered_pars(&self) -> Vec<([i32; 4], u32)> {
        let mut merged: Vec<([i32; 4], u32)> = Vec::new();
        for gap in self.par_gaps() {
            if let Some((_, count)) = merged.iter_mut().find(|(addr, _)| *addr == gap.address) {
                *count = count.saturating_add(gap.calls);
            } else {
                merged.push((gap.address, gap.calls));
            }
        }
        ranked_desc(merged.into_iter())
    }

    fn count_par(&mut self, address: [i32; 4], kind: ParGapKind, script: Option<u8>) {
        self.par_calls = self.par_calls.saturating_add(1);
        if let Some(entry) = self.par_gaps.get_mut(..self.par_gaps_len).and_then(|s| {
            s.iter_mut()
                .find(|g| g.address == address && g.kind == kind && g.script == script)
        }) {
            entry.calls = entry.calls.saturating_add(1);
            return;
        }
        if let Some(slot) = self.par_gaps.get_mut(self.par_gaps_len) {
            *slot = ParGap {
                address,
                kind,
                script,
                calls: 1,
            };
            self.par_gaps_len += 1;
        } else {
            self.par_gaps_overflow_calls = self.par_gaps_overflow_calls.saturating_add(1);
        }
    }
}

fn ranked_desc<K: Copy>(items: impl Iterator<Item = (K, u32)>) -> Vec<(K, u32)> {
    let mut out: Vec<_> = items.filter(|&(_, n)| n > 0).collect();
    out.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    out
}

#[derive(Default)]
struct ActionCount {
    called: u32,
    unhandled: u32,
    snapshot_index: Option<u8>,
}

/// Complete per-action totals for tooling and a bounded snapshot for the editor.
pub struct HostDiagnostics {
    counts: Box<[ActionCount]>,
    snapshot: Box<RuntimeGapSnapshot>,
}

impl Default for HostDiagnostics {
    fn default() -> Self {
        Self {
            counts: std::iter::repeat_with(ActionCount::default)
                .take(Action::all().len())
                .collect(),
            snapshot: Box::default(),
        }
    }
}

impl HostDiagnostics {
    #[must_use]
    pub fn snapshot(&self) -> &RuntimeGapSnapshot {
        &self.snapshot
    }

    #[inline]
    pub fn called(&mut self, action: Action, count: u32) {
        if let Some(entry) = self.counts.get_mut(usize::from(action.id())) {
            entry.called = entry.called.saturating_add(count);
        }
    }

    #[must_use]
    pub fn unhandled_count(&self, action: Action) -> u32 {
        self.counts
            .get(usize::from(action.id()))
            .map_or(0, |entry| entry.unhandled)
    }

    pub fn unhandled(&mut self, action: Action, slot: Option<u8>) {
        let Some(entry) = self.counts.get_mut(usize::from(action.id())) else {
            return;
        };
        let out = &mut self.snapshot;
        if entry.unhandled == 0 {
            if let Some(dst) = out.unhandled_actions.get_mut(out.unhandled_actions_len) {
                dst.action = action;
                entry.snapshot_index = Some(out.unhandled_actions_len as u8);
                out.unhandled_actions_len += 1;
            } else {
                out.unhandled_actions_omitted_kinds += 1;
            }
        }
        entry.unhandled = entry.unhandled.saturating_add(1);
        if let Some(dst) = entry
            .snapshot_index
            .and_then(|n| out.unhandled_actions.get_mut(usize::from(n)))
        {
            dst.calls = entry.unhandled;
            if let Some(slot) = slot.filter(|s| *s < 32) {
                dst.slot_mask |= 1u32 << slot;
            }
        } else {
            out.unhandled_actions_omitted_calls =
                out.unhandled_actions_omitted_calls.saturating_add(1);
        }
    }

    pub fn parameter(&mut self, address: [i32; 4], kind: ParGapKind, slot: Option<u8>) {
        self.snapshot.count_par(address, kind, slot);
    }

    #[must_use]
    pub fn action_calls(&self) -> Vec<(Action, u32)> {
        ranked_desc(
            Action::all()
                .iter()
                .copied()
                .zip(self.counts.iter().map(|n| n.called)),
        )
    }

    #[must_use]
    pub fn unhandled_actions(&self) -> Vec<(Action, u32)> {
        ranked_desc(
            Action::all()
                .iter()
                .copied()
                .zip(self.counts.iter().map(|n| n.unhandled)),
        )
    }
}
