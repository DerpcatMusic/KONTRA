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

/// A live EQ route, sampled from the same source and law used by the engine.
#[derive(Clone, Debug)]
pub struct EqRouteObservation {
    pub voice_slot: usize,
    pub zone: usize,
    pub name: String,
    pub insert: u8,
    pub band: u8,
    pub source: Option<f32>,
    pub contribution_db: Option<f32>,
    pub band_gain_db: Option<f32>,
}

/// An active voice's route and the current input observed between spans.
#[derive(Clone, Debug)]
pub struct RouteObservation {
    pub voice_slot: usize,
    pub zone: usize,
    pub name: String,
    pub route: kontra_ir::ModRoute,
    pub source: Option<f32>,
    pub routed: Option<f32>,
}

/// One bus route's last applied amount.
#[derive(Clone, Copy, Debug)]
pub struct BusRouteObservation {
    pub bus: usize,
    pub route: kontra_ir::ModRoute,
    pub amount: f32,
}

/// Target parameters for one per-voice effect, sampled between spans.
#[derive(Clone, Debug)]
pub struct VoiceEffectObservation {
    pub voice_slot: usize,
    pub zone: usize,
    pub insert: u8,
    pub target: kontra_ir::EffectKind,
}

/// An instrument, main, send or bus effect after its last route update.
#[derive(Clone, Debug)]
pub struct SharedEffectObservation {
    pub scope: &'static str,
    pub owner: usize,
    pub slot: usize,
    pub effect: Option<kontra_ir::Effect>,
}

fn ranked_desc<K: Copy>(items: impl Iterator<Item = (K, u32)>) -> Vec<(K, u32)> {
    let mut out: Vec<_> = items.filter(|&(_, n)| n > 0).collect();
    out.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    out
}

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
        ranked_desc(
            Action::all()
                .iter()
                .copied()
                .zip(self.unhandled.iter().copied()),
        )
    }

    #[must_use]
    pub fn unanswered_pars(&self) -> Vec<([i32; 4], u32)> {
        ranked_desc(self.unanswered_pars.iter().copied())
    }

    #[must_use]
    pub fn action_calls(&self) -> Vec<(Action, u32)> {
        ranked_desc(
            Action::all()
                .iter()
                .copied()
                .zip(self.called.iter().copied()),
        )
    }

    pub fn answers(&mut self, action: Action) -> bool {
        let before = self.unhandled.get(usize::from(action.id())).copied();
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
        self.unhandled.get(usize::from(action.id())).copied() == before
    }

    #[must_use]
    pub fn script_faults(&self) -> Vec<kontra_vm::Faults> {
        self.vms
            .iter()
            .flatten()
            .map(kontra_vm::Vm::faults)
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
                        if let Some((hz, damping)) = self.voice_filter(zone, unit.insert, note, age)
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
