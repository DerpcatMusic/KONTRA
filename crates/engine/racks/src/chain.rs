//! A shared chain of filters on summed voices, or a group's own chain with
//! the rack its sum runs (the engine fills and runs them: filters.rs).
//!
//! Each summed insert is one stage that follows its settings in place, so a
//! script's write after init reaches the sum: a group's own chain follows it
//! directly, and a group on a shared chain moves to its private one first.

use kontra_effects::MAX_SPAN;
use kontra_effects::summed::{Stage, live_stage, retune, sounds};
use kontra_ir as ir;

use crate::rack::Rack;

pub struct Chain {
    pub bus: usize,
    /// Per stage, the insert slot it runs and the settings it last took.
    /// Chains with equal sections (and owner) are interchangeable.
    pub sections: Vec<(u8, ir::Effect)>,
    pub filters: Box<[Stage]>,
    /// Per stage, whether it is heard ([`sounds`]).
    pub on: Box<[bool]>,
    /// Bitmask of active (`on[i] == true`) stages in `0..64` for O(1) bypass skipping.
    active_mask: u64,
    /// One group's spare chain, never shared and without twins: the group
    /// takes it once a write moves its inserts off its shared chain's, and
    /// the engine points it at the group's bus.
    pub private: bool,
    /// A group's own chain, never shared: its rack runs the slots its
    /// voices leave to the sum (group_racks.rs).
    pub group: Option<(usize, Rack)>,
    /// In graph mode, each group with summed inserts owns its own chain even
    /// without a group rack split, so groups stay isolated before `GroupInput`.
    pub graph_group: Option<usize>,
    /// True when this chain outputs into `Engine::group_mix[owner]` (graph mode)
    /// rather than `Engine::buses[self.bus]`.
    pub to_graph_group: bool,
    /// When `Some(direct)`, flushes into direct-out (`0` = bypass main, `1..` = stem `direct - 1`)
    /// after running Group Insert FX instead of routing into a bus.
    pub direct_out: Option<u8>,
    pub mix: Box<[[f32; 2]]>,
    pub live: bool,
    /// Its filters still ring: they last ran and were not silent after.
    /// Only running changes them, so a silent chain is known without a look.
    pub ringing: bool,
    /// Last `(behaviour.cc_epoch, behaviour.channel)` synced into `group`'s rack.
    pub synced_cc: (u64, u8),
}

impl Chain {
    /// The group whose own chain this is, if any.
    #[inline]
    pub fn owner(&self) -> Option<usize> {
        self.group.as_ref().map(|(g, _)| *g).or(self.graph_group)
    }

    pub fn new(
        bus: usize,
        sections: Vec<(u8, ir::Effect)>,
        group: Option<(usize, Rack)>,
        rate: u32,
    ) -> Self {
        let filters = sections
            .iter()
            .filter_map(|(_, e)| live_stage(&e.kind, rate))
            .collect();
        let on: Box<[bool]> = sections.iter().map(|(_, e)| sounds(e)).collect();
        let active_mask = pack_active_mask(&on);
        Self {
            bus,
            filters,
            on,
            active_mask,
            sections,
            private: false,
            group,
            graph_group: None,
            to_graph_group: false,
            direct_out: None,
            mix: vec![[0.0; 2]; MAX_SPAN as usize].into(),
            live: false,
            ringing: false,
            synced_cc: (u64::MAX, u8::MAX),
        }
    }

    /// Runs the heard stages on the first `len` frames of its mix.
    #[inline]
    pub fn run(&mut self, len: usize) {
        if len == 0 {
            return;
        }
        let Some(io) = self.mix.get_mut(..len) else {
            return;
        };
        if self.filters.len() <= 64 {
            let mut mask = self.active_mask;
            if mask == 0 {
                self.ringing = false;
                return;
            }
            if !self.ringing && chain_is_silent(io) {
                return;
            }
            let mut ringing = false;
            while mask != 0 {
                let idx = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                if let Some(stage) = self.filters.get_mut(idx) {
                    stage.process(io);
                    ringing |= !stage.is_silent();
                }
            }
            self.ringing = ringing;
        } else {
            if !self.ringing && chain_is_silent(io) {
                return;
            }
            let mut ringing = false;
            for (stage, _) in self.filters.iter_mut().zip(&self.on).filter(|(_, on)| **on) {
                stage.process(io);
                ringing |= !stage.is_silent();
            }
            self.ringing = ringing;
        }
    }

    /// Whether `inserts` hold what this chain runs.
    pub fn matches(&self, inserts: &[Option<ir::Effect>]) -> bool {
        self.sections
            .iter()
            .all(|(n, e)| inserts.get(usize::from(*n)).and_then(Option::as_ref) == Some(e))
    }

    /// Follows `inserts`' settings in place, state kept, as a voice's units
    /// do. An insert gone or switched to another type falls silent.
    // ponytail: a type switch mutes the stage rather than rebuilding the
    // chain (that allocates); a script that swaps a summed insert's type after
    // init needs a stage per type kept at load.
    pub fn follow(&mut self, inserts: &[Option<ir::Effect>], rate: u32) {
        let stages = self.filters.iter_mut().zip(self.on.iter_mut());
        for ((n, saved), (stage, on)) in self.sections.iter_mut().zip(stages) {
            let now = inserts.get(usize::from(*n)).and_then(Option::as_ref);
            if now == Some(&*saved) {
                continue;
            }
            match now {
                Some(e) if retune(stage, &e.kind, rate) => {
                    saved.clone_from(e);
                    *on = sounds(e);
                }
                _ => {
                    // Marked bypassed so the insert's return is seen as a move.
                    saved.bypass = true;
                    *on = false;
                }
            }
        }
        self.active_mask = pack_active_mask(&self.on);
    }
}

#[inline]
fn pack_active_mask(on: &[bool]) -> u64 {
    let mut mask = 0u64;
    for (i, &active) in on.iter().take(64).enumerate() {
        if active {
            mask |= 1u64 << i;
        }
    }
    mask
}

const CHAIN_SILENT_BITS: u32 = 1e-7_f32.to_bits();

#[inline]
fn chain_is_silent(io: &[[f32; 2]]) -> bool {
    let (chunks, rem) = io.as_flattened().as_chunks::<8>();
    for c in chunks {
        let mut max_bits = 0u32;
        for &x in c {
            max_bits = max_bits.max(x.to_bits() & 0x7FFF_FFFF);
        }
        if max_bits >= CHAIN_SILENT_BITS {
            return false;
        }
    }
    rem.iter()
        .all(|&x| (x.to_bits() & 0x7FFF_FFFF) < CHAIN_SILENT_BITS)
}

/// Chain `c`, or its twin on `bus` when a script moved the group there. A
/// private chain has no twins: it follows its group's bus itself.
pub fn on_bus(chains: &[Chain], c: usize, bus: usize) -> Option<usize> {
    let chain = chains.get(c)?;
    if chain.bus == bus || chain.private {
        return Some(c);
    }
    chains.iter().position(|t| {
        t.bus == bus && !t.private && t.sections == chain.sections && t.owner() == chain.owner()
    })
}
