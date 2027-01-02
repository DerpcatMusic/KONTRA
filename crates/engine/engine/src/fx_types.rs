//! Effects a script loads into a slot by type (`$ENGINE_PAR_EFFECT_TYPE` /
//! `EFFECT_SUBTYPE`: [`ir::SlotType`]) or convolution IR response (`load_ir_sample`).

use std::sync::atomic::{AtomicU8, AtomicU16, AtomicU32, AtomicUsize, Ordering};

use kontra_ir as ir;

use crate::queue::Exit;
use crate::racks::{self, Dsp, Rack, Responses};
use crate::script::Kind;
use crate::{Engine, Plan, Response};

pub(crate) const REQUESTS: usize = 16;

/// High-bit sentinel in `EffectRequest::response` indicating an external disk IR
/// path staged in the lock-free [`DISK_IR_POOL`] (zero audio-thread allocs/I/O,
/// preserving exact `EffectRequest` field layout for host callers).
pub(crate) const DISK_IR_TAG: u16 = 0x8000;
const DISK_IR_SLOTS: usize = 256;
const DISK_IR_MAX_BYTES: usize = 512;

struct DiskIrSlot {
    seq: AtomicU32,
    tag: AtomicU16,
    len: AtomicU16,
    bytes: [AtomicU8; DISK_IR_MAX_BYTES],
}

impl DiskIrSlot {
    const fn new() -> Self {
        Self {
            seq: AtomicU32::new(0),
            tag: AtomicU16::new(0),
            len: AtomicU16::new(0),
            bytes: [const { AtomicU8::new(0) }; DISK_IR_MAX_BYTES],
        }
    }
}

static DISK_IR_NEXT: AtomicUsize = AtomicUsize::new(0);
static DISK_IR_POOL: [DiskIrSlot; DISK_IR_SLOTS] = [const { DiskIrSlot::new() }; DISK_IR_SLOTS];

/// Stages a disk IR path name in the lock-free static pool for off-thread
/// [`Prepared::new`] resolution. Strictly real-time safe: zero heap allocation,
/// zero locks, zero filesystem I/O.
pub(crate) fn stage_disk_ir_name(name: &str) -> Option<u16> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > DISK_IR_MAX_BYTES {
        return None;
    }
    let bytes = trimmed.as_bytes();
    let ticket = DISK_IR_NEXT.fetch_add(1, Ordering::Relaxed);
    let tag = ((ticket >> 8) as u16) & 0x7F;
    for probe in 0..8 {
        let idx = ticket.wrapping_add(probe) & (DISK_IR_SLOTS - 1);
        let Some(slot) = DISK_IR_POOL.get(idx) else {
            continue;
        };
        let s = slot.seq.load(Ordering::Acquire);
        if (s & 1) != 0 {
            continue;
        }
        if slot
            .seq
            .compare_exchange(s, s.wrapping_add(1), Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            continue;
        }
        slot.tag.store(tag, Ordering::Relaxed);
        slot.len.store(bytes.len() as u16, Ordering::Relaxed);
        for (dst, &b) in slot.bytes.iter().zip(bytes) {
            dst.store(b, Ordering::Relaxed);
        }
        slot.seq.store(s.wrapping_add(2), Ordering::Release);
        return Some(DISK_IR_TAG | (tag << 8) | (idx as u16));
    }
    None
}

/// Reads back a staged disk IR name off the audio thread.
pub(crate) fn read_disk_ir_name(handle: u16) -> Option<String> {
    if (handle & DISK_IR_TAG) == 0 {
        return None;
    }
    let idx = usize::from(handle & 0xFF);
    let want_tag = (handle >> 8) & 0x7F;
    let slot = DISK_IR_POOL.get(idx)?;
    let mut buf = [0u8; DISK_IR_MAX_BYTES];
    for _ in 0..8 {
        let s1 = slot.seq.load(Ordering::Acquire);
        if (s1 & 1) != 0 {
            std::thread::yield_now();
            continue;
        }
        let tag = slot.tag.load(Ordering::Relaxed);
        let len = usize::from(slot.len.load(Ordering::Relaxed)).min(DISK_IR_MAX_BYTES);
        for (dst, src) in buf.iter_mut().zip(slot.bytes.iter()).take(len) {
            *dst = src.load(Ordering::Relaxed);
        }
        std::sync::atomic::fence(Ordering::Acquire);
        let s2 = slot.seq.load(Ordering::Acquire);
        if s1 == s2 {
            if tag != want_tag {
                return None;
            }
            return std::str::from_utf8(buf.get(..len)?).ok().map(str::to_owned);
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
pub struct EffectRequest {
    pub at: ir::RackAt,
    pub slot: u8,
    pub ty: Option<u16>,
    pub effect: Option<ir::Effect>,
    pub response: Option<(u16, ir::Impulse)>,
    pub script: u8,
    /// 0 for a user's swap (a mixer's replace or remove): no script waits.
    pub id: i32,
    pub epoch: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct StagedFx {
    pub at: ir::RackAt,
    pub slot: u8,
    pub effect: Option<ir::Effect>,
    pub id: i32,
    pub epoch: u64,
}

/// A request with its processor built.
pub struct Prepared {
    request: EffectRequest,
    dsp: Dsp,
    aux_dsp: Option<Dsp>,
    response: Option<(String, ir::Impulse, Response)>,
    group_racks: Option<racks::PreparedGroupRacks>,
}

impl Prepared {
    #[must_use]
    pub fn new(request: EffectRequest, plan: Option<&Plan>, rate: u32) -> Self {
        let response = request.response.and_then(|(index, law)| {
            if let Some(name) = read_disk_ir_name(index) {
                let responses = plan.map_or(&[][..], |p| &p.responses[..]);
                let script = plan.and_then(|p| p.scripts.get(usize::from(request.script)));
                return match kontra_racks::bus::locate_ir_sample(responses, &name, script) {
                    Ok(fi) => {
                        let (rname, sample) = responses.get(fi)?;
                        Some((
                            rname.clone(),
                            law,
                            crate::response(sample, &law, rate).ok()?,
                        ))
                    }
                    Err(Some(path)) => {
                        let path_str = path.to_str()?;
                        let key = path_str.to_lowercase();
                        let owned = crate::zone_edits::describe(path_str)?;
                        Some((key, law, crate::response(&owned, &law, rate).ok()?))
                    }
                    Err(None) => None,
                };
            }
            let (name, sample) = plan?.responses.get(usize::from(index))?;
            Some((name.clone(), law, crate::response(sample, &law, rate).ok()?))
        });
        let group_racks = match (request.at, plan) {
            (ir::RackAt::Group(g), Some(p)) => usize::try_from(g).ok().and_then(|gi| {
                let mut groups = p.groups.clone();
                let grp = groups.get_mut(gi)?;
                let slot = grp.inserts.get_mut(usize::from(request.slot))?;
                *slot = request.effect.clone();
                let mutated = vec![(gi, grp.inserts.clone())];
                Some(racks::PreparedGroupRacks::build_from(
                    &groups, p, rate, mutated,
                ))
            }),
            _ => None,
        };
        let build_dsp = || match (&response, request.response) {
            (Some((_, _, r)), _) => racks::convolver(r),
            (None, Some(_)) => Dsp::None,
            (None, None) => racks::processor(request.effect.as_ref(), rate, &Responses(&[], &[])),
        };
        let dsp = if matches!(request.at, ir::RackAt::Group(_)) {
            Dsp::None
        } else {
            build_dsp()
        };
        let aux_dsp = (request.at == ir::RackAt::Sends
            && usize::from(request.slot) < crate::AUX_CHANNELS)
            .then(build_dsp);
        Self {
            request,
            dsp,
            aux_dsp,
            response,
            group_racks,
        }
    }

    #[must_use]
    pub fn request(&self) -> &EffectRequest {
        &self.request
    }
    #[must_use]
    pub fn response_name(&self) -> Option<&str> {
        self.response.as_ref().map(|(name, ..)| name.as_str())
    }
}

fn push_bounded<T>(vec: &mut Vec<T>, item: T) {
    if vec.len() < vec.capacity() {
        vec.push(item);
    }
}

fn find_slot_entry<T: Copy>(
    entries: &[(ir::RackAt, u8, T)],
    at: ir::RackAt,
    slot: i32,
) -> Option<T> {
    entries
        .iter()
        .find(|&&(a, s, _)| a == at && i32::from(s) == slot)
        .map(|&(_, _, v)| v)
}

impl Engine {
    fn in_init(&self) -> bool {
        self.building || self.running.is(Kind::Init)
    }

    fn stage_fx(&mut self, at: ir::RackAt, slot: u8, effect: Option<ir::Effect>, id: i32) {
        self.staged_fx.retain(|s| (s.at, s.slot) != (at, slot));
        let epoch = self.recall_epoch;
        push_bounded(
            &mut self.staged_fx,
            StagedFx {
                at,
                slot,
                effect,
                id,
                epoch,
            },
        );
    }

    pub(crate) fn load_type(
        &mut self,
        id: i32,
        subtype: bool,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<i32> {
        let types = &self.plan.slot_shapes.types;
        let ty = types
            .iter()
            .position(|t| t.id == id && t.subtype == subtype)?;
        let target = types.get(ty)?;
        let (ty, target_kind, effect) =
            (u16::try_from(ty).ok()?, target.kind, target.effect.clone());
        let (at, n) = (
            crate::knobs::rack_at(group, generic)?,
            u8::try_from(slot).ok()?,
        );
        let effect = effect.map(|e| {
            if matches!(at, ir::RackAt::Sends) {
                ir::Effect { dry: 0.0, ..e }
            } else {
                e
            }
        });
        let init = self.in_init();
        let _ = self.raw_slot_at_mut(at, slot)?;
        let same = if subtype {
            self.subtype(group, slot, generic) == Some(id)
        } else {
            self.effect_type(group, slot, generic) == Some(target_kind)
        };
        if same {
            return Some(if init {
                -1
            } else {
                self.start_async(Exit::Done)
            });
        }
        if init {
            if group < 0 {
                self.wanted.retain(|p| (p.0, p.1) != (slot, generic));
            }
            self.staged_fx.retain(|s| (s.at, s.slot) != (at, n));
            if let ir::RackAt::Group(g) = at {
                self.group_written(g as usize);
                if self.building
                    && let Some(dst) = std::sync::Arc::make_mut(&mut self.plan).slot_mut(at, n)
                {
                    *dst = effect.clone();
                }
            }
            *self.raw_slot_at_mut(at, slot)? = effect;
            self.mark_loaded(at, n, ty);
            return Some(-1);
        }
        let id = self.queue(at, n, Some(ty), effect.clone(), None)?;
        self.mark_loaded(at, n, ty);
        self.stage_fx(at, n, effect, id);
        Some(id)
    }

    pub(crate) fn set_reverb_network_with(
        &mut self,
        script: &crate::ScriptPlan,
        n: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let network = usize::try_from(n)
            .ok()
            .and_then(|n| script.reverb_networks.get(n).cloned());
        let init = self.in_init();
        let Some(slot_now) = self.effect_mut(group, slot, generic) else {
            return false;
        };
        let (Some(network), ir::EffectKind::Reverb(r)) = (network, &mut slot_now.kind) else {
            return false;
        };
        if r.network.as_ref() == Some(&network) {
            return true;
        }
        if init {
            r.network = Some(network);
            return true;
        }
        let mut effect = slot_now.clone();
        if let ir::EffectKind::Reverb(r) = &mut effect.kind {
            r.network = Some(network);
        }
        let Some((at, sn)) = crate::knobs::rack_at(group, generic).zip(u8::try_from(slot).ok())
        else {
            return false;
        };
        let Some(id) = self.queue(at, sn, None, Some(effect.clone()), None) else {
            return false;
        };
        self.stage_fx(at, sn, Some(effect), id);
        true
    }

    pub(crate) fn request_response(
        &mut self,
        slot: i32,
        generic: i32,
        index: u16,
        law: ir::Impulse,
    ) -> Option<i32> {
        let at = crate::knobs::rack_at(-1, generic)?;
        self.queue(at, u8::try_from(slot).ok()?, None, None, Some((index, law)))
    }

    fn queue(
        &mut self,
        at: ir::RackAt,
        slot: u8,
        ty: Option<u16>,
        effect: Option<ir::Effect>,
        response: Option<(u16, ir::Impulse)>,
    ) -> Option<i32> {
        if self.requests.len() >= REQUESTS {
            return None;
        }
        let (script, id) = (self.running.slot, self.next_async_id());
        self.requests.push(EffectRequest {
            at,
            slot,
            ty,
            effect,
            response,
            script,
            id,
            epoch: self.recall_epoch,
        });
        Some(id)
    }

    pub fn drain_requests(&mut self, mut f: impl FnMut(EffectRequest)) {
        self.requests.drain(..).for_each(&mut f);
    }

    pub fn install(&mut self, prepared: Prepared) -> Prepared {
        let Prepared {
            request: mut r,
            dsp,
            mut aux_dsp,
            mut response,
            mut group_racks,
        } = prepared;
        if r.id != 0 && r.epoch != self.recall_epoch {
            return Prepared {
                request: r,
                dsp,
                aux_dsp,
                response,
                group_racks,
            };
        }
        let mut from_staged = false;
        let mut newer_staged = false;
        if let Some(pos) = self
            .staged_fx
            .iter()
            .position(|s| (s.at, s.slot) == (r.at, r.slot))
        {
            if r.id == 0 {
                self.staged_fx.swap_remove(pos);
            } else if self.staged_fx.get(pos).is_some_and(|s| s.id == r.id) {
                let s = self.staged_fx.swap_remove(pos);
                if r.response.is_none() {
                    r.effect = s.effect;
                    from_staged = true;
                }
            } else {
                newer_staged = true;
            }
        }
        if newer_staged {
            (r.id != 0).then(|| self.queue_async(r.script, r.id, Exit::Done));
            return Prepared {
                request: r,
                dsp,
                aux_dsp,
                response,
                group_racks,
            };
        }
        let effect = match r.response {
            None => Some(r.effect.take()),
            Some(_) => self.retarget(r.at, r.slot, &mut response).map(Some),
        };
        let swapped = if let ir::RackAt::Group(g) = r.at {
            let gi = g as usize;
            let si = usize::from(r.slot);
            let old = self
                .groups
                .get_mut(gi)
                .and_then(|grp| grp.inserts.get_mut(si))
                .map(Option::take);
            match (effect, old) {
                (Some(eff), Some(prev)) if group_racks.is_some() => {
                    if let Some(gr) = &mut group_racks {
                        if let Some((_, ins)) = gr.mutated.iter_mut().find(|(idx, _)| *idx == gi) {
                            if let Some(live) = self.groups.get(gi) {
                                for (k, slot) in ins.iter_mut().enumerate() {
                                    if k != si
                                        && let Some(cur) = live.inserts.get(k)
                                    {
                                        slot.clone_from(cur);
                                    }
                                }
                            }
                            if let Some(dst) = ins.get_mut(si) {
                                *dst = eff.clone();
                            }
                        }
                        self.apply_group_racks(gr);
                    }
                    if let Some(dst) = self
                        .groups
                        .get_mut(gi)
                        .and_then(|grp| grp.inserts.get_mut(si))
                    {
                        *dst = eff;
                    }
                    self.refresh_fx_meters_flag();
                    self.group_written(gi);
                    self.refresh_all(None);
                    Ok((prev, dsp))
                }
                (eff, prev) => {
                    if let (Some(prev), Some(dst)) = (
                        prev,
                        self.groups
                            .get_mut(gi)
                            .and_then(|grp| grp.inserts.get_mut(si)),
                    ) {
                        *dst = prev;
                    }
                    r.effect = eff.flatten();
                    Err(dsp)
                }
            }
        } else {
            match (effect, self.rack_slot(r.at, r.slot)) {
                (Some(effect), Some((rack, n))) => {
                    if let (Some(aux), Some(adsp)) = (rack.aux.as_deref_mut(), aux_dsp.take()) {
                        aux_dsp = Some(
                            aux.install(n, effect.clone(), adsp)
                                .map_or_else(|e| e, |(_, o)| o),
                        );
                    }
                    rack.install(n, effect, dsp)
                }
                (effect, _) => {
                    r.effect = effect.flatten();
                    Err(dsp)
                }
            }
        };
        if let (true, Some(ty)) = (swapped.is_ok() && !from_staged && !newer_staged, r.ty) {
            self.mark_loaded(r.at, r.slot, ty);
        }
        let exit = Exit::from(swapped.is_ok());
        let (effect, dsp) = swapped.unwrap_or_else(|dsp| (r.effect, dsp));
        (r.id != 0).then(|| self.queue_async(r.script, r.id, exit));
        Prepared {
            request: EffectRequest { effect, ..r },
            dsp,
            aux_dsp,
            response,
            group_racks,
        }
    }

    fn retarget(
        &mut self,
        at: ir::RackAt,
        slot: u8,
        response: &mut Option<(String, ir::Impulse, Response)>,
    ) -> Option<ir::Effect> {
        let (rack, n) = self.rack_slot(at, slot)?;
        let current = rack.slots.get(n)?.as_ref()?;
        let ir::EffectKind::Convolution { .. } = current.kind else {
            return None;
        };
        let (bypass, output, dry) = (current.bypass, current.output, current.dry);
        let (name, law, _) = response.as_ref()?;
        let j = match self
            .loaded
            .iter()
            .position(|(m, l, _)| m == name && l == law)
        {
            Some(j) => j,
            None if self.loaded.len() < self.loaded.capacity() => {
                self.loaded.push(response.take()?);
                self.loaded.len() - 1
            }
            None => return None,
        };
        let impulse = u16::try_from(self.plan.impulses.len() + j).ok()?;
        Some(ir::Effect {
            kind: ir::EffectKind::Convolution { impulse },
            bypass,
            output,
            dry,
        })
    }

    pub(crate) fn loaded_type(&self, at: ir::RackAt, slot: i32) -> Option<u16> {
        find_slot_entry(&self.behaviour.loaded, at, slot)
    }

    pub(crate) fn subtype(&self, group: i32, slot: i32, generic: i32) -> Option<i32> {
        let (plan, at) = (&self.plan, crate::knobs::rack_at(group, generic)?);
        let shapes = &plan.slot_shapes;
        if let Some(shape) = crate::knobs::shape_slot(plan, at, slot)
            .and_then(|n| self.behaviour.shapes.get(n).copied().flatten())
            .and_then(|on| shapes.shapes.get(usize::from(on)))
        {
            return Some(shape.id);
        }
        if let Some(ty) = self.loaded_type(at, slot) {
            return shapes.types.get(usize::from(ty)).map(|t| t.reads);
        }
        find_slot_entry(&shapes.subtypes, at, slot)
    }

    pub(crate) fn effect_type(&self, group: i32, slot: i32, generic: i32) -> Option<i32> {
        let at = crate::knobs::rack_at(group, generic)?;
        let types = &self.plan.slot_shapes.types;
        if let Some(ty) = self.loaded_type(at, slot) {
            return types.get(usize::from(ty)).map(|t| t.kind);
        }
        let saved = find_slot_entry(&self.plan.slot_shapes.saved_types, at, slot);
        let none = types
            .iter()
            .find(|t| !t.subtype && t.effect.is_none())
            .map(|t| t.kind);
        match self.slot_ref(group, slot, generic)? {
            Some(_) => saved,
            None => none,
        }
    }

    fn mark_loaded(&mut self, at: ir::RackAt, slot: u8, ty: u16) {
        if let Some(n) = crate::knobs::shape_slot(&self.plan, at, i32::from(slot))
            && let Some(on) = self.behaviour.shapes.get_mut(n)
        {
            *on = None;
        }
        self.behaviour
            .held
            .retain(|&(a, s, ..)| (a, s) != (at, slot));
        let shapes = &self.plan.slot_shapes;
        if let Some(t) = shapes.types.get(usize::from(ty)).filter(|t| !t.subtype) {
            for &(_, name, value) in shapes.fresh.iter().filter(|f| f.0 == t.id) {
                push_bounded(&mut self.behaviour.held, (at, slot, name, value));
            }
        }
        self.behaviour
            .loaded
            .retain(|&(a, s, _)| (a, s) != (at, slot));
        push_bounded(&mut self.behaviour.loaded, (at, slot, ty));
        self.behaviour
            .knobs
            .retain(|&(a, s, _)| (a, s) != (at, slot));
        if let Some(model) = self.plan.knob_model(at, slot, Some(ty)) {
            push_bounded(
                &mut self.behaviour.knobs,
                (at, slot, kontra_behaviour::positions(model)),
            );
        }
    }

    pub fn rack_slot(&mut self, at: ir::RackAt, slot: u8) -> Option<(&mut Rack, usize)> {
        let n = usize::from(slot);
        match at {
            ir::RackAt::Group(_) => None,
            ir::RackAt::Inserts => Some((&mut self.rack, n)),
            ir::RackAt::Main => Some((&mut self.main, n)),
            ir::RackAt::MainBus => Some((&mut self.buses.first_mut()?.rack, n)),
            ir::RackAt::Sends => Some((self.sends.get_mut(n)?, 0)),
            ir::RackAt::Bus(b) => Some((&mut self.buses.get_mut(usize::from(b) + 1)?.rack, n)),
        }
    }
}
#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use kontra_ir as ir;
    use kontra_stream::{Store, StoreConfig};

    use super::Prepared;
    use crate::{Engine, Plan};

    #[test]
    fn a_prepared_effect_crosses_threads() {
        fn send<T: Send>() {}
        send::<Prepared>();
    }

    #[test]
    fn init_load_type_clears_pending_wanted_impulse_on_kind_change() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 8);
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Convolution { impulse: 0 },
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.slot_shapes.types.push(ir::SlotType {
            id: 42,
            subtype: false,
            kind: 42,
            reads: 0,
            effect: Some(ir::Effect {
                kind: ir::EffectKind::Gain(1.0),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            laws: Arc::from([]),
            model: None,
        });
        let mut engine = Engine::new(Arc::new(plan), store.client(), 48_000);
        engine.building = true;
        engine.wanted.push((0, 1, 0, ir::Impulse::PLAIN));
        let res = engine.load_type(42, false, -1, 0, 1);
        assert_eq!(res, Some(-1));
        assert!(
            engine.wanted.is_empty(),
            "changing slot kind in init must clear pending impulse entry"
        );
    }

    #[test]
    fn recall_discards_queued_and_stale_in_flight_effect_requests() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(Vec::new(), 8);
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Gain(1.0),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.slot_shapes.types.push(ir::SlotType {
            id: 7,
            subtype: false,
            kind: 7,
            reads: 0,
            effect: None,
            laws: Arc::from([]),
            model: None,
        });
        let plan = Arc::new(plan);
        let mut engine = Engine::new(Arc::clone(&plan), store.client(), 48_000);
        // Queue two requests after init: drain the first (in-flight), leave the second queued.
        assert!(engine.load_type(7, false, -1, 0, 1).is_some());
        let mut drained = Vec::new();
        engine.drain_requests(|r| drained.push(r));
        assert_eq!(drained.len(), 1);
        assert!(engine.load_type(7, false, -1, 0, 1).is_some());

        let prepared = Prepared::new(drained.pop().unwrap(), Some(&plan), 48_000);
        let _ = engine.recall(Box::new([]));

        // Queued pre-recall request was discarded by recall.
        let mut after_recall = Vec::new();
        engine.drain_requests(|r| after_recall.push(r));
        assert!(after_recall.is_empty());

        // Installing the stale in-flight Prepared must not overwrite the recalled slot.
        let _returned = engine.install(prepared);
        assert!(
            engine.rack.slots[0].is_some(),
            "stale pre-recall install must not clobber slot after recall"
        );
    }

    #[test]
    fn kt02_effect_type_swap_compares_type_id_not_ir_discriminant() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let make_reverb = |predelay_ms| ir::Effect {
            kind: ir::EffectKind::Reverb(ir::Reverb {
                seconds: 2.0,
                size: 1.0,
                network: None,
                damping: 0.5,
                diffusion: 0.8,
                predelay_ms,
                high_cut_hz: 10_000.0,
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 0.5,
                modulation_hz: 0.5,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        let reverb_a = make_reverb(10.0);
        let reverb_b = make_reverb(80.0);
        let eq_a = ir::Effect {
            kind: ir::EffectKind::Eq([ir::Bell::FLAT; 4]),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        let mut eq_b_bands = [ir::Bell::FLAT; 4];
        eq_b_bands[0].gain_db = 3.0;
        let eq_b = ir::Effect {
            kind: ir::EffectKind::Eq(eq_b_bands),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        let slot_ty = |id, effect| ir::SlotType {
            id,
            subtype: false,
            kind: id,
            reads: 0,
            effect: Some(effect),
            laws: Arc::from([]),
            model: None,
        };

        let mut plan = Plan::new(Vec::new(), 8);
        plan.inserts = vec![Some(reverb_a.clone())];
        plan.slot_shapes.saved_types = vec![(ir::RackAt::Inserts, 0, 39)];
        plan.slot_shapes.types = vec![
            slot_ty(39, reverb_a),
            slot_ty(51, reverb_b.clone()),
            slot_ty(24, eq_a),
            slot_ty(28, eq_b.clone()),
        ];
        let plan = Arc::new(plan);
        let mut engine = Engine::new(Arc::clone(&plan), store.client(), 48_000);

        // Reloading the same effect type ID (39 -> 39) keeps the slot as-is.
        assert!(engine.load_type(39, false, -1, 0, 1).is_some());
        let mut drained = Vec::new();
        engine.drain_requests(|r| drained.push(r));
        assert!(
            drained.is_empty(),
            "same effect type ID must not queue a reload"
        );

        // Swapping 39 -> 51: both share EffectKind::Reverb,
        // but differ in effect type ID, so this MUST queue a swap.
        assert!(engine.load_type(51, false, -1, 0, 1).is_some());
        engine.drain_requests(|r| drained.push(r));
        assert_eq!(
            drained.len(),
            1,
            "KT-02: swapping 39 -> 51 must not no-op on EffectKind discriminant"
        );
        let req = drained.pop().expect("queued type 51 swap");
        assert_eq!(req.ty, Some(1));
        assert_eq!(req.effect, Some(reverb_b));
        let _ = engine.install(Prepared::new(req, Some(&plan), 48_000));
        assert_eq!(engine.effect_type(-1, 0, 1), Some(51));

        // Reloading type 51 after install must now no-op.
        assert!(engine.load_type(51, false, -1, 0, 1).is_some());
        engine.drain_requests(|r| drained.push(r));
        assert!(drained.is_empty(), "same loaded type 51 must no-op");

        // In `on init`, swapping between two colliding Eq types (24 -> 28)
        // must replace the slot immediately.
        engine.building = true;
        assert_eq!(engine.load_type(24, false, -1, 0, 1), Some(-1));
        assert_eq!(engine.effect_type(-1, 0, 1), Some(24));
        assert_eq!(engine.load_type(28, false, -1, 0, 1), Some(-1));
        assert_eq!(engine.effect_type(-1, 0, 1), Some(28));
        assert_eq!(engine.rack.slots[0], Some(eq_b));
    }
}
