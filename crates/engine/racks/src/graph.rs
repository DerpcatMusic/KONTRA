//! Allocation-free real-time executor for [`kontra_ir::AudioGraph`] DAGs
//! (IR vNext Phase 3).
//!
//! All topological ordering, [`Rack`] processor allocation, and per-node audio
//! buffers are prepared off the audio thread in [`GraphRuntime::new`]. On the
//! audio thread, [`GraphRuntime::process`] runs strictly in topological order
//! with zero heap allocations, supporting parallel split racks, pre/post-fader
//! bus sends, and multi-output stem routing.

use kontra_effects::matrix as effects;
use kontra_ir as ir;
use kontra_plan::{Plan, Response};

use crate::bus::{self, BusState};
use crate::rack::{Live, Rack};

/// The engine's instrument buses, for [`ir::GraphNodeKind::InstrumentBus`]
/// nodes: the buses, what moves their routes, the instrument's send taps
/// their racks write, and the sample rate.
pub struct Buses<'a> {
    pub buses: &'a mut [BusState],
    pub live: &'a Live<'a>,
    pub taps: &'a mut [Box<[[f32; 2]]>],
    pub rate: u32,
}

struct CompiledEdge {
    to: usize,
    gain: f32,
    post_fader: bool,
    sidechain: bool,
}

#[allow(
    clippy::large_enum_variant,
    reason = "nodes live in one Vec walked every span; boxing a rack would add a pointer chase per node"
)]
enum RuntimeNodeKind {
    GroupInput {
        group: u16,
    },
    InstrumentBus {
        bus: usize,
    },
    Bus {
        rack: Rack,
        gain: f32,
        pan: f32,
    },
    Rack {
        rack: Rack,
    },
    Split {
        pre: Rack,
        post: Rack,
        amp_gain: f32,
        amp_pan: f32,
    },
    Mix {
        gain: f32,
        pan: f32,
    },
    Output {
        bus_index: u8,
    },
}

struct RuntimeNode {
    kind: RuntimeNodeKind,
    edges: Box<[CompiledEdge]>,
    buffer: Box<[[f32; 2]]>,
    /// Pre-fader scratch copy used only when a node has pre-fader outgoing sends.
    pre_fader: Option<Box<[[f32; 2]]>>,
    /// Sidechain detector buffer allocated only when a node has incoming sidechain edges.
    sidechain: Option<Box<[[f32; 2]]>>,
    /// High-water length of non-zero audio written into `buffer` this block (0 = guaranteed zero).
    dirty_len: usize,
    /// High-water length of non-zero audio written into `sidechain` this block (0 = guaranteed zero).
    sc_dirty_len: usize,
    /// True when non-zero audio was injected into `buffer` this span.
    has_signal: bool,
    /// True when this node's FX tail has fully decayed below -140 dBFS and can auto-sleep on silence.
    asleep: bool,
}

impl RuntimeNode {
    #[inline]
    fn is_clean(&self) -> bool {
        self.dirty_len == 0 && self.sc_dirty_len == 0
    }

    /// Writes scaled stereo audio into `buffer` (or `sidechain`).
    /// Returns `true` if this node transitioned from clean to dirty.
    #[inline]
    fn write_audio(&mut self, src: &[[f32; 2]], gain: f32, sidechain: bool, len: usize) -> bool {
        let was_clean = self.is_clean();
        let (dst, dirty) = if sidechain {
            (
                self.sidechain.as_deref_mut().and_then(|b| b.get_mut(..len)),
                &mut self.sc_dirty_len,
            )
        } else {
            (self.buffer.get_mut(..len), &mut self.dirty_len)
        };
        if let Some(dst) = dst {
            add_stereo(dst, src, gain);
            *dirty = (*dirty).max(len);
            if !sidechain {
                self.has_signal = true;
            }
            self.asleep = false;
            return was_clean && len > 0;
        }
        false
    }
}

/// Real-time allocation-free audio DAG executor compiled from [`ir::AudioGraph`].
pub struct GraphRuntime {
    nodes: Box<[RuntimeNode]>,
    order: Box<[usize]>,
    /// Precompiled CSR lookup `group -> matching GroupInput node indices`.
    group_node_off: Box<[u32]>,
    group_node_idx: Box<[usize]>,
    /// Precompiled ordered indices of all `RuntimeNodeKind::Bus` nodes.
    bus_nodes: Box<[usize]>,
    /// Precompiled CSR lookup `bus_index -> matching Output node indices`.
    output_node_off: Box<[u32]>,
    output_node_idx: Box<[usize]>,
    /// Preallocated list of node indices whose buffers were dirtied this span (O(dirty) clear).
    dirty_nodes: Box<[usize]>,
    dirty_count: usize,
    max_frames: usize,
    has_group_inputs: bool,
}

impl GraphRuntime {
    /// Compiles `graph` for blocks up to `max_frames` at `rate`.
    /// Returns `Err(node)` if the graph contains a cycle.
    pub fn new(
        graph: &ir::AudioGraph,
        rate: u32,
        max_frames: usize,
        impulses: &[Option<Response>],
    ) -> Result<Self, ir::NodeId> {
        let order = graph
            .topological_order()?
            .into_iter()
            .map(|n| usize::from(n.0))
            .collect();
        Ok(Self::compile(graph, order, rate, max_frames, impulses))
    }

    /// `plan`'s buses as a graph ([`lower`]). Its nodes are already in
    /// order (a send only reaches a later bus, all reach the output last),
    /// so it cannot fail.
    #[must_use]
    pub fn lowered(
        plan: &Plan,
        rate: u32,
        max_frames: usize,
        impulses: &[Option<Response>],
    ) -> Self {
        let graph = lower(plan);
        let order = (0..graph.nodes.len()).collect();
        Self::compile(&graph, order, rate, max_frames, impulses)
    }

    fn compile(
        graph: &ir::AudioGraph,
        order: Box<[usize]>,
        rate: u32,
        max_frames: usize,
        impulses: &[Option<Response>],
    ) -> Self {
        let node_count = graph.nodes.len();
        let mut outgoing: Vec<Vec<CompiledEdge>> = (0..node_count).map(|_| Vec::new()).collect();
        let mut has_sidechain_in = vec![false; node_count];
        for e in &graph.edges {
            let (from, to) = (usize::from(e.from.0), usize::from(e.to.0));
            if from < node_count
                && to < node_count
                && let Some(list) = outgoing.get_mut(from)
            {
                if e.sidechain
                    && let Some(flag) = has_sidechain_in.get_mut(to)
                {
                    *flag = true;
                }
                list.push(CompiledEdge {
                    to,
                    gain: e.gain,
                    post_fader: e.post_fader,
                    sidechain: e.sidechain,
                });
            }
        }

        let build_rack = |ids: &[ir::EffectId]| -> Rack {
            let slots: Vec<Option<ir::Effect>> = ids
                .iter()
                .map(|id| graph.effects.get(id.0 as usize).cloned())
                .collect();
            Rack::new(&slots, rate, impulses)
        };
        let alloc_buf = || vec![[0.0; 2]; max_frames].into_boxed_slice();

        let nodes = graph
            .nodes
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let edges = outgoing
                    .get_mut(i)
                    .map(std::mem::take)
                    .unwrap_or_default()
                    .into_boxed_slice();
                let has_pre_fader = edges.iter().any(|e| !e.post_fader && !e.sidechain);
                let kind = match &node.kind {
                    ir::GraphNodeKind::GroupInput { group } => {
                        RuntimeNodeKind::GroupInput { group: *group }
                    }
                    ir::GraphNodeKind::InstrumentBus { bus } => RuntimeNodeKind::InstrumentBus {
                        bus: usize::from(*bus),
                    },
                    ir::GraphNodeKind::Bus {
                        effects,
                        gain_db,
                        pan,
                        ..
                    } => RuntimeNodeKind::Bus {
                        rack: build_rack(effects),
                        gain: ir::common::DB_GAIN.eval_unclamped(*gain_db),
                        pan: *pan,
                    },
                    ir::GraphNodeKind::Rack { effects, .. } => RuntimeNodeKind::Rack {
                        rack: build_rack(effects),
                    },
                    ir::GraphNodeKind::Split {
                        pre_amp,
                        post_amp,
                        amp_gain,
                        amp_pan,
                    } => RuntimeNodeKind::Split {
                        pre: build_rack(pre_amp),
                        post: build_rack(post_amp),
                        amp_gain: *amp_gain,
                        amp_pan: *amp_pan,
                    },
                    ir::GraphNodeKind::Mix { gain, pan } => RuntimeNodeKind::Mix {
                        gain: *gain,
                        pan: *pan,
                    },
                    ir::GraphNodeKind::Output { bus_index, .. } => RuntimeNodeKind::Output {
                        bus_index: *bus_index,
                    },
                };
                let sidechain_in = has_sidechain_in.get(i).copied().unwrap_or(false);
                RuntimeNode {
                    kind,
                    edges,
                    buffer: alloc_buf(),
                    pre_fader: has_pre_fader.then(alloc_buf),
                    sidechain: sidechain_in.then(alloc_buf),
                    dirty_len: 0,
                    sc_dirty_len: 0,
                    has_signal: false,
                    asleep: true,
                }
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();

        let build_csr =
            |key_of: fn(&RuntimeNodeKind) -> Option<usize>| -> (Box<[u32]>, Box<[usize]>) {
                let max_k = nodes
                    .iter()
                    .filter_map(|n| key_of(&n.kind).map(|k| k + 1))
                    .max()
                    .unwrap_or(0);
                if max_k == 0 {
                    return (Box::default(), Box::default());
                }
                let mut off = vec![0u32; max_k + 1];
                for n in &nodes {
                    if let Some(k) = key_of(&n.kind)
                        && let Some(c) = off.get_mut(k + 1)
                    {
                        *c += 1;
                    }
                }
                let mut acc = 0u32;
                for c in &mut off {
                    acc += *c;
                    *c = acc;
                }
                let total = off.last().copied().unwrap_or(0) as usize;
                let mut idxs = vec![0usize; total];
                let mut cur = off.clone();
                for (ni, n) in nodes.iter().enumerate() {
                    if let Some(k) = key_of(&n.kind)
                        && let Some(pos) = cur.get_mut(k)
                    {
                        if let Some(dst) = idxs.get_mut(*pos as usize) {
                            *dst = ni;
                        }
                        *pos += 1;
                    }
                }
                (off.into_boxed_slice(), idxs.into_boxed_slice())
            };
        let (group_node_off, group_node_idx) = build_csr(|k| match *k {
            RuntimeNodeKind::GroupInput { group } => Some(usize::from(group)),
            _ => None,
        });
        let has_group_inputs = !group_node_idx.is_empty();
        let bus_nodes: Box<[usize]> = nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| matches!(n.kind, RuntimeNodeKind::Bus { .. }).then_some(i))
            .collect();
        let (output_node_off, output_node_idx) = build_csr(|k| match *k {
            RuntimeNodeKind::Output { bus_index } => Some(usize::from(bus_index)),
            _ => None,
        });
        let dirty_nodes = vec![0usize; nodes.len()].into_boxed_slice();
        Self {
            nodes,
            order,
            group_node_off,
            group_node_idx,
            bus_nodes,
            output_node_off,
            output_node_idx,
            dirty_nodes,
            dirty_count: 0,
            max_frames,
            has_group_inputs,
        }
    }

    /// Rebuilds every node's effect rack with updated convolution responses.
    /// Not real-time.
    pub fn rebuild(&mut self, rate: u32, responses: kontra_effects::processors::Responses<'_>) {
        for node in &mut self.nodes {
            node.asleep = true;
            match &mut node.kind {
                RuntimeNodeKind::Bus { rack, .. } | RuntimeNodeKind::Rack { rack } => {
                    rack.rebuild(rate, responses);
                }
                RuntimeNodeKind::Split { pre, post, .. } => {
                    pre.rebuild(rate, responses);
                    post.rebuild(rate, responses);
                }
                RuntimeNodeKind::GroupInput { .. }
                | RuntimeNodeKind::InstrumentBus { .. }
                | RuntimeNodeKind::Mix { .. }
                | RuntimeNodeKind::Output { .. } => {}
            }
        }
    }

    /// Whether groups enter the graph through `GroupInput` nodes; otherwise
    /// voices sum into the instrument buses its `InstrumentBus` nodes run.
    #[must_use]
    #[inline]
    pub fn has_group_inputs(&self) -> bool {
        self.has_group_inputs
    }

    /// Number of compiled nodes in the DAG.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Number of stereo output stems addressed by [`ir::GraphNodeKind::Output`] nodes (at least 1).
    #[must_use]
    pub fn output_count(&self) -> usize {
        self.nodes
            .iter()
            .filter_map(|n| match n.kind {
                RuntimeNodeKind::Output { bus_index } => Some(usize::from(bus_index) + 1),
                _ => None,
            })
            .max()
            .unwrap_or(1)
    }

    #[inline]
    fn record_dirty(&mut self, idx: usize) {
        if let Some(slot) = self.dirty_nodes.get_mut(self.dirty_count) {
            *slot = idx;
            self.dirty_count += 1;
        }
    }

    /// Clears only nodes whose audio or sidechain buffers were dirtied on the previous span.
    pub fn clear(&mut self, _frames: usize) {
        if self.dirty_count == 0 {
            return;
        }
        for pos in 0..self.dirty_count {
            let Some(&idx) = self.dirty_nodes.get(pos) else {
                continue;
            };
            let Some(node) = self.nodes.get_mut(idx) else {
                continue;
            };
            clear_buf(&mut node.buffer, &mut node.dirty_len);
            if let Some(sc) = node.sidechain.as_deref_mut() {
                clear_buf(sc, &mut node.sc_dirty_len);
            } else {
                node.sc_dirty_len = 0;
            }
            node.has_signal = false;
        }
        self.dirty_count = 0;
    }

    /// Injects summed stereo audio for `group` into every matching `GroupInput` node.
    pub fn add_group_audio(&mut self, group: u16, audio: &[[f32; 2]]) {
        let len = audio.len().min(self.max_frames);
        let Some(src) = audio.get(..len) else { return };
        if !has_audio(src) {
            return;
        }
        let g = usize::from(group);
        let (Some(&start), Some(&end)) =
            (self.group_node_off.get(g), self.group_node_off.get(g + 1))
        else {
            return;
        };
        for pos in start as usize..end as usize {
            let Some(&idx) = self.group_node_idx.get(pos) else {
                continue;
            };
            let became_dirty = self
                .nodes
                .get_mut(idx)
                .is_some_and(|node| node.write_audio(src, 1.0, false, len));
            if became_dirty {
                self.record_dirty(idx);
            }
        }
    }

    /// Injects redirected stereo audio directly into the `bus_index`-th `Bus`
    /// node, or falls back to any `Output { bus_index }` node when the graph has
    /// no bus at that index. Returns `true` if a destination node accepted it.
    pub fn add_bus_audio(&mut self, bus_index: usize, audio: &[[f32; 2]]) -> bool {
        let len = audio.len().min(self.max_frames);
        let Some(src) = audio.get(..len) else {
            return false;
        };
        let nonzero = has_audio(src);
        if let Some(&idx) = self.bus_nodes.get(bus_index) {
            if nonzero
                && let Some(node) = self.nodes.get_mut(idx)
                && node.write_audio(src, 1.0, false, len)
            {
                self.record_dirty(idx);
            }
            return true;
        }
        let (Some(&start), Some(&end)) = (
            self.output_node_off.get(bus_index),
            self.output_node_off.get(bus_index + 1),
        ) else {
            return false;
        };
        let mut delivered = false;
        for pos in start as usize..end as usize {
            let Some(&idx) = self.output_node_idx.get(pos) else {
                continue;
            };
            if self.nodes.get(idx).is_some_and(|n| n.buffer.len() >= len) {
                if nonzero
                    && let Some(node) = self.nodes.get_mut(idx)
                    && node.write_audio(src, 1.0, false, len)
                {
                    self.record_dirty(idx);
                }
                delivered = true;
            }
        }
        delivered
    }

    /// Processes the DAG in topological order with zero heap allocations and
    /// sums terminal [`ir::GraphNodeKind::Output`] nodes into `outputs[bus_index]`.
    /// `InstrumentBus` nodes run `buses` (silent without them).
    pub fn process(
        &mut self,
        frames: usize,
        tempo: f32,
        mut buses: Option<Buses<'_>>,
        outputs: &mut [&mut [[f32; 2]]],
    ) {
        let len = frames.min(self.max_frames);
        for order_pos in 0..self.order.len() {
            let Some(&idx) = self.order.get(order_pos) else {
                continue;
            };
            if let Some(RuntimeNodeKind::InstrumentBus { bus }) =
                self.nodes.get(idx).map(|n| &n.kind)
            {
                let bus = *bus;
                if let Some(b) = buses.as_mut() {
                    bus::run(b.buses, bus, b.live, b.taps, b.rate, len);
                    self.route_bus(idx, b.buses.get(bus), len, outputs);
                }
                continue;
            }
            let Some(node) = self.nodes.get_mut(idx) else {
                continue;
            };
            let was_clean = node.is_clean();
            let Some(buf) = node.buffer.get_mut(..len) else {
                continue;
            };
            let was_dirty = node.dirty_len > 0 || node.has_signal;
            let sc_active = node.sc_dirty_len > 0;
            let sidechain_slice = node.sidechain.as_deref().and_then(|s| s.get(..len));
            let mut post_has_audio = was_dirty;
            let mut pre_has_audio = was_dirty;
            let mut became_dirty = false;

            match &mut node.kind {
                RuntimeNodeKind::GroupInput { .. } => {
                    if was_dirty {
                        snapshot_pre(&mut node.pre_fader, buf);
                    }
                }
                RuntimeNodeKind::Bus { rack, gain, pan } => {
                    if !was_dirty && !sc_active && node.asleep && rack.is_asleep() {
                        rack.tick_asleep(len);
                        continue;
                    }
                    if rack.active() {
                        rack.process_with_sidechain(buf, sidechain_slice, &mut [], tempo);
                        pre_has_audio = was_dirty || has_audio(buf);
                    }
                    if pre_has_audio {
                        snapshot_pre(&mut node.pre_fader, buf);
                        apply_gain_pan(buf, *gain, *pan);
                        post_has_audio = *gain != 0.0;
                        node.dirty_len = node.dirty_len.max(len);
                        node.asleep = false;
                        became_dirty = was_clean && len > 0;
                    } else {
                        post_has_audio = false;
                        if !sc_active && rack.is_asleep() {
                            node.asleep = true;
                        }
                    }
                }
                RuntimeNodeKind::Rack { rack } => {
                    if !was_dirty && !sc_active && node.asleep && rack.is_asleep() {
                        rack.tick_asleep(len);
                        continue;
                    }
                    if rack.active() {
                        rack.process_with_sidechain(buf, sidechain_slice, &mut [], tempo);
                        post_has_audio = was_dirty || has_audio(buf);
                        pre_has_audio = post_has_audio;
                    }
                    if post_has_audio {
                        snapshot_pre(&mut node.pre_fader, buf);
                        node.dirty_len = node.dirty_len.max(len);
                        node.asleep = false;
                        became_dirty = was_clean && len > 0;
                    } else if !sc_active && rack.is_asleep() {
                        node.asleep = true;
                    }
                }
                RuntimeNodeKind::Split {
                    pre,
                    post,
                    amp_gain,
                    amp_pan,
                } => {
                    if !was_dirty
                        && !sc_active
                        && node.asleep
                        && pre.is_asleep()
                        && post.is_asleep()
                    {
                        pre.tick_asleep(len);
                        post.tick_asleep(len);
                        continue;
                    }
                    if pre.active() {
                        pre.process_with_sidechain(buf, sidechain_slice, &mut [], tempo);
                        pre_has_audio = was_dirty || has_audio(buf);
                    }
                    if pre_has_audio {
                        snapshot_pre(&mut node.pre_fader, buf);
                        apply_gain_pan(buf, *amp_gain, *amp_pan);
                        post_has_audio = *amp_gain != 0.0;
                    } else {
                        post_has_audio = false;
                    }
                    if post.active() {
                        post.process_with_sidechain(buf, sidechain_slice, &mut [], tempo);
                        post_has_audio = post_has_audio || has_audio(buf);
                    }
                    if post_has_audio || pre_has_audio {
                        node.dirty_len = node.dirty_len.max(len);
                        node.asleep = false;
                        became_dirty = was_clean && len > 0;
                    } else if !sc_active && pre.is_asleep() && post.is_asleep() {
                        node.asleep = true;
                    }
                }
                RuntimeNodeKind::Mix { gain, pan } => {
                    if was_dirty {
                        snapshot_pre(&mut node.pre_fader, buf);
                        apply_gain_pan(buf, *gain, *pan);
                        post_has_audio = *gain != 0.0;
                    }
                }
                RuntimeNodeKind::InstrumentBus { .. } => {}
                RuntimeNodeKind::Output { bus_index } => {
                    if was_dirty
                        && let Some(out) = outputs
                            .get_mut(usize::from(*bus_index))
                            .and_then(|slice| slice.get_mut(..len))
                    {
                        add_stereo(out, buf, 1.0);
                    }
                }
            }

            if became_dirty {
                self.record_dirty(idx);
            }
            if !post_has_audio && !pre_has_audio {
                continue;
            }

            // Route outgoing edges to downstream nodes (guaranteed `to != idx` in a DAG).
            let edge_count = self.nodes.get(idx).map_or(0, |n| n.edges.len());
            if edge_count == 0 {
                continue;
            }
            for ei in 0..edge_count {
                let Some((to, gain, post_fader, sidechain)) = self
                    .nodes
                    .get(idx)
                    .and_then(|n| n.edges.get(ei))
                    .map(|e| (e.to, e.gain, e.post_fader, e.sidechain))
                else {
                    continue;
                };
                if to == idx || gain == 0.0 {
                    continue;
                }
                let use_pre =
                    !post_fader && self.nodes.get(idx).is_some_and(|n| n.pre_fader.is_some());
                if (use_pre && !pre_has_audio) || (!use_pre && !post_has_audio) {
                    continue;
                }
                // Split `self.nodes` cleanly without unsafe code.
                let (src_node, dst_node) = if idx < to {
                    let (left, right) = self.nodes.split_at_mut(to);
                    let (Some(s), Some(d)) = (left.get(idx), right.first_mut()) else {
                        continue;
                    };
                    (s, d)
                } else {
                    let (left, right) = self.nodes.split_at_mut(idx);
                    let (Some(s), Some(d)) = (right.first(), left.get_mut(to)) else {
                        continue;
                    };
                    (s, d)
                };
                let src_slice = if !post_fader && let Some(pre) = src_node.pre_fader.as_deref() {
                    pre.get(..len)
                } else {
                    src_node.buffer.get(..len)
                };
                let dst_became_dirty = if let Some(src) = src_slice {
                    dst_node.write_audio(src, gain, sidechain, len)
                } else {
                    false
                };
                if dst_became_dirty {
                    self.record_dirty(to);
                }
            }
        }
    }

    /// Instrument bus node `idx`'s output along its edges. Its sends to other
    /// instrument buses already ran (with their fader taps and modulated
    /// levels, in [`bus::run`]): those edges only order the graph.
    fn route_bus(
        &mut self,
        idx: usize,
        bus: Option<&BusState>,
        len: usize,
        outputs: &mut [&mut [[f32; 2]]],
    ) {
        let Some(mix) = bus.and_then(|b| b.mix.get(..len)) else {
            return;
        };
        if !has_audio(mix) {
            return;
        }
        for ei in 0..self.nodes.get(idx).map_or(0, |n| n.edges.len()) {
            let Some((to, gain, sidechain)) = self
                .nodes
                .get(idx)
                .and_then(|n| n.edges.get(ei))
                .map(|e| (e.to, e.gain, e.sidechain))
            else {
                continue;
            };
            if gain == 0.0 {
                continue;
            }
            if !sidechain
                && let Some(dst) = self.nodes.get(to)
                && let RuntimeNodeKind::Output { bus_index } = dst.kind
                && dst.edges.is_empty()
            {
                if let Some(out) = outputs
                    .get_mut(usize::from(bus_index))
                    .and_then(|slice| slice.get_mut(..len))
                {
                    add_stereo(out, mix, gain);
                }
                continue;
            }
            let became_dirty = if let Some(dst) = self.nodes.get_mut(to)
                && !matches!(dst.kind, RuntimeNodeKind::InstrumentBus { .. })
            {
                dst.write_audio(mix, gain, sidechain, len)
            } else {
                false
            };
            if became_dirty {
                self.record_dirty(to);
            }
        }
    }
}

/// Lowers `plan`'s buses to a graph: one `InstrumentBus` node per plan bus
/// (node `b` is plan bus `b`, which runs its own racks, faders and sends),
/// each send to a later bus as an edge, and every bus that plays out into
/// the `Output` of its stem (`Bus::output`; 0 is main). Voices and group
/// chains sum into the buses as before; the instrument's insert, send and
/// main racks run after the graph on stem 0 only.
#[must_use]
pub fn lower(plan: &Plan) -> ir::AudioGraph {
    let mut graph = ir::AudioGraph::default();
    let buses: Vec<ir::NodeId> = (0..plan.buses.len())
        .map_while(|b| u16::try_from(b).ok())
        .map(|bus| graph.push_node(ir::GraphNodeKind::InstrumentBus { bus }))
        .collect();
    // Outputs come after every bus, so the push order stays a valid order.
    let mut outs: Vec<(u8, ir::NodeId)> = Vec::new();
    let mut output = |graph: &mut ir::AudioGraph, stem: u8| match outs.iter().find(|o| o.0 == stem)
    {
        Some(&(_, id)) => id,
        None => {
            let id = graph.push_node(ir::GraphNodeKind::Output {
                bus_index: stem,
                layout: ir::ChannelLayout::Stereo,
            });
            outs.push((stem, id));
            id
        }
    };
    output(&mut graph, 0);
    for (b, bus) in plan.buses.iter().enumerate() {
        let Some(&from) = buses.get(b) else { continue };
        // A send to an earlier bus would come a span late: the engine drops it.
        for send in bus.sends.iter().filter(|s| s.bus > b) {
            if let Some(&to) = buses.get(send.bus) {
                graph.connect(from, to, send.level, send.post_fader);
            }
        }
        if bus.to_main {
            let out = output(&mut graph, bus.output);
            graph.connect(from, out, 1.0, true);
        }
    }
    graph
}

#[inline]
fn clear_buf(buf: &mut [[f32; 2]], dirty: &mut usize) {
    if *dirty > 0 {
        if let Some(slice) = buf.get_mut(..*dirty) {
            slice.fill([0.0; 2]);
        }
        *dirty = 0;
    }
}

#[inline]
fn snapshot_pre(pre_fader: &mut Option<Box<[[f32; 2]]>>, buf: &[[f32; 2]]) {
    if let Some(pre) = pre_fader.as_mut().and_then(|b| b.get_mut(..buf.len())) {
        pre.copy_from_slice(buf);
    }
}

#[inline]
fn add_stereo(dst: &mut [[f32; 2]], src: &[[f32; 2]], gain: f32) {
    if gain == 0.0 {
        return;
    }
    kontra_dsp::core::simd::mix_scaled_stereo(dst, src, gain, gain);
}

#[inline]
fn has_audio(buf: &[[f32; 2]]) -> bool {
    let (chunks, rem) = buf.as_flattened().as_chunks::<8>();
    for c in chunks {
        let mut bits = 0u32;
        for &x in c {
            bits |= x.to_bits() & 0x7FFF_FFFF;
        }
        if bits != 0 {
            return true;
        }
    }
    rem.iter().any(|&x| (x.to_bits() & 0x7FFF_FFFF) != 0)
}

#[inline]
fn apply_gain_pan(buf: &mut [[f32; 2]], gain: f32, pan: f32) {
    if gain == 1.0 && pan == 0.0 {
        return;
    }
    if gain == 0.0 {
        buf.fill([0.0; 2]);
        return;
    }
    let [[l, _], [_, r]] = effects::balance(pan);
    let (gl, gr) = (gain * l, gain * r);
    if gl == 1.0 && gr == 1.0 {
        return;
    }
    if gl == gr {
        let (chunks, rem) = buf.as_flattened_mut().as_chunks_mut::<8>();
        for c in chunks {
            for x in c.iter_mut() {
                *x = x.algebraic_mul(gl);
            }
        }
        for x in rem {
            *x = x.algebraic_mul(gl);
        }
    } else {
        let (chunks, rem) = buf.as_chunks_mut::<4>();
        for c in chunks {
            for f in c.iter_mut() {
                f[0] = f[0].algebraic_mul(gl);
                f[1] = f[1].algebraic_mul(gr);
            }
        }
        for f in rem {
            f[0] = f[0].algebraic_mul(gl);
            f[1] = f[1].algebraic_mul(gr);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn lowered_sends_use_slot_levels_at_the_insert_tap() {
        let fx = |kind| {
            Some(ir::Effect {
                kind,
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })
        };
        let inst = ir::Instrument {
            groups: vec![ir::Group::DEFAULT],
            inserts: vec![
                fx(ir::EffectKind::Sends([
                    0.5, 0.0, 0.25, 0.0, 0.0, 0.0, 0.0, 0.0,
                ])),
                fx(ir::EffectKind::Gain(0.0)),
            ],
            sends: vec![
                fx(ir::EffectKind::Gain(1.0)),
                None,
                fx(ir::EffectKind::Gain(2.0)),
                fx(ir::EffectKind::Gain(8.0)),
            ],
            ..ir::Instrument::DEFAULT
        };
        let graph = ir::AudioGraph::from_instrument(&inst);
        let mut rt = GraphRuntime::new(&graph, 48000, 32, &[]).unwrap();
        rt.add_group_audio(0, &[[1.0; 2]; 32]);
        let mut out = [[0.0; 2]; 32];
        rt.process(32, 120.0, None, &mut [&mut out]);
        assert!((out[31][0] - 1.0).abs() < 1e-4, "{out:?}");
    }

    #[test]
    fn graph_runtime_runs_split_rack_pre_fader_send_and_multi_stem_outputs() {
        let mut graph = ir::AudioGraph::default();
        let pre_fx = graph.push_effect(ir::Effect {
            kind: ir::EffectKind::Gain(0.5),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        let post_fx = graph.push_effect(ir::Effect {
            kind: ir::EffectKind::Gain(0.5),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });

        let g0 = graph.push_node(ir::GraphNodeKind::GroupInput { group: 0 });
        // Split: input 1.0 -> pre (x0.5 = 0.5) -> pre-fader send gets 0.5 -> amp (x0.5 = 0.25) -> post (x0.5 = 0.125)
        let split = graph.push_node(ir::GraphNodeKind::Split {
            pre_amp: vec![pre_fx],
            post_amp: vec![post_fx],
            amp_gain: 0.5,
            amp_pan: 0.0,
        });
        let out_main = graph.push_node(ir::GraphNodeKind::Output {
            bus_index: 0,
            layout: ir::ChannelLayout::Stereo,
        });
        let out_aux = graph.push_node(ir::GraphNodeKind::Output {
            bus_index: 1,
            layout: ir::ChannelLayout::Stereo,
        });

        graph.connect(g0, split, 1.0, true);
        graph.connect(split, out_main, 1.0, true);
        graph.connect(split, out_aux, 1.0, false);

        let mut rt = GraphRuntime::new(&graph, 48_000, 64, &[]).unwrap();
        let input = [[1.0, 1.0]; 32];
        rt.clear(32);
        rt.add_group_audio(0, &input);

        let mut main_buf = [[0.0; 2]; 32];
        let mut aux_buf = [[0.0; 2]; 32];
        let mut outs: [&mut [[f32; 2]]; 2] = [&mut main_buf, &mut aux_buf];
        rt.process(32, 120.0, None, &mut outs);

        // Main output sees full chain: 1.0 * 0.5 (pre) * 0.5 (amp) * 0.5 (post) = 0.125
        assert!(
            (main_buf[31][0] - 0.125).abs() < 1e-4,
            "main {}",
            main_buf[31][0]
        );
        // Aux stem tapped pre-fader after pre-amp FX: 1.0 * 0.5 = 0.5
        assert!(
            (aux_buf[31][0] - 0.5).abs() < 1e-4,
            "aux {}",
            aux_buf[31][0]
        );
    }

    #[test]
    fn buses_lower_in_order_with_forward_sends_only() {
        let mut plan = kontra_plan::Plan::new(Vec::new(), 1);
        let main = plan.buses.first().cloned().expect("one bus");
        plan.buses = vec![main.clone(), main.clone(), main];
        let send = |bus| ir::BusSend {
            bus,
            level: 0.5,
            post_fader: true,
            ..ir::BusSend::DEFAULT
        };
        plan.buses[1].sends = vec![send(0), send(2)];
        plan.buses[1].to_main = false;
        let graph = lower(&plan);
        assert!(graph.validate().is_empty(), "{:?}", graph.validate());
        let kinds: Vec<_> = graph.nodes.iter().map(|n| n.kind.clone()).collect();
        assert_eq!(kinds[1], ir::GraphNodeKind::InstrumentBus { bus: 1 });
        let edges: Vec<_> = graph.edges.iter().map(|e| (e.from.0, e.to.0)).collect();
        assert_eq!(
            edges,
            [(0, 3), (1, 2), (2, 3)],
            "bus 1 -> 0 dropped, 1 not on main"
        );
    }

    #[test]
    fn instrument_bus_nodes_run_the_buses_as_the_bus_loop_does() {
        let mut plan = kontra_plan::Plan::new(Vec::new(), 1);
        let main = plan.buses.first().cloned().unwrap();
        plan.buses = vec![main.clone(), main];
        plan.buses[0].sends = vec![ir::BusSend {
            bus: 1,
            level: 0.5,
            post_fader: true,
            ..ir::BusSend::DEFAULT
        }];
        plan.buses[0].pan = -0.5;
        let behaviour = kontra_behaviour::Behaviour::new(&plan);
        let live = Live {
            behaviour: &behaviour,
            scripts: &[],
            now: kontra_time::SampleTime(0),
            seconds: 0.0,
            tempo: 120.0,
        };
        let rate = 48_000;
        let fresh = || -> Vec<BusState> {
            let mut b: Vec<_> = plan.buses.iter().map(|b| BusState::new(b, rate)).collect();
            b[0].mix[..32].fill([1.0, 0.25]);
            b[1].mix[..32].fill([0.125, 0.5]);
            b
        };
        // The bus loop: each bus in order, those on main summed.
        let mut looped = fresh();
        let mut want = [[0.0f32; 2]; 32];
        for at in 0..2 {
            bus::run(&mut looped, at, &live, &mut [], rate, 32);
            if looped[at].to_main {
                for (o, m) in want.iter_mut().zip(looped[at].mix.iter()) {
                    o[0] += m[0];
                    o[1] += m[1];
                }
            }
        }
        let mut graph = ir::AudioGraph::default();
        let b0 = graph.push_node(ir::GraphNodeKind::InstrumentBus { bus: 0 });
        let b1 = graph.push_node(ir::GraphNodeKind::InstrumentBus { bus: 1 });
        let out = graph.push_node(ir::GraphNodeKind::Output {
            bus_index: 0,
            layout: ir::ChannelLayout::Stereo,
        });
        graph.connect(b0, b1, 0.5, true);
        graph.connect(b0, out, 1.0, true);
        graph.connect(b1, out, 1.0, true);
        let mut rt = GraphRuntime::new(&graph, rate, 64, &[]).unwrap();
        let mut buses = fresh();
        let mut got = [[0.0f32; 2]; 32];
        rt.clear(32);
        let run = Buses {
            buses: &mut buses,
            live: &live,
            taps: &mut [],
            rate,
        };
        rt.process(32, 120.0, Some(run), &mut [&mut got]);
        assert_eq!(got, want);
        assert!(got[31][1] > 0.0, "bus 0's send reached bus 1");
    }

    #[test]
    fn graph_runtime_sidechain_key_ducks_program_audio() {
        let mut graph = ir::AudioGraph::default();
        let comp = graph.push_effect(ir::Effect {
            kind: ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: -24.0,
                ratio: 10.0,
                knee_db: 0.0,
                attack_ms: 0.5,
                release_ms: 50.0,
                makeup_db: 0.0,
                makeup_slope: 0.0,
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                mix: 1.0,
                detector: ir::Detector::Input,
                sidechain_hz: None,
                sidechain_bus: None,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        let prog = graph.push_node(ir::GraphNodeKind::GroupInput { group: 0 });
        let key = graph.push_node(ir::GraphNodeKind::GroupInput { group: 1 });
        let comp_node = graph.push_node(ir::GraphNodeKind::Rack {
            effects: vec![comp],
            layout: ir::ChannelLayout::Stereo,
        });
        let out_node = graph.push_node(ir::GraphNodeKind::Output {
            bus_index: 0,
            layout: ir::ChannelLayout::Stereo,
        });
        graph.connect(prog, comp_node, 1.0, true);
        graph.connect_sidechain(key, comp_node, 1.0);
        graph.connect(comp_node, out_node, 1.0, true);

        // 1. Program only (no sidechain key): passes uncompressed at ~0.5.
        let mut rt = GraphRuntime::new(&graph, 48_000, 256, &[]).unwrap();
        let mut prog_only = [[0.0; 2]; 256];
        for _ in 0..4 {
            prog_only.fill([0.0; 2]);
            rt.clear(256);
            rt.add_group_audio(0, &[[0.5; 2]; 256]);
            rt.process(256, 120.0, None, &mut [&mut prog_only]);
        }

        // 2. Key only (no program): output is completely silent.
        let mut rt_key = GraphRuntime::new(&graph, 48_000, 256, &[]).unwrap();
        let mut key_only = [[0.0; 2]; 256];
        rt_key.clear(256);
        rt_key.add_group_audio(1, &[[0.9; 2]; 256]);
        rt_key.process(256, 120.0, None, &mut [&mut key_only]);

        // 3. Program + loud key: program is heavily ducked!
        let mut rt_duck = GraphRuntime::new(&graph, 48_000, 256, &[]).unwrap();
        let mut ducked = [[0.0; 2]; 256];
        for _ in 0..4 {
            ducked.fill([0.0; 2]);
            rt_duck.clear(256);
            rt_duck.add_group_audio(0, &[[0.5; 2]; 256]);
            rt_duck.add_group_audio(1, &[[0.9; 2]; 256]);
            rt_duck.process(256, 120.0, None, &mut [&mut ducked]);
        }

        assert!(
            prog_only[255][0] > 0.45,
            "program-only should pass uncompressed: {}",
            prog_only[255][0]
        );
        assert!(
            key_only
                .iter()
                .all(|f| f[0].abs() < 1e-6 && f[1].abs() < 1e-6),
            "key-only must not bleed into Main Out"
        );
        assert!(
            ducked[255][0] < prog_only[255][0] * 0.25,
            "sidechain key must duck program: prog_only={}, ducked={}",
            prog_only[255][0],
            ducked[255][0]
        );
    }

    #[test]
    fn graph_runtime_dirty_tracking_handles_silent_to_active_transitions_cleanly() {
        let mut graph = ir::AudioGraph::default();
        let g0 = graph.push_node(ir::GraphNodeKind::GroupInput { group: 0 });
        let g1 = graph.push_node(ir::GraphNodeKind::GroupInput { group: 1 });
        let mix = graph.push_node(ir::GraphNodeKind::Mix {
            gain: 0.5,
            pan: 0.0,
        });
        let out = graph.push_node(ir::GraphNodeKind::Output {
            bus_index: 0,
            layout: ir::ChannelLayout::Stereo,
        });
        graph.connect(g0, mix, 1.0, true);
        graph.connect(g1, mix, 0.0, true);
        graph.connect(mix, out, 1.0, true);

        let mut rt = GraphRuntime::new(&graph, 48_000, 64, &[]).unwrap();
        let mut dst = [[0.0; 2]; 64];
        // Silent block -> zero output.
        rt.clear(64);
        rt.add_group_audio(0, &[[0.0; 2]; 64]);
        rt.process(64, 120.0, None, &mut [&mut dst]);
        assert!(dst.iter().flatten().all(|&v| v == 0.0));

        // Active block on g0 (and ignored 0-gain edge on g1) -> exact 0.25.
        rt.clear(64);
        rt.add_group_audio(0, &[[0.5; 2]; 64]);
        rt.add_group_audio(1, &[[1.0; 2]; 64]);
        rt.process(64, 120.0, None, &mut [&mut dst]);
        assert!(dst.iter().all(|f| (f[0] - 0.25).abs() < 1e-6));

        // Back to silent -> previous dirty buffer cleared completely.
        dst.fill([0.0; 2]);
        rt.clear(64);
        rt.process(64, 120.0, None, &mut [&mut dst]);
        assert!(dst.iter().flatten().all(|&v| v == 0.0));
    }

    #[test]
    fn graph_runtime_silent_nodes_auto_sleep_and_preserve_delay_tail() {
        let mut graph = ir::AudioGraph::default();
        let delay = graph.push_effect(ir::Effect {
            kind: ir::EffectKind::Delay(ir::Delay {
                direct: 0.0,
                time: ir::DelayTime::Ms(15.0),
                depth_ms: 5.0,
                second_head: true,
                input: [[1.0, 0.0], [0.0, 1.0]],
                feedback: [[0.3, 0.0], [0.0, 0.3]],
                output: [[1.0, 0.0], [0.0, 1.0]],
                damping_hz: 16_000.0,
                low_cut_hz: 0.0,
                steep_low_cut: false,
                body: std::borrow::Cow::Borrowed(&[]),
                triangle_s: None,
                shape: std::borrow::Cow::Borrowed(&[]),
                noise: [0.0; 2],
                high_shelf: None,
                spread_ms: 0.0,
                rate: ir::Rate::Hz(0.0),
                phase: 0.0,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        let g0 = graph.push_node(ir::GraphNodeKind::GroupInput { group: 0 });
        let g1 = graph.push_node(ir::GraphNodeKind::GroupInput { group: 1 });
        let fx0 = graph.push_node(ir::GraphNodeKind::Rack {
            effects: vec![delay],
            layout: ir::ChannelLayout::Stereo,
        });
        let fx1 = graph.push_node(ir::GraphNodeKind::Rack {
            effects: vec![delay],
            layout: ir::ChannelLayout::Stereo,
        });
        let out = graph.push_node(ir::GraphNodeKind::Output {
            bus_index: 0,
            layout: ir::ChannelLayout::Stereo,
        });
        graph.connect(g0, fx0, 1.0, true);
        graph.connect(g1, fx1, 1.0, true);
        graph.connect(fx0, out, 1.0, true);
        graph.connect(fx1, out, 1.0, true);

        let mut rt = GraphRuntime::new(&graph, 48_000, 64, &[]).unwrap();
        // Starts asleep with zero dirty nodes.
        assert!(rt.nodes[fx0.0 as usize].asleep);
        assert!(rt.nodes[fx1.0 as usize].asleep);

        // Inject a brief impulse into group 0 only; group 1 stays asleep.
        let mut impulse = [[0.0; 2]; 64];
        impulse[0] = [1.0, 1.0];
        let mut out_buf = [[0.0; 2]; 64];
        rt.clear(64);
        rt.add_group_audio(0, &impulse);
        rt.process(64, 120.0, None, &mut [&mut out_buf]);
        assert!(!rt.nodes[fx0.0 as usize].asleep, "active node must wake");
        assert!(
            rt.nodes[fx1.0 as usize].asleep,
            "silent sibling must stay asleep"
        );

        // Run silent blocks: the 20 ms delay (~960 samples = 15 blocks) MUST ring out!
        let mut saw_echo = false;
        for _ in 0..40 {
            out_buf.fill([0.0; 2]);
            rt.clear(64);
            rt.process(64, 120.0, None, &mut [&mut out_buf]);
            if out_buf.iter().any(|f| f[0].abs() > 0.1) {
                saw_echo = true;
            }
        }
        assert!(saw_echo, "delay tail was cut off early");

        // After enough silent blocks for the feedback tail to decay below -140 dB, fx0 re-sleeps.
        for _ in 0..2500 {
            out_buf.fill([0.0; 2]);
            rt.clear(64);
            rt.process(64, 120.0, None, &mut [&mut out_buf]);
        }
        assert!(
            rt.nodes[fx0.0 as usize].asleep,
            "decayed node should auto-sleep"
        );
        assert_eq!(
            rt.dirty_count, 0,
            "fully asleep graph should have zero dirty nodes"
        );
    }
}
