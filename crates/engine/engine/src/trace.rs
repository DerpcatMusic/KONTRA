//! Bounded opt-in events for offline diagnostics; compiled out of normal builds.

pub use kontra_trace::{RouteUnit, RouteValue, TraceEvent, VoiceEvent};

pub(crate) use kontra_trace::Trace;

/// Records `event` on voice slot `id`.
pub(crate) fn voice(
    trace: &mut Trace,
    frame: u64,
    id: usize,
    slot: &crate::Slot,
    event: VoiceEvent,
) {
    trace.push(TraceEvent::Voice {
        frame,
        slot: id,
        zone: slot.zone,
        event,
        position: slot.voice.position(),
        step: slot.voice.step(),
        gain: slot.voice.current_gain(),
    });
}

impl crate::Engine {
    #[inline(always)]
    pub(crate) fn trace_route(
        &self,
        zone: &crate::Zone,
        route: &kontra_ir::Mod,
        source: Option<f32>,
        value: impl Into<f64>,
        unit: RouteUnit,
    ) {
        if self.trace.is_none() {
            return;
        }
        self.trace_route_cold(zone, route, source, value.into(), unit);
    }

    #[cold]
    #[inline(never)]
    fn trace_route_cold(
        &self,
        zone: &crate::Zone,
        route: &kontra_ir::Mod,
        source: Option<f32>,
        value: f64,
        unit: RouteUnit,
    ) {
        let Some(trace) = &self.trace else { return };
        let mut controllers = trace.routes.controllers();
        if controllers == 0 {
            return;
        }
        let source_kind = route.route.driver();
        let group = self.groups.get(zone.group as usize);
        let direct_mask = group.map_or(0, |g| source_kind.map_or(0, |s| g.reads_cc_mask(s)));
        let related_mask = group.map_or(0, |g| {
            source_kind.map_or(0, |s| g.reads_modulated_cc_mask(s))
        });
        let is_onset = trace.routes.is_onset();
        if is_onset {
            controllers &= related_mask;
            if controllers == 0 {
                return;
            }
        }
        let callback = self
            .running
            .is(crate::Kind::Controller)
            .then_some((self.running.slot, self.running.callback_id));
        let is_script_channel = source_kind
            .and_then(kontra_ir::Source::script_channel)
            .is_some();
        while controllers != 0 {
            let cc = controllers.trailing_zeros() as u8;
            controllers &= controllers - 1;
            let bit = 1u128 << cc;
            let direct = (direct_mask & bit) != 0;
            let related = (related_mask & bit) != 0;
            if related || callback.is_some() || is_script_channel {
                trace.routes.push(kontra_trace::RouteSample {
                    frame: self.now.0,
                    controller: cc,
                    mod_slot: route.slot,
                    target: route.target,
                    route: route.route,
                    source,
                    value,
                    unit,
                    direct_controller_source: direct,
                    controller_can_affect: related,
                    script_callback: callback,
                });
            }
        }
    }
}
