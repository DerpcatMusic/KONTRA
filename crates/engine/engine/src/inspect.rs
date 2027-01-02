//! What a script did since load, for diagnostics and the parity tools.

use kontra_vm::{Action, HostApi, HostCall, Text};

use crate::Engine;

/// A voice's current gain, before its sample and effects, sampled between blocks.
#[derive(Clone, Copy, Debug)]
pub struct VoiceObservation {
    pub zone: usize,
    pub position: f64,
    pub released: bool,
    pub gain: kontra_voice::Gain,
    pub missing_frames: u64,
    #[cfg(feature = "trace")]
    pub step: f64,
    pub envelope_stage: &'static str,
    pub envelope_level: f32,
    pub id: i32,
    pub origin: Option<&'static str>,
    pub note_released: bool,
    pub pedal_held: bool,
    pub fading: bool,
    #[cfg(feature = "trace")]
    pub last_peak: f32,
}

pub use kontra_plan::edit::{
    BusRouteObservation, EqRouteObservation, RouteObservation, SharedEffectObservation,
    VoiceEffectObservation,
};

impl Engine {
    #[must_use]
    pub fn pgs_budget(&self) -> crate::PgsBudget {
        self.pgs.budget()
    }

    pub fn purged(&self) -> impl Iterator<Item = usize> + '_ {
        self.groups
            .iter()
            .enumerate()
            .filter_map(|(n, g)| g.purged.then_some(n))
    }

    /// Each group's level, pan and tune as its scripts left them.
    pub fn group_levels(&self) -> impl Iterator<Item = crate::Level> + '_ {
        self.groups.iter().map(|g| g.level)
    }

    /// Each group's [`crate::plan::Group::cycling`] now.
    pub fn group_cycles(&self) -> impl Iterator<Item = Option<bool>> + '_ {
        self.groups.iter().map(|g| g.cycling)
    }

    /// The MIDI channels (one bit each, 16 per port) whose notes an All Sound
    /// Off or All Notes Off ended since the last call. One the instrument or
    /// its script refused is not among them.
    pub fn take_notes_ended(&mut self) -> u64 {
        std::mem::take(&mut self.notes_ended)
    }

    /// Puts back levels read by [`Engine::group_levels`]; levels for another
    /// number of groups are ignored.
    pub fn restore_group_levels(&mut self, levels: &[crate::Level]) {
        if levels.len() == self.groups.len() {
            for (group, &level) in self.groups.iter_mut().zip(levels) {
                group.level = level;
            }
        }
    }

    pub fn eq_chains(&self) -> (usize, usize) {
        let zones = self
            .plan
            .zones
            .iter()
            .filter(|z| {
                self.group_chain
                    .get(z.group as usize)
                    .is_some_and(Option::is_some)
            })
            .count();
        (self.chains.len(), zones)
    }

    pub fn mods(&self) -> impl Iterator<Item = &kontra_ir::Mod> + '_ {
        self.groups.iter().flat_map(|g| &g.mods)
    }

    #[cfg(feature = "trace")]
    pub fn inspect_levels(&self) -> (Vec<crate::Level>, Vec<(f32, f32, bool)>) {
        (
            self.groups.iter().map(|g| g.level).collect(),
            self.buses
                .iter()
                .map(|b| (b.gain, b.pan, b.enabled))
                .collect(),
        )
    }

    pub fn voice_filters(&self) -> (usize, Vec<f32>) {
        self.voice_cutoffs()
    }

    pub fn voices(&self) -> impl Iterator<Item = (usize, f64, kontra_voice::Gain)> + '_ {
        self.voices
            .iter()
            .filter(|s| s.voice.is_active())
            .map(|s| (s.zone, s.voice.position(), s.voice.target_gain()))
    }

    #[must_use]
    pub fn last_message(&self) -> &str {
        self.last_message.as_str()
    }

    #[must_use]
    pub fn unhandled_actions(&self) -> Vec<(Action, u32)> {
        self.diagnostics.unhandled_actions()
    }

    #[must_use]
    pub fn unanswered_pars(&self) -> Vec<([i32; 4], u32)> {
        self.runtime_gaps().unanswered_pars()
    }

    #[must_use]
    pub fn runtime_gaps(&self) -> &crate::RuntimeGapSnapshot {
        self.diagnostics.snapshot()
    }

    #[must_use]
    pub fn action_calls(&self) -> Vec<(Action, u32)> {
        self.diagnostics.action_calls()
    }

    pub fn answers(&mut self, action: Action) -> bool {
        let before = self.diagnostics.unhandled_count(action);
        let (mut cells, mut text_out) = ([0i64; 64], Text::EMPTY);
        self.call(HostCall {
            action,
            context: 0,
            ints: &[0; 8],
            texts: &[Text::EMPTY; 4],
            cells: &mut cells,
            text_cells: &mut [],
            text_out: &mut text_out,
        });
        self.diagnostics.unhandled_count(action) == before
    }

    #[must_use]
    pub fn script_faults(&self) -> Vec<kontra_vm::Faults> {
        self.vms
            .iter()
            .flatten()
            .map(kontra_vm::Vm::faults)
            .collect()
    }

    /// Fault counters indexed by compiled runtime script slot, preserving slot
    /// indices even when an earlier slot has no active VM.
    #[must_use]
    pub fn script_slot_faults(&self) -> Vec<Option<kontra_vm::Faults>> {
        self.vms
            .iter()
            .map(|vm| vm.as_ref().map(kontra_vm::Vm::faults))
            .collect()
    }

    #[cfg(feature = "trace")]
    #[must_use]
    pub fn trace_events(&self) -> &[crate::TraceEvent] {
        self.trace.as_ref().map_or(&[], |t| t.events())
    }

    #[cfg(feature = "trace")]
    #[must_use]
    pub fn trace_dropped(&self) -> u64 {
        self.trace
            .as_ref()
            .map_or(0, |t| t.dropped.saturating_add(t.routes.dropped()))
    }

    #[cfg(feature = "trace")]
    pub fn clear_trace(&mut self) {
        if let Some(t) = &mut self.trace {
            t.clear();
            t.routes.clear();
        }
    }

    #[cfg(feature = "trace")]
    pub fn trace_route_values(&self) -> impl Iterator<Item = crate::RouteValue> + '_ {
        self.trace.iter().flat_map(|t| t.routes.iter())
    }

    pub fn set_render_mode(&mut self, mode: kontra_voice::RenderMode) {
        for slot in &mut self.voices {
            slot.voice.set_render_mode(mode);
        }
    }

    #[cfg(feature = "trace")]
    #[must_use]
    pub fn offline_wait_timeouts(&self) -> u64 {
        self.voices
            .iter()
            .map(|s| s.voice.offline_wait_timeouts())
            .sum()
    }

    pub fn inspect_voices(&self) -> impl Iterator<Item = VoiceObservation> + '_ {
        self.voices.iter().filter(|s| s.voice.is_active()).map(|s| {
            let note = s.note.and_then(|r| Some((r, self.notes.get(r)?)));
            VoiceObservation {
                zone: s.zone,
                position: s.voice.position(),
                released: s.voice.is_released(),
                gain: s.voice.current_gain(),
                missing_frames: s.voice.missing_frames(),
                #[cfg(feature = "trace")]
                step: s.voice.step(),
                envelope_stage: s.voice.envelope_stage(),
                envelope_level: s.voice.envelope_level(),
                id: note.map_or(0, |(r, _)| r.event_id()),
                origin: note.map(|(_, n)| match n.origin {
                    crate::ledger::Origin::Host => "host",
                    crate::ledger::Origin::Child(_) => "child",
                    crate::ledger::Origin::Script => "script",
                }),
                note_released: note.is_some_and(|(_, n)| n.released),
                pedal_held: note.is_some_and(|(_, n)| n.pedal_held),
                fading: s.voice.is_ending(),
                #[cfg(feature = "trace")]
                last_peak: s.voice.last_peak(),
            }
        })
    }

    fn active_voice_mods(
        &self,
        mut f: impl FnMut(
            usize,
            usize,
            &crate::plan::Zone,
            &crate::ledger::Note,
            &kontra_ir::Mod,
            kontra_plan::modulation::Age<'_>,
        ),
    ) {
        for (voice_slot, slot) in self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, s)| s.voice.is_active())
        {
            let Some((zone, note)) = self
                .plan
                .zones
                .get(slot.zone)
                .zip(slot.note.and_then(|n| self.notes.get(n)))
            else {
                continue;
            };
            let Some(group) = self.groups.get(zone.group as usize) else {
                continue;
            };
            let age = self.slot_age(slot);
            for m in group.mods.iter().filter(|m| !m.bypass) {
                f(voice_slot, slot.zone, zone, note, m, age);
            }
        }
    }

    pub fn inspect_eq_routes(&self) -> Vec<EqRouteObservation> {
        let mut result = Vec::new();
        self.active_voice_mods(|voice_slot, zone_idx, zone, note, m, age| {
            let kontra_ir::ParamAddr::EqBandGain { insert, band } = m.route.target else {
                return;
            };
            let x = self.routed(zone, m.route.source, note, age);
            let band_gain_db = self
                .voice_bells(zone, insert, note, age)
                .and_then(|bells| bells.get(usize::from(band)).map(|b| b.gain_db));
            result.push(EqRouteObservation {
                voice_slot,
                zone: zone_idx,
                name: m.name.clone(),
                insert,
                band,
                source: x,
                contribution_db: x.map(|v| v * m.route.depth),
                band_gain_db,
            });
        });
        result
    }

    pub fn inspect_routes(&self) -> Vec<RouteObservation> {
        let mut out = Vec::new();
        self.active_voice_mods(|voice_slot, zone_idx, zone, note, m, age| {
            let input = m.route.driver();
            out.push(RouteObservation {
                voice_slot,
                zone: zone_idx,
                name: m.name.clone(),
                route: m.route,
                source: input.and_then(|s| self.source(zone, s, note, age)),
                routed: input.and_then(|s| self.routed(zone, s, note, age)),
            });
        });
        out
    }

    pub fn inspect_bus_routes(&self) -> impl Iterator<Item = BusRouteObservation> + '_ {
        self.buses.iter().enumerate().flat_map(|(bus, state)| {
            state
                .rack
                .route_amounts()
                .map(move |(route, amount)| BusRouteObservation { bus, route, amount })
        })
    }

    pub fn inspect_voice_effects(&self) -> Vec<VoiceEffectObservation> {
        let mut out = Vec::new();
        for (voice_slot, slot) in self
            .voices
            .iter()
            .enumerate()
            .filter(|(_, s)| s.voice.is_active())
        {
            let Some((zone, note)) = self
                .plan
                .zones
                .get(slot.zone)
                .zip(slot.note.and_then(|n| self.notes.get(n)))
            else {
                continue;
            };
            let age = self.slot_age(slot);
            for unit in &slot.rack {
                let Some(mut target) = self.voice_effect(zone, unit.insert, note, age) else {
                    continue;
                };
                match &mut target {
                    kontra_ir::EffectKind::Eq(bells) => {
                        if let Some(v) = self.voice_bells(zone, unit.insert, note, age) {
                            *bells = v;
                        }
                    }
                    kontra_ir::EffectKind::Filter(f) => {
                        if let Some(kontra_ir::EffectKind::Filter(base)) = self
                            .groups
                            .get(zone.group as usize)
                            .and_then(|g| g.inserts.get(usize::from(unit.insert)))
                            .and_then(Option::as_ref)
                            .map(|e| &e.kind)
                        {
                            *f = *base;
                        }
                        if let Some((hz, damping)) =
                            self.voice_filter_cached(zone, unit.insert, note, age, None)
                        {
                            (f.hz, f.damping) = (hz, damping);
                        }
                    }
                    _ => {}
                }
                out.push(VoiceEffectObservation {
                    voice_slot,
                    zone: slot.zone,
                    insert: unit.insert,
                    target,
                });
            }
        }
        out
    }

    pub fn inspect_shared_effects(&self) -> Vec<SharedEffectObservation> {
        let mut out = Vec::new();
        let mut add = |scope, owner, rack: &crate::racks::Rack| {
            out.extend(
                rack.inspect_slots()
                    .into_iter()
                    .enumerate()
                    .map(|(slot, effect)| SharedEffectObservation {
                        scope,
                        owner,
                        slot,
                        effect,
                    }),
            );
        };
        add("instrument", 0, &self.rack);
        add("main", 0, &self.main);
        for (owner, rack) in self.sends.iter().enumerate() {
            add("send", owner, rack);
        }
        for (owner, bus) in self.buses.iter().enumerate() {
            add("bus", owner, &bus.rack);
        }
        out
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]
mod runtime_gap_tests {
    use std::sync::Arc;

    use kontra_stream::{Store, StoreConfig};
    use kontra_vm::{Action, HostApi, HostCall, Text};

    use crate::{
        Callbacks, Controls, Engine, EnginePar, EnginePars, Group, MAX_RUNTIME_GAP_ACTIONS,
        MAX_RUNTIME_GAP_PARS, ParGapKind, Plan, RuntimeGapSnapshot, ScriptPlan, ir,
    };
    use kontra_vm::Executable;

    fn empty_script_plan(module_pars: EnginePars) -> ScriptPlan {
        ScriptPlan {
            executable: Executable::default(),
            callbacks: Callbacks::default(),
            coroutines: 4,
            data: Vec::new(),
            text_data: Vec::new(),
            source_folder: None,
            library_folder: None,
            rc_folder: None,
            factory_folder: None,
            restore: Vec::new(),
            restore_texts: Vec::new(),
            controls: Controls::default(),
            module_pars,
            view: None,
            reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
            reverb_networks: Vec::new(),
            lfo_units: Vec::new(),
            warp_modes: Vec::new(),
            mod_kinds: Vec::new(),
            knobs: Vec::new(),
            files: None,
            arrays: Vec::new(),
            hears_own_releases: false,
            held_release_ends_children: false,
            links: Vec::new(),
            midi_channel: None,
        }
    }

    fn call_action(engine: &mut Engine, action: Action, ints: &[i64]) {
        let mut cells = [0i64; 8];
        let mut text_out = Text::EMPTY;
        let _ = engine.call(HostCall {
            action,
            context: 0,
            ints,
            texts: &[Text::EMPTY; 2],
            cells: &mut cells,
            text_cells: &mut [],
            text_out: &mut text_out,
        });
    }

    #[test]
    fn get_par_miss_records_unanswered_address_and_distinguishes_held_only() {
        let store = Store::new(StoreConfig::DEFAULT).expect("store");
        let mut plan = Plan::new(Vec::new(), 4);
        let held_key = ir::held_key("test_held_par");
        let mut group = Group::standard();
        group.held.push((-1, held_key, 0));
        plan.groups.push(group);

        let pars = EnginePars {
            first: 7001,
            by_id: vec![Some(EnginePar::GroupHeld {
                key: held_key,
                set: ir::HeldSet::Keep,
            })]
            .into(),
            readouts: Box::default(),
            owners: Box::default(),
            accepts: Box::default(),
        };
        plan.scripts.push(empty_script_plan(pars));

        let mut engine = Engine::new(Arc::new(plan), store.client(), 48_000);

        // Unanswered GetEnginePar miss must record both action and parameter address.
        call_action(&mut engine, Action::GetEnginePar, &[99_001, 0, 1, -1]);
        call_action(&mut engine, Action::GetEnginePar, &[99_001, 0, 1, -1]);

        // HeldOnly SetEnginePar succeeds for readback (not an unhandled action)
        // and is classified separately as ParGapKind::HeldOnly.
        call_action(
            &mut engine,
            Action::SetEnginePar,
            &[7001, 500_000, 0, -1, -1],
        );

        let snap = engine.runtime_gaps();
        assert_eq!(snap.unhandled_actions().len(), 1);
        assert_eq!(snap.unhandled_actions()[0].action, Action::GetEnginePar);
        assert_eq!(snap.unhandled_actions()[0].calls, 2);

        assert_eq!(snap.par_gaps().len(), 2);
        let unanswered = snap
            .par_gaps()
            .iter()
            .find(|g| g.address == [99_001, 0, 1, -1])
            .expect("GetEnginePar miss address recorded");
        assert_eq!(unanswered.kind, ParGapKind::Unanswered);
        assert_eq!(unanswered.calls, 2);

        let held = snap
            .par_gaps()
            .iter()
            .find(|g| g.address == [7001, 0, -1, -1])
            .expect("HeldOnly parameter address recorded");
        assert_eq!(held.kind, ParGapKind::HeldOnly);
        assert_eq!(held.calls, 1);

        assert!(engine.unanswered_pars().contains(&([99_001, 0, 1, -1], 2)));
        assert_eq!(engine.runtime_gaps().par_calls, 3);
    }

    #[test]
    fn bounded_overflow_tracks_omitted_actions_and_par_calls_explicitly() {
        let store = Store::new(StoreConfig::DEFAULT).expect("store");
        let plan = Plan::new(Vec::new(), 4);
        let mut engine = Engine::new(Arc::new(plan), store.client(), 48_000);

        let total_actions = MAX_RUNTIME_GAP_ACTIONS + 5;
        // Parameter misses below also count as GetEnginePar. Include it in
        // the retained set regardless of the action table's declaration order.
        let actions = std::iter::once(Action::GetEnginePar).chain(
            Action::all()
                .iter()
                .copied()
                .filter(|a| *a != Action::GetEnginePar),
        );
        for (i, action) in actions.take(total_actions).enumerate() {
            let calls = if i < MAX_RUNTIME_GAP_ACTIONS { 1 } else { 2 };
            for _ in 0..calls {
                engine.count_unhandled(action);
            }
        }

        let total_pars = MAX_RUNTIME_GAP_PARS + 7;
        for i in 0..total_pars {
            call_action(
                &mut engine,
                Action::GetEnginePar,
                &[80_000 + i as i64, 0, 0, -1],
            );
        }

        let mut snap = RuntimeGapSnapshot::default();
        snap.clone_from(engine.runtime_gaps());

        assert_eq!(snap.unhandled_actions().len(), MAX_RUNTIME_GAP_ACTIONS);
        assert_eq!(snap.unhandled_actions_omitted_kinds, 5);
        assert_eq!(snap.unhandled_actions_omitted_calls, 10);

        assert_eq!(snap.par_gaps().len(), MAX_RUNTIME_GAP_PARS);
        assert_eq!(snap.par_gaps_overflow_calls, 7);
        assert_eq!(engine.runtime_gaps().par_calls, total_pars as u64);
    }

    #[test]
    fn script_slot_faults_preserves_slot_indices_across_vacant_vm_slots() {
        let store = Store::new(StoreConfig::DEFAULT).expect("store");
        let mut plan = Plan::new(Vec::new(), 4);
        plan.scripts.push(empty_script_plan(EnginePars::default()));
        plan.scripts.push(empty_script_plan(EnginePars::default()));
        let plan = Arc::new(plan);
        let mut engine = Engine::new(Arc::clone(&plan), store.client(), 48_000);

        let mut swap_plan = Arc::clone(&plan);
        let mut empty_vm = None;
        assert!(engine.swap_script(0, &mut swap_plan, &mut empty_vm));

        let by_slot = engine.script_slot_faults();
        assert_eq!(by_slot.len(), 2);
        assert!(by_slot[0].is_none(), "vacated slot 0 must remain None");
        assert!(
            by_slot[1].is_some(),
            "slot 1 must keep index 1 instead of shifting to 0"
        );
    }

    #[test]
    fn swap_script_rejects_mismatched_vm_and_accepts_bound_vm() {
        let store = Store::new(StoreConfig::DEFAULT).expect("store");
        let mut plan_a = Plan::new(Vec::new(), 4);
        plan_a
            .scripts
            .push(empty_script_plan(EnginePars::default()));
        plan_a
            .scripts
            .push(empty_script_plan(EnginePars::default()));
        let exec_a = plan_a.scripts[0].executable.clone();
        let plan_a = Arc::new(plan_a);
        let mut engine = Engine::new(Arc::clone(&plan_a), store.client(), 48_000);
        assert!(engine.vm(0).expect("slot 0 vm").is_bound_to(&exec_a));

        let mut plan_b = Plan::new(Vec::new(), 4);
        plan_b
            .scripts
            .push(empty_script_plan(EnginePars::default()));
        plan_b.scripts.push(plan_a.scripts[1].clone());
        plan_b.scripts[0].midi_channel = Some(3);
        let exec_b = plan_b.scripts[0].executable.clone();
        assert!(!exec_a.ptr_eq(&exec_b));
        let mut swap_plan_b = Arc::new(plan_b);

        engine.picked.push((0, 7, None));
        engine.picked.push((1, 8, None));
        assert!(engine.set_script_bypass(0, true));
        let co = kontra_vm::CoId::new(0, 1);
        for slot in [0, 1] {
            assert!(
                engine
                    .queue
                    .push(engine.now, crate::Work::Resume(slot, co, 1))
            );
        }

        // A VM bound to exec_a must be rejected when swapping in plan_b.
        let mut wrong_vm = Some(plan_a.scripts[0].build_vm());
        assert!(!engine.swap_script(0, &mut swap_plan_b, &mut wrong_vm));
        assert!(engine.vm(0).expect("slot 0 vm").is_bound_to(&exec_a));

        let mut wrong_capacity = Some(kontra_vm::Vm::new(
            &exec_b,
            swap_plan_b.scripts[0].coroutine_capacity() + 1,
        ));
        assert!(!engine.swap_script(0, &mut swap_plan_b, &mut wrong_capacity));

        // A VM bound to exec_b succeeds and returns the retired VM bound to exec_a.
        let mut right_vm = Some(swap_plan_b.scripts[0].build_vm());
        let mut unrelated = (*swap_plan_b).clone();
        unrelated.scripts[1] = empty_script_plan(EnginePars::default());
        assert!(!engine.swap_script(0, &mut Arc::new(unrelated), &mut right_vm));
        assert!(engine.swap_script(0, &mut swap_plan_b, &mut right_vm));
        assert!(engine.vm(0).expect("slot 0 vm").is_bound_to(&exec_b));
        assert!(right_vm.expect("retired vm").is_bound_to(&exec_a));
        assert!(engine.is_script_bypassed(0));
        assert_eq!(engine.script_channel(0), Some(3));
        assert_eq!(engine.picked.len(), 1);
        assert_eq!(engine.picked[0].0, 1);
        assert!(matches!(
            engine.queue.pop_due(engine.now),
            Some((_, crate::Work::Resume(1, ..)))
        ));
        assert!(engine.queue.pop_due(engine.now).is_none());
    }
}
