//! Instrument and bus racks run in slot order on their summed audio, so a
//! slot with state (an EQ, a convolution) sits where the format put it.
//! Group racks fold into each voice's matrix instead (voice_gain.rs).

use kontra_dsp::core::Levels;
use kontra_effects::MAX_SPAN;
use kontra_effects::matrix as effects;
use kontra_effects::summed as filters;
use kontra_ir as ir;
use kontra_ledger::ledger::{self, Ramp};
use kontra_plan::Response;
use kontra_plan::modulation::{Age, BlendKeys, lfo};
use kontra_time::SampleTime;

use kontra_behaviour::Behaviour;
pub use kontra_effects::processors::{Dsp, Responses};
use kontra_effects::processors::{DspUnit, processor};

pub struct Rack {
    /// The plan's slots as scripts have changed them.
    pub slots: Box<[Option<ir::Effect>]>,
    dsp: Box<[Dsp]>,
    /// Routes moving the slots ([`ir::Bus::mods`]), the blends they read,
    /// and each route's amount for this span.
    mods: Box<[ir::ModRoute]>,
    blends: Box<[ir::Blend]>,
    blend_keys: BlendKeys,
    /// The oscillators `Source::Lfo` reads, free-running.
    lfos: Box<[ir::Lfo]>,
    /// Per oscillator, the time it is read at this span's start (a synced
    /// one's accumulated cycles over its rate, so a tempo change moves its
    /// rate, not its phase), the cycles a synced one has run, and when the
    /// rack last followed.
    lfo_t: Box<[f32]>,
    lfo_cycles: Box<[f64]>,
    /// Per oscillator, the places its synced rate moves along the note
    /// ladder this span (scratch).
    lfo_places: Box<[f32]>,
    last_seconds: f32,
    /// Per route, whether it reads an oscillator (a send's level then moves
    /// every frame: [`Self::send_scales`]).
    live: Box<[bool]>,
    amounts: Box<[f32]>,
    /// Each slot's levels, gliding where its settings move.
    levels: Box<[Levels]>,
    /// Per slot, frames its input and output have both been silent.
    quiet: Box<[usize]>,
    /// Per slot, last `(EffectKind, tempo.to_bits())` passed to `Processor::set`
    /// so unchanged spans skip redundant coefficient/delay recomputation.
    last_wet: Box<[Option<(ir::EffectKind, u32)>]>,
    /// Bitmasks for slots `0..64` tracking steady-state `(dry == 0.0, output == 1.0)`
    /// wet processors eligible for zero-copy in-place processing directly on `io`.
    wet_seen: u64,
    wet_unit: u64,
    /// Bitmask of slots `0..64` targeted by at least one `EffectParam` mod route.
    effect_mod_mask: u64,
    /// True if any `EffectParam` mod route targets a slot index `>= 64`.
    has_high_effect_mods: bool,
    /// Bitmask of sends `0..64` targeted by at least one live (LFO-driven) `BusSend` route.
    send_live_mask: u64,
    /// True if any live `BusSend` route targets a send index `>= 64`.
    has_high_send_live: bool,
    /// External/group-modulated sidechain bus gain multipliers (`scLevelB00..15`), default `1.0`.
    sc_bus_gains: [f32; 16],
    /// External/group-modulated program sidechain gain multiplier (`scLevelPGM`), default `1.0`.
    sc_pgm_gain: f32,
    rate: u32,
    /// Deterministic stagger index applied to partitioned-FFT convolvers.
    phase_stagger: usize,
    /// Optional dedicated secondary DSP lane for direct `$OUTPUT_TYPE_AUX_OUT`
    /// aux stems so main send taps and aux stems never double-process shared state.
    pub aux: Option<Box<Rack>>,
}

/// Zero-alloc audio-thread push of one group's insert slots + live GR telemetry
/// from its owning wet chain rack (if any) into `frame`.
pub fn push_group_edit_slots(
    frame: &mut kontra_plan::edit::EditFrame,
    group_idx: usize,
    inserts: &[Option<ir::Effect>],
    chain: Option<&crate::chain::Chain>,
    units: &[crate::voice_rack::Unit],
) {
    let group_rack = chain.and_then(|c| {
        c.group
            .as_ref()
            .filter(|(owner, _)| *owner == group_idx)
            .map(|(_, r)| r)
    });
    // The chain index is already resolved by the engine. Read only this group's
    // eight editable slots, including filters shared with other groups.
    if let Some(group) = frame.groups.get_mut(group_idx) {
        for unit in units.iter().take_while(|u| u.insert < 8) {
            group.voice_inserts |= 1 << unit.insert;
        }
        if let Some(chain) = chain {
            for (slot, _) in chain.sections.iter().take_while(|(slot, _)| *slot < 8) {
                group.sum_inserts |= 1 << *slot;
            }
        }
        if let Some(rack) = group_rack {
            for (slot, effect) in rack.slots.iter().take(8).enumerate() {
                if effect.is_some() {
                    group.sum_inserts |= 1 << slot;
                }
            }
        }
    }
    for (s, e) in inserts.iter().enumerate().take(8) {
        let (gr, bands, has_bands) =
            group_rack.map_or((0.0, [0.0; 3], false), |r| r.slot_gain_reduction(s));
        kontra_plan::edit::push_effect_slot_metered(
            frame,
            ir::RackAt::Group(group_idx as u32),
            s as u8,
            e.as_ref(),
            gr,
            bands,
            has_bands,
        );
    }
}

/// Whether `source` reads an oscillator, directly or in its blend.
fn reads_lfo(source: ir::Source, blends: &[ir::Blend]) -> bool {
    let is = |t: &ir::Transfer| matches!(t.source, ir::Source::Lfo(_));
    match source {
        ir::Source::Lfo(_) => true,
        ir::Source::Blend(n) => blends.get(usize::from(n)).is_some_and(|b| {
            b.terms
                .iter()
                .any(|t| is(&t.input) || t.factors.iter().any(|f| is(&f.input)))
        }),
        _ => false,
    }
}

fn effect_mod_mask(mods: &[ir::ModRoute]) -> (u64, bool) {
    let mut mask = 0u64;
    let mut high = false;
    for m in mods {
        if let ir::ModRoute {
            target: ir::ParamAddr::EffectParam { insert, .. },
            ..
        } = *m
        {
            let idx = usize::from(insert);
            if idx < 64 {
                mask |= 1u64 << idx;
            } else {
                high = true;
            }
        }
    }
    (mask, high)
}

fn send_live_mask(mods: &[ir::ModRoute], live: &[bool]) -> (u64, bool) {
    let mut mask = 0u64;
    let mut high = false;
    for (m, &moves) in mods.iter().zip(live.iter()) {
        if moves
            && let ir::ModRoute {
                target: ir::ParamAddr::BusSend { send },
                ..
            } = *m
        {
            let idx = usize::from(send);
            if idx < 64 {
                mask |= 1u64 << idx;
            } else {
                high = true;
            }
        }
    }
    (mask, high)
}

/// The oscillators a rack's routes read, each at its own time plus `offset`.
#[derive(Clone, Copy)]
struct Clock<'a> {
    keys: &'a BlendKeys,
    lfos: &'a [ir::Lfo],
    t: &'a [f32],
    offset: f32,
}

/// The sources a rack's routes read: those no note owns.
pub struct Live<'a> {
    pub behaviour: &'a Behaviour,
    pub scripts: &'a [Option<(u16, Ramp)>],
    pub now: SampleTime,
    /// Seconds since the engine started, and the host tempo (free LFOs).
    pub seconds: f32,
    pub tempo: f32,
}

impl Live<'_> {
    /// Controllers and pitch bend come from the channel last played.
    fn read(&self, source: ir::Source, blends: &[ir::Blend], clock: Clock) -> Option<f32> {
        let (b, channel) = (self.behaviour, self.behaviour.channel);
        Some(match source {
            ir::Source::Controller(cc) => f32::from(b.cc(channel, cc)) / 127.0,
            ir::Source::ControllerFrom { cc, start } => {
                let arrived = b.cc_arrived(channel, cc);
                f32::from(if arrived { b.cc(channel, cc) } else { start }) / 127.0
            }
            ir::Source::PitchBend => b.bend(channel),
            ir::Source::Script(_) | ir::Source::ScriptBipolar(_) | ir::Source::Macro(_) => {
                source
                    .script_channel()
                    .and_then(|i| ledger::ramp_at(self.scripts, i, self.now))
                    .unwrap_or(0) as f32
                    / 1_000_000.0
            }
            ir::Source::Constant => 1.0,
            ir::Source::Lfo(n) => {
                let t = clock.t.get(usize::from(n)).copied().unwrap_or(self.seconds) + clock.offset;
                let age = Age {
                    held: t,
                    now: t,
                    ..Age::START
                };
                lfo(clock.lfos.get(usize::from(n))?, age, 0, self.tempo)
            }
            ir::Source::Blend(n) => BlendKeys::evaluate(Some(clock.keys), blends, n, |t, key| {
                self.through(t, clock, key)
            })?,
            _ => return None,
        })
    }

    /// `t`'s source through its table; a bipolar source spans a table as
    /// `(x + 1)/2`. No blend: no recursion.
    fn through(&self, t: &ir::Transfer, clock: Clock, key: Option<u64>) -> Option<f32> {
        if t.smooth_s > 0.0
            && let ir::Source::Lfo(n) = t.source
        {
            let i = usize::from(n);
            let l = clock.lfos.get(i)?;
            let base = clock.t.get(i).copied().unwrap_or(self.seconds);
            let at = base + clock.offset;
            let age = Age {
                held: at,
                now: at,
                ..Age::START
            };
            return kontra_plan::modulation::smoothed_shared(
                t,
                key,
                l,
                age,
                self.tempo,
                u32::MAX,
                || {
                    let hz = kontra_plan::modulation::hz(l, self.tempo);
                    t.smoothed(|back| {
                        // Preserve the original clock's rounding at discontinuities.
                        let past = base + (clock.offset - back);
                        let x = kontra_plan::modulation::lfo_at(l, past, past, 0, hz);
                        Some(t.apply((x + 1.0) / 2.0))
                    })
                },
            );
        }
        let x = self.read(t.source, &[], clock)?;
        // An LFO is always read on 0..=1; pitch bend only through a table.
        let bipolar = matches!(t.source, ir::Source::Lfo(_))
            || (matches!(t.source, ir::Source::PitchBend) && !t.table.is_empty());
        Some(t.apply(if bipolar { (x + 1.0) / 2.0 } else { x }))
    }
}

impl Rack {
    /// `impulses` are the plan's convolution responses. Not real-time.
    /// Zero-alloc audio-thread read of the live gain reduction (`<= 0.0 dB`) on `slot`.
    ///
    /// Returns `(gain_reduction_db, band_gr_db, has_band_gr)`. Non-dynamics slots
    /// and bypassed/empty slots return `(0.0, [0.0; 3], false)`.
    #[must_use]
    pub fn slot_gain_reduction(&self, slot: usize) -> (f32, [f32; 3], bool) {
        let bypassed = self
            .slots
            .get(slot)
            .and_then(Option::as_ref)
            .is_none_or(|e| e.bypass);
        if bypassed {
            return (0.0, [0.0; 3], false);
        }
        match self.dsp.get(slot) {
            Some(Dsp::Wet(DspUnit::Dynamics(d), _)) => (d.gain_reduction_db(), [0.0; 3], false),
            Some(Dsp::Wet(DspUnit::Strip(c, ..) | DspUnit::CompressorSum(c, ..), _)) => {
                (c.gain_reduction_db(), [0.0; 3], false)
            }
            Some(Dsp::Wet(DspUnit::Gate(g, _), _)) => (g.gain_reduction_db(), [0.0; 3], false),
            Some(Dsp::Wet(DspUnit::MultibandComp(m, _), _)) => {
                (m.gain_reduction_db(), m.band_gain_reduction_db(), true)
            }
            _ => (0.0, [0.0; 3], false),
        }
    }

    /// Zero-alloc audio-thread push of up to 8 slots + live GR telemetry into `frame`.
    pub fn push_edit_slots(&self, frame: &mut kontra_plan::edit::EditFrame, at: ir::RackAt) {
        for (s, e) in self.slots.iter().enumerate().take(8) {
            let (gr, bands, has_bands) = self.slot_gain_reduction(s);
            kontra_plan::edit::push_effect_slot_metered(
                frame,
                at,
                s as u8,
                e.as_ref(),
                gr,
                bands,
                has_bands,
            );
        }
    }

    /// Zero-alloc audio-thread push of one slot (`idx`) + live GR telemetry into `frame`.
    pub fn push_edit_slot(
        &self,
        frame: &mut kontra_plan::edit::EditFrame,
        at: ir::RackAt,
        slot: u8,
        idx: usize,
    ) {
        let (gr, bands, has_bands) = self.slot_gain_reduction(idx);
        let eff = self.slots.get(idx).and_then(Option::as_ref);
        kontra_plan::edit::push_effect_slot_metered(frame, at, slot, eff, gr, bands, has_bands);
    }

    pub fn new(slots: &[Option<ir::Effect>], rate: u32, impulses: &[Option<Response>]) -> Self {
        Self::routed(slots, rate, Responses(impulses, &[]), &[], &[])
    }

    /// As [`Self::new`], its slots moved by `mods` reading `blends`.
    pub fn routed(
        slots: &[Option<ir::Effect>],
        rate: u32,
        impulses: Responses<'_>,
        mods: &[ir::ModRoute],
        blends: &[ir::Blend],
    ) -> Self {
        let dsp = slots
            .iter()
            .map(|slot| processor(slot.as_ref(), rate, &impulses))
            .collect();
        let live: Box<[bool]> = mods
            .iter()
            .map(
                |m| matches!(m, ir::ModRoute { target: ir::ParamAddr::BusSend { .. }, source, .. } if reads_lfo(*source, blends)),
            )
            .collect();
        let (effect_mod_mask, has_high_effect_mods) = effect_mod_mask(mods);
        let (send_live_mask, has_high_send_live) = send_live_mask(mods, &live);
        Self {
            slots: slots.into(),
            dsp,
            mods: mods.into(),
            blends: blends.into(),
            blend_keys: BlendKeys::new(blends),
            lfos: Box::default(),
            lfo_t: Box::default(),
            lfo_cycles: Box::default(),
            lfo_places: Box::default(),
            last_seconds: 0.0,
            live,
            amounts: vec![0.0; mods.len()].into(),
            levels: vec![Levels::new(rate); slots.len()].into(),
            // A new processor holds nothing: it sleeps until its first sound,
            // instead of convolving silence for a whole response first.
            quiet: vec![usize::MAX; slots.len()].into(),
            last_wet: vec![None; slots.len()].into(),
            wet_seen: 0,
            wet_unit: 0,
            effect_mod_mask,
            has_high_effect_mods,
            send_live_mask,
            has_high_send_live,
            sc_bus_gains: [1.0; 16],
            sc_pgm_gain: 1.0,
            rate,
            phase_stagger: 0,
            aux: None,
        }
    }

    /// A rack with no slots that only reads `blends` and `lfos`: [`Self::follow`]
    /// then [`Self::read`] give a route's value at control rate.
    pub fn reader(blends: &[ir::Blend], lfos: &[ir::Lfo], rate: u32) -> Self {
        Self::routed(&[], rate, Responses(&[], &[]), &[], blends).with_lfos(lfos)
    }

    /// `source` as of the last [`Self::follow`].
    pub fn read(&self, live: &Live, source: ir::Source) -> Option<f32> {
        live.read(source, &self.blends, self.clock(0.0))
    }

    /// Sets the oscillators its routes read ([`ir::Bus::lfos`]).
    #[must_use]
    pub fn with_lfos(mut self, lfos: &[ir::Lfo]) -> Self {
        self.lfos = lfos.into();
        self.lfo_t = vec![0.0; lfos.len()].into();
        self.lfo_cycles = vec![0.0; lfos.len()].into();
        self.lfo_places = vec![0.0; lfos.len()].into();
        self
    }

    /// Staggers partitioned-FFT block boundaries across parallel racks/buses.
    pub fn set_phase_stagger(&mut self, base: usize) {
        self.phase_stagger = base;
        for (idx, dsp) in self.dsp.iter_mut().enumerate() {
            dsp.set_phase_stagger(base.wrapping_mul(3).wrapping_add(idx));
        }
        if let Some(aux) = self.aux.as_deref_mut() {
            aux.set_phase_stagger(base.wrapping_add(17));
        }
    }

    /// True if any unbypassed slot taps audio into instrument send buses.
    #[must_use]
    #[inline]
    pub fn has_sends(&self) -> bool {
        self.slots.iter().any(|s| {
            s.as_ref()
                .is_some_and(|e| !e.bypass && matches!(e.kind, ir::EffectKind::Sends(_)))
        })
    }

    /// True if any unbypassed dynamics slot keys off an external bus sidechain.
    #[must_use]
    #[inline]
    pub fn has_external_sidechain(&self) -> bool {
        self.slots.iter().any(|s| {
            s.as_ref().is_some_and(|e| {
                !e.bypass
                    && matches!(
                        e.kind,
                        ir::EffectKind::Compressor(c) if c.sidechain_bus.is_some()
                    )
                    || !e.bypass
                        && matches!(
                            e.kind,
                            ir::EffectKind::Gate(g) if g.sidechain_bus.is_some()
                        )
                    || !e.bypass
                        && matches!(
                            e.kind,
                            ir::EffectKind::MultibandComp(m) if m.sidechain_bus.is_some()
                        )
                    || !e.bypass
                        && matches!(
                            e.kind,
                            ir::EffectKind::Transient(t) if t.sidechain_bus.is_some()
                        )
            })
        })
    }

    /// Rebuilds its processors from its slots and routes. Not real-time.
    pub fn rebuild(&mut self, rate: u32, impulses: Responses<'_>) {
        let (mods, blends, lfos) = (
            std::mem::take(&mut self.mods),
            std::mem::take(&mut self.blends),
            std::mem::take(&mut self.lfos),
        );
        let stagger = self.phase_stagger;
        let had_aux = self.aux.is_some();
        *self = Self::routed(&self.slots, rate, impulses, &mods, &blends).with_lfos(&lfos);
        if stagger != 0 {
            self.set_phase_stagger(stagger);
        }
        if had_aux {
            self.ensure_aux_lane(rate, impulses);
        }
    }

    /// Builds or rebuilds a dedicated secondary DSP lane with identical slot
    /// descriptors for direct `$OUTPUT_TYPE_AUX_OUT` aux stems so main send taps
    /// and aux stems never double-process shared DSP state. Not real-time.
    pub fn ensure_aux_lane(&mut self, rate: u32, impulses: Responses<'_>) {
        let mut aux = Self::routed(&self.slots, rate, impulses, &self.mods, &self.blends)
            .with_lfos(&self.lfos);
        aux.set_phase_stagger(self.phase_stagger.wrapping_add(17));
        self.aux = Some(Box::new(aux));
    }

    /// Puts `effect` and its processor in slot `n`; the old pair comes back.
    pub fn install(
        &mut self,
        n: usize,
        effect: Option<ir::Effect>,
        mut dsp: Dsp,
    ) -> Result<(Option<ir::Effect>, Dsp), Dsp> {
        let (Some(slot), Some(old)) = (self.slots.get_mut(n), self.dsp.get_mut(n)) else {
            return Err(dsp);
        };
        dsp.set_phase_stagger(self.phase_stagger.wrapping_mul(3).wrapping_add(n));
        if let Some(cached) = self.last_wet.get_mut(n) {
            *cached = None;
        }
        if n < 64 {
            let bit = 1u64 << n;
            self.wet_seen &= !bit;
            self.wet_unit &= !bit;
        }
        Ok((std::mem::replace(slot, effect), std::mem::replace(old, dsp)))
    }

    /// Mirrors this rack's descriptor slots onto its secondary `aux` DSP lane
    /// (zero allocations; `ir::Effect` is stack-only) so KSP `set_engine_par`
    /// and live edits apply identically to `$OUTPUT_TYPE_AUX_OUT` stems.
    pub fn sync_aux_slots(&mut self) {
        if let Some(aux) = self.aux.as_deref_mut() {
            for (dst, src) in aux.slots.iter_mut().zip(self.slots.iter()) {
                *dst = src.clone();
            }
        }
    }

    /// Reads its routes' sources for the next span.
    pub fn follow(&mut self, live: &Live) {
        if self.lfos.is_empty() && self.mods.is_empty() {
            self.last_seconds = live.seconds;
            return;
        }
        let dt = f64::from((live.seconds - self.last_seconds).max(0.0));
        self.last_seconds = live.seconds;
        if !self.lfos.is_empty() {
            // Places each synced LFO's rate is moved along the note ladder.
            let mut places = std::mem::take(&mut self.lfo_places);
            places.fill(0.0);
            for m in &self.mods {
                if let ir::ModRoute {
                    target:
                        ir::ParamAddr::LfoParam {
                            param: ir::LfoParam::Division,
                            lfo,
                        },
                    source,
                    depth,
                    ..
                } = *m
                    && let Some(p) = places.get_mut(usize::from(lfo))
                {
                    let clock = Clock {
                        keys: &self.blend_keys,
                        lfos: &self.lfos,
                        t: &self.lfo_t,
                        offset: 0.0,
                    };
                    *p += live.read(source, &self.blends, clock).unwrap_or(0.0) * depth * 29.0;
                }
            }
            for (((l, cycles), t), p) in self
                .lfos
                .iter()
                .zip(self.lfo_cycles.iter_mut())
                .zip(self.lfo_t.iter_mut())
                .zip(places.iter().copied())
            {
                let moved = match l.rate {
                    ir::Rate::Beats(b) if p != 0.0 => ir::Lfo {
                        rate: ir::Rate::Beats(ir::ladder_beats(b, p)),
                        ..*l
                    },
                    _ => *l,
                };
                let hz = kontra_plan::modulation::hz(&moved, live.tempo);
                let nominal = kontra_plan::modulation::hz(l, live.tempo);
                *t = match l.rate {
                    ir::Rate::Hz(_) => live.seconds,
                    _ => {
                        *cycles += f64::from(hz) * dt;
                        (*cycles / f64::from(nominal.max(1e-6))) as f32
                    }
                };
            }
            self.lfo_places = places;
        }
        if self.mods.is_empty() {
            return;
        }
        let clock = Clock {
            keys: &self.blend_keys,
            lfos: &self.lfos,
            t: &self.lfo_t,
            offset: 0.0,
        };
        // Adjacent routes on the same bus frequently share an identical source
        // (e.g. four sends reading Blend(0)); reuse the just-evaluated value.
        let mut last_read: Option<(ir::Source, Option<f32>)> = None;
        let mut read_cached = |source: ir::Source| -> Option<f32> {
            if let Some((prev, val)) = last_read
                && prev == source
            {
                return val;
            }
            let val = live.read(source, &self.blends, clock);
            last_read = Some((source, val));
            val
        };
        for (m, amount) in self.mods.iter().zip(self.amounts.iter_mut()) {
            *amount = match *m {
                ir::ModRoute {
                    target: ir::ParamAddr::EffectParam { .. },
                    source,
                    depth,
                    ..
                } => read_cached(source).unwrap_or(0.0) * depth,
                ir::ModRoute {
                    target: ir::ParamAddr::BusSend { .. },
                    source,
                    ..
                } => read_cached(source).unwrap_or(1.0),
                ir::ModRoute {
                    target: ir::ParamAddr::SidechainLevel { .. },
                    source,
                    depth,
                    law,
                    ..
                } => {
                    let mut x = read_cached(source).unwrap_or(0.0);
                    if law == ir::RouteLaw::Unipolar && source.is_bipolar() {
                        x = (x + 1.0) * 0.5;
                    }
                    (1.0 + x * depth).clamp(0.0, 4.0)
                }
                _ => continue,
            };
        }
    }

    /// Updates externally computed sidechain gain overrides (e.g. from group-level
    /// `ParamAddr::SidechainLevel` routes targeting `scLevelB00..15` or `scLevelPGM`).
    pub fn set_sidechain_gains(&mut self, bus_gains: [f32; 16], pgm_gain: f32) {
        self.sc_bus_gains = bus_gains;
        self.sc_pgm_gain = pgm_gain;
    }

    /// Effective sidechain input gain multiplier for `bus` (`Some(0..16)`) or program (`None`).
    #[must_use]
    pub fn sidechain_scale(&self, bus: Option<u8>) -> f32 {
        let mut scale = match bus {
            Some(b) => self
                .sc_bus_gains
                .get(usize::from(b))
                .copied()
                .unwrap_or(1.0),
            None => self.sc_pgm_gain,
        };
        for (m, &amt) in self.mods.iter().zip(self.amounts.iter()) {
            if let ir::ParamAddr::SidechainLevel { bus: target_bus } = m.target
                && target_bus == bus
            {
                scale *= amt;
            }
        }
        scale.clamp(0.0, 8.0)
    }

    fn clock(&self, offset: f32) -> Clock<'_> {
        Clock {
            keys: &self.blend_keys,
            lfos: &self.lfos,
            t: &self.lfo_t,
            offset,
        }
    }

    /// Whether send `n`'s level reads an oscillator, so it moves within a span.
    #[inline]
    pub fn send_moves(&self, n: usize) -> bool {
        if n < 64 {
            (self.send_live_mask & (1u64 << n)) != 0
        } else {
            self.has_high_send_live
                && self.mods.iter().zip(self.live.iter()).any(|(m, &l)| {
                    l && matches!(m, ir::ModRoute { target: ir::ParamAddr::BusSend { send }, .. } if usize::from(*send) == n)
                })
        }
    }

    /// Maximum safe linear-interpolation stride (in samples, `1..=len`) for one
    /// transfer reading an LFO over `[0, len * step]` so linear interpolation
    /// stays within `< 1e-4` of sample-by-sample evaluation and never blurs a
    /// waveform discontinuity or stepped table edge.
    fn transfer_interp_stride(
        &self,
        t: &ir::Transfer,
        live: &Live,
        step: f32,
        len: usize,
    ) -> usize {
        let ir::Source::Lfo(idx) = t.source else {
            return len;
        };
        let Some(l) = self.lfos.get(usize::from(idx)) else {
            return len;
        };
        if step <= 0.0 || len <= 1 {
            return len;
        }
        let dt = len as f32 * step;
        // One-pole smoothed LFO: curvature bounded by 1 / smooth_s^2, so
        // linear interpolation error over sub_dt is <= (sub_dt / smooth_s)^2 / 8.
        // Keeping sub_dt <= 0.028 * smooth_s guarantees error < 1e-4.
        if t.smooth_s > 0.0 {
            let max_sub_dt = 0.028 * t.smooth_s;
            if dt <= max_sub_dt {
                return len;
            }
            return ((max_sub_dt / step).floor() as usize).clamp(1, len);
        }
        if t.stepped {
            return 1;
        }
        let hz = kontra_plan::modulation::hz(l, live.tempo);
        if hz <= 0.0 {
            return len;
        }
        let t0 = self
            .lfo_t
            .get(usize::from(idx))
            .copied()
            .unwrap_or(live.seconds);
        let t1 = t0 + dt;
        // Include a small cycle guard band so `f32` rounding of `t0 + k * step`
        // can never cross a discontinuous edge that `[c0, c1]` missed.
        const EDGE_EPS: f64 = 1e-5;
        let c0 = f64::from(l.phase) + f64::from(hz) * f64::from(t0);
        let c1 = f64::from(l.phase) + f64::from(hz) * f64::from(t1);
        let c_lo = c0 - EDGE_EPS;
        let c_hi = c1 + EDGE_EPS;
        // Check if a sharp fade-in endpoint falls inside the span.
        if l.fade_ms > 0.0 {
            let fade_s = l.fade_ms * 1e-3;
            if t0 < fade_s {
                let max_sub_dt = 0.025 * fade_s;
                if dt > max_sub_dt {
                    return ((max_sub_dt / step).floor() as usize).clamp(1, len);
                }
            }
        }
        let stride_for = |max_sub_dt: f32| {
            if dt <= max_sub_dt {
                len
            } else {
                ((max_sub_dt / step).floor() as usize).clamp(1, len)
            }
        };
        let table_linear_stride = || {
            if t.table.len() <= 2 || (c1 - c0) * (t.table.len() - 1) as f64 <= 1.0 {
                len
            } else {
                1
            }
        };
        match l.wave {
            // Sine: error <= (2*pi*hz*sub_dt)^2 / 8 < 1e-4; SmoothRandom: |f''| <= 11.55,
            // error <= 1.45*(hz*sub_dt)^2 < 3e-5 when hz*sub_dt <= 0.0045.
            ir::Wave::Sine | ir::Wave::SmoothRandom => stride_for(0.0045 / hz),
            ir::Wave::Triangle => {
                if (2.0 * c_lo + 0.5).floor() == (2.0 * c_hi + 0.5).floor() {
                    table_linear_stride()
                } else {
                    1
                }
            }
            ir::Wave::Saw | ir::Wave::Ramp => {
                if c_lo.floor() == c_hi.floor() {
                    table_linear_stride()
                } else {
                    1
                }
            }
            ir::Wave::Square { width } => {
                let w = f64::from(width);
                if c_lo.floor() == c_hi.floor() && (c_lo - w).floor() == (c_hi - w).floor() {
                    len
                } else {
                    1
                }
            }
            ir::Wave::Random => {
                if (2.0 * c_lo).floor() == (2.0 * c_hi).floor() {
                    len
                } else {
                    1
                }
            }
            ir::Wave::Chaos { .. } => len,
            ir::Wave::Multi { .. } => 1,
            ir::Wave::Curve(ref curve) => {
                if c_lo.floor() != c_hi.floor() {
                    return 1;
                }
                let knots = curve.as_slice();
                let (Some(first), Some(last)) = (knots.first(), knots.last()) else {
                    return len;
                };
                if knots.len() < 2 {
                    return len;
                }
                let (p0, p1) = (c_lo.rem_euclid(1.0) as f32, c_hi.rem_euclid(1.0) as f32);
                if p0 > p1 || (p0 < first.x && p1 >= first.x) || (p0 <= last.x && p1 > last.x) {
                    return 1;
                }
                let seg0 = curve.segment_at(p0);
                if seg0 != curve.segment_at(p1) {
                    return 1;
                }
                match knots.get(seg0).map(|k| k.mode) {
                    Some(ir::MsegMode::Hold | ir::MsegMode::Step) => len,
                    Some(ir::MsegMode::Linear) => table_linear_stride(),
                    Some(ir::MsegMode::Smooth | ir::MsegMode::SCurve) | None => 1,
                }
            }
        }
    }

    fn send_interp_stride(&self, live: &Live, n: usize, step: f32, len: usize) -> usize {
        let mut stride = len;
        for (m, &moves) in self.mods.iter().zip(self.live.iter()) {
            if !moves {
                continue;
            }
            let ir::ModRoute {
                target: ir::ParamAddr::BusSend { send },
                source,
                ..
            } = *m
            else {
                continue;
            };
            if usize::from(send) != n {
                continue;
            }
            match source {
                ir::Source::Lfo(_) => {
                    let bare = ir::Transfer {
                        source,
                        table: Vec::new(),
                        smooth_s: 0.0,
                        stepped: false,
                    };
                    stride = stride.min(self.transfer_interp_stride(&bare, live, step, len));
                }
                ir::Source::Blend(b_idx) => {
                    if let Some(b) = self.blends.get(usize::from(b_idx)) {
                        for term in &b.terms {
                            stride = stride.min(self.transfer_interp_stride(
                                &term.input,
                                live,
                                step,
                                len,
                            ));
                            for factor in &term.factors {
                                stride = stride.min(self.transfer_interp_stride(
                                    &factor.input,
                                    live,
                                    step,
                                    len,
                                ));
                            }
                            if stride <= 1 {
                                return 1;
                            }
                        }
                    }
                }
                _ => {}
            }
            if stride <= 1 {
                return 1;
            }
        }
        stride
    }

    /// Evaluates the product of all live (LFO-driven) routes targeting send `n`
    /// at `offset` seconds past the span start.
    #[inline]
    fn eval_live_send(&self, live: &Live, n: usize, offset: f32) -> f32 {
        let clock = self.clock(offset);
        let mut prod = 1.0f32;
        for (m, &moves) in self.mods.iter().zip(self.live.iter()) {
            if !moves {
                continue;
            }
            if let ir::ModRoute {
                target: ir::ParamAddr::BusSend { send },
                source,
                ..
            } = *m
                && usize::from(send) == n
            {
                prod *= live.read(source, &self.blends, clock).unwrap_or(1.0);
            }
        }
        prod
    }

    /// Send `n`'s scale at each frame of the span `live` was followed for,
    /// `step` seconds apart, so it does not depend on where blocks split.
    pub fn send_scales(&self, live: &Live, n: usize, step: f32, out: &mut [f32]) {
        let len = out.len();
        if len == 0 {
            return;
        }
        let mut static_scale = 1.0f32;
        let mut has_live = false;
        for ((m, &moves), &held) in self
            .mods
            .iter()
            .zip(self.live.iter())
            .zip(self.amounts.iter())
        {
            if let ir::ModRoute {
                target: ir::ParamAddr::BusSend { send },
                ..
            } = *m
                && usize::from(send) == n
            {
                if moves {
                    has_live = true;
                } else {
                    static_scale *= held;
                }
            }
        }
        if !has_live {
            out.fill(static_scale);
            return;
        }
        if len == 1 {
            if let Some(first) = out.first_mut() {
                *first = static_scale * self.eval_live_send(live, n, 0.0);
            }
            return;
        }

        let stride = self.send_interp_stride(live, n, step, len);
        if stride >= len {
            // Smooth across the whole span: evaluate at [0, len * step] and
            // linearly interpolate. Evaluating the right endpoint at `len * step`
            // connects seamlessly to the next span and reuses the shared cache.
            let s0 = static_scale * self.eval_live_send(live, n, 0.0);
            let s_end = static_scale * self.eval_live_send(live, n, len as f32 * step);
            let ds = (s_end - s0) / len as f32;
            for (k, o) in out.iter_mut().enumerate() {
                *o = (k as f32).mul_add(ds, s0);
            }
            return;
        }
        if stride > 1 {
            let mut start = 0usize;
            let mut s_start = static_scale * self.eval_live_send(live, n, 0.0);
            while start < len {
                let end = (start + stride).min(len);
                let count = end - start;
                let s_end = static_scale * self.eval_live_send(live, n, end as f32 * step);
                let ds = (s_end - s_start) / count as f32;
                if let Some(seg) = out.get_mut(start..end) {
                    for (k, o) in seg.iter_mut().enumerate() {
                        *o = (k as f32).mul_add(ds, s_start);
                    }
                }
                s_start = s_end;
                start = end;
            }
            return;
        }

        // Discontinuous edge or stepped table within this span: exact per-sample.
        for (k, o) in out.iter_mut().enumerate() {
            *o = static_scale * self.eval_live_send(live, n, k as f32 * step);
        }
    }

    /// Effect configurations with this rack's last applied route amounts.
    pub fn inspect_slots(&self) -> Vec<Option<ir::Effect>> {
        self.slots
            .iter()
            .cloned()
            .enumerate()
            .map(|(n, slot)| {
                let mut effect = slot?;
                for (m, &amount) in self.mods.iter().zip(self.amounts.iter()) {
                    if let ir::ModRoute {
                        target: ir::ParamAddr::EffectParam { insert, param },
                        ..
                    } = *m
                        && usize::from(insert) == n
                    {
                        param.add_to(&mut effect, amount);
                    }
                }
                Some(effect)
            })
            .collect()
    }

    /// Route values last applied to this rack, for offline inspection.
    pub fn route_amounts(&self) -> impl Iterator<Item = (ir::ModRoute, f32)> + '_ {
        self.mods.iter().copied().zip(self.amounts.iter().copied())
    }

    /// What its routes scale send `n`'s level by this span.
    pub fn send_scale(&self, n: usize) -> f32 {
        self.mods
            .iter()
            .zip(self.amounts.iter())
            .filter(|(m, _)| matches!(m, ir::ModRoute { target: ir::ParamAddr::BusSend { send }, .. } if usize::from(*send) == n))
            .map(|(_, a)| a)
            .product()
    }

    /// Processes `io`; a send slot adds it to `taps` (one buffer per send slot).
    pub fn process(&mut self, io: &mut [[f32; 2]], taps: &mut [Box<[[f32; 2]]>], tempo: f32) {
        self.process_with_sidechain(io, None, taps, tempo);
    }

    /// Processes an arbitrary-length stereo buffer in [`MAX_SPAN`] chunks with no send taps.
    pub fn process_chunked(&mut self, io: &mut [[f32; 2]], tempo: f32) {
        for chunk in io.chunks_mut(MAX_SPAN as usize) {
            self.process(chunk, &mut [], tempo);
        }
    }

    /// Toggles bypass on `slot` in place (RT-safe, zero allocation).
    pub fn set_slot_bypass(&mut self, slot: usize, bypassed: bool) -> bool {
        let Some(Some(effect)) = self.slots.get_mut(slot) else {
            return false;
        };
        effect.bypass = bypassed;
        true
    }

    /// Applies a normalized parameter value (`0..=1`) to `slot` in place (RT-safe, zero allocation).
    pub fn set_slot_param(&mut self, slot: usize, param: u16, norm: f32) -> bool {
        let Some(Some(effect)) = self.slots.get_mut(slot) else {
            return false;
        };
        kontra_plan::edit::apply_effect_param_norm(effect, param, norm).is_some()
    }

    /// Bitmask of non-empty, non-bypassed slots in `0..64`.
    #[inline]
    fn active_mask_low(&self) -> u64 {
        let mut mask = 0u64;
        for (n, slot) in self.slots.iter().take(64).enumerate() {
            if slot.as_ref().is_some_and(|e| !e.bypass) {
                mask |= 1u64 << n;
            }
        }
        mask
    }

    #[inline]
    fn slot_has_mod(&self, n: usize) -> bool {
        if n < 64 {
            (self.effect_mod_mask & (1u64 << n)) != 0
        } else {
            self.has_high_effect_mods
        }
    }

    /// Silence frames required before a wet processor may sleep, honoring
    /// explicit processor memory or safe reverb predelay + tail margin.
    #[inline]
    fn slot_sleep_frames_at(rate: u32, kind: &ir::EffectKind, memory: Option<usize>) -> usize {
        if let Some(m) = memory {
            return m;
        }
        let tail = (rate as usize / 2).max(1);
        match kind {
            ir::EffectKind::Reverb(r) if r.predelay_ms > 0.0 => {
                let pre = ((r.predelay_ms / 1000.0) * rate as f32).ceil() as usize;
                tail.max(pre.saturating_add(4096))
            }
            _ => tail,
        }
    }

    #[inline]
    fn slot_sleep_frames(&self, kind: &ir::EffectKind, memory: Option<usize>) -> usize {
        Self::slot_sleep_frames_at(self.rate, kind, memory)
    }

    /// Returns `true` when every active (non-bypassed) slot is currently silent
    /// and its FX tail has decayed below -140 dBFS.
    #[inline]
    pub fn is_asleep(&self) -> bool {
        for ((slot, dsp), &quiet) in self
            .slots
            .iter()
            .zip(self.dsp.iter())
            .zip(self.quiet.iter())
        {
            let Some(e) = slot.as_ref().filter(|e| !e.bypass) else {
                continue;
            };
            let slot_asleep = match dsp {
                Dsp::Eq(f) => f.iter().all(filters::Stage::is_silent),
                Dsp::Filter(svf) => svf.is_silent(),
                Dsp::Bells(eq) => eq.is_silent(),
                Dsp::Wet(p, _) => quiet >= self.slot_sleep_frames(&e.kind, p.memory()),
                Dsp::None => true,
            };
            if !slot_asleep {
                return false;
            }
        }
        true
    }

    /// Advances LFO/modulation clocks and level smoothers for `len` silent frames
    /// on an asleep rack without touching any audio buffer.
    #[inline]
    pub fn tick_asleep(&mut self, len: usize) {
        if len == 0 || self.slots.is_empty() {
            return;
        }
        let slots = self
            .slots
            .iter()
            .zip(self.dsp.iter_mut())
            .zip(self.levels.iter_mut());
        for ((slot, dsp), levels) in slots {
            let Some(e) = slot.as_ref().filter(|e| !e.bypass) else {
                continue;
            };
            match dsp {
                Dsp::Wet(processor, wet) => {
                    let max_chunk = wet.len();
                    if max_chunk == 0 {
                        continue;
                    }
                    let mut rem = len;
                    while rem > 0 {
                        let n = rem.min(max_chunk);
                        if let Some(wet_chunk) = wet.get_mut(..n) {
                            processor.idle(wet_chunk);
                        }
                        levels.idle(e.dry, e.output, n);
                        rem -= n;
                    }
                }
                _ => {
                    levels.idle_matrix(effects::matrix(e), len);
                }
            }
        }
    }

    #[inline]
    fn slot_is_dynamics(&self, n: usize) -> bool {
        self.slots.get(n).and_then(Option::as_ref).is_some_and(|e| {
            matches!(
                e.kind,
                ir::EffectKind::Compressor(_)
                    | ir::EffectKind::Gate(_)
                    | ir::EffectKind::MultibandComp(_)
                    | ir::EffectKind::Transient(_)
            )
        })
    }

    #[inline]
    fn bus_sidechain_key<'a>(
        slots: &[Option<ir::Effect>],
        earlier_buses: &'a [crate::bus::BusState],
        n: usize,
        len: usize,
    ) -> Option<(u16, &'a [[f32; 2]])> {
        let e = slots.get(n).and_then(Option::as_ref)?;
        let bus = match &e.kind {
            ir::EffectKind::Compressor(c) => c.sidechain_bus?,
            ir::EffectKind::Gate(g) => g.sidechain_bus?,
            ir::EffectKind::MultibandComp(m) => m.sidechain_bus?,
            ir::EffectKind::Transient(t) => t.sidechain_bus?,
            _ => return None,
        };
        earlier_buses
            .get(usize::from(bus))?
            .mix
            .get(..len)
            .map(|m| (bus, m))
    }

    #[cold]
    #[allow(clippy::too_many_arguments)]
    fn process_slot_scaled_sc(
        &mut self,
        n: usize,
        io: &mut [[f32; 2]],
        src: Option<&[[f32; 2]]>,
        scale: f32,
        taps: &mut [Box<[[f32; 2]]>],
        tempo: f32,
        io_silent: bool,
        io_exact: bool,
        has_next: bool,
    ) -> (bool, bool) {
        let mut sc_buf = [[0.0f32; 2]; MAX_SPAN as usize];
        let sc_src = src.unwrap_or(io);
        let sc_len = sc_src.len().min(sc_buf.len());
        for (dst, &[l, r]) in sc_buf.iter_mut().take(sc_len).zip(sc_src.iter()) {
            *dst = [l * scale, r * scale];
        }
        self.process_slot(
            n,
            io,
            sc_buf.get(..sc_len),
            taps,
            tempo,
            io_silent,
            io_exact,
            has_next,
        )
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn run_slot_with_bus_sc(
        &mut self,
        n: usize,
        io: &mut [[f32; 2]],
        earlier_buses: &[crate::bus::BusState],
        pgm_scale: f32,
        pgm_scaled: bool,
        taps: &mut [Box<[[f32; 2]]>],
        tempo: f32,
        io_silent: bool,
        io_exact: bool,
        has_next: bool,
    ) -> (bool, bool) {
        if let Some((bus, key)) = Self::bus_sidechain_key(&self.slots, earlier_buses, n, io.len()) {
            let g = self.sidechain_scale(u8::try_from(bus).ok());
            if (g - 1.0).abs() > 1e-6 {
                return self.process_slot_scaled_sc(
                    n,
                    io,
                    Some(key),
                    g,
                    taps,
                    tempo,
                    io_silent,
                    io_exact,
                    has_next,
                );
            }
            return self.process_slot(n, io, Some(key), taps, tempo, io_silent, io_exact, has_next);
        }
        if pgm_scaled && self.slot_is_dynamics(n) {
            return self.process_slot_scaled_sc(
                n, io, None, pgm_scale, taps, tempo, io_silent, io_exact, has_next,
            );
        }
        self.process_slot(n, io, None, taps, tempo, io_silent, io_exact, has_next)
    }

    /// Fast-path accessor for a single-slot, unmodulated `Dsp::Bells` (`Eq`/`EqPass`)
    /// rack. Retunes in place (skipping unchanged bands) and returns `(eq, levels, matrix)`
    /// so callers can execute 8/4-wide SIMD EQ batches directly on stereo buffers.
    #[inline]
    pub fn single_bells_fast(
        &mut self,
    ) -> Option<(&mut filters::VoiceEq, &mut Levels, [[f32; 2]; 2])> {
        if self.slots.len() > 64 {
            return None;
        }
        let mask = self.active_mask_low();
        if mask.count_ones() != 1 {
            return None;
        }
        let n = mask.trailing_zeros() as usize;
        if self.slot_has_mod(n) {
            return None;
        }
        let e = self.slots.get(n)?.as_ref()?;
        let rate = self.rate;
        let mat = effects::matrix(e);
        let dsp = self.dsp.get_mut(n)?;
        let levels = self.levels.get_mut(n)?;
        match (dsp, &e.kind) {
            (Dsp::Bells(eq), ir::EffectKind::Eq(bells)) => {
                eq.retune(*bells, rate);
                Some((eq, levels, mat))
            }
            (
                Dsp::Bells(eq),
                ir::EffectKind::EqPass {
                    bands,
                    hp_hz,
                    lp_hz,
                },
            ) => {
                eq.retune_pass(*bands, *hp_hz, *lp_hz, rate);
                Some((eq, levels, mat))
            }
            _ => None,
        }
    }

    #[inline]
    fn for_each_active_slot(
        &mut self,
        low: bool,
        mut mask: u64,
        mut run: impl FnMut(&mut Self, usize, bool),
    ) {
        if low {
            while mask != 0 {
                let n = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                run(self, n, mask != 0);
            }
        } else {
            for n in 0..self.slots.len() {
                if self
                    .slots
                    .get(n)
                    .and_then(Option::as_ref)
                    .is_some_and(|e| !e.bypass)
                {
                    run(self, n, true);
                }
            }
        }
    }

    /// Processes `io` with per-slot external sidechain keys resolved against `earlier_buses`.
    pub(crate) fn process_with_sidechain_buses(
        &mut self,
        io: &mut [[f32; 2]],
        earlier_buses: &[crate::bus::BusState],
        taps: &mut [Box<[[f32; 2]]>],
        tempo: f32,
    ) {
        if io.is_empty() || self.slots.is_empty() {
            return;
        }
        let len = io.len();
        let low = self.slots.len() <= 64;
        let mask = if low { self.active_mask_low() } else { 0 };
        if low && mask == 0 {
            return;
        }
        let (pgm_scale, mut io_silent, mut io_exact) =
            (self.sidechain_scale(None), is_silent(io), true);
        let pgm_scaled = (pgm_scale - 1.0).abs() > 1e-6;
        if io_silent && self.is_asleep() {
            let mut sc_active = false;
            self.for_each_active_slot(low, mask, |this, n, _| {
                if !sc_active
                    && Self::bus_sidechain_key(&this.slots, earlier_buses, n, len)
                        .is_some_and(|(_, k)| !is_silent(k))
                {
                    sc_active = true;
                }
            });
            if !sc_active {
                self.tick_asleep(len);
                return;
            }
        }
        self.for_each_active_slot(low, mask, |this, n, has_next| {
            (io_silent, io_exact) = this.run_slot_with_bus_sc(
                n,
                io,
                earlier_buses,
                pgm_scale,
                pgm_scaled,
                taps,
                tempo,
                io_silent,
                io_exact,
                has_next,
            );
        });
    }

    /// Processes `io` with an optional external sidechain detector signal `sidechain`.
    pub fn process_with_sidechain(
        &mut self,
        io: &mut [[f32; 2]],
        sidechain: Option<&[[f32; 2]]>,
        taps: &mut [Box<[[f32; 2]]>],
        tempo: f32,
    ) {
        if io.is_empty() || self.slots.is_empty() {
            return;
        }
        let low = self.slots.len() <= 64;
        let mask = if low { self.active_mask_low() } else { 0 };
        if low && mask == 0 {
            return;
        }
        let (pgm_scale, mut io_silent, mut io_exact) =
            (self.sidechain_scale(None), is_silent(io), true);
        let scale_active = (pgm_scale - 1.0).abs() > 1e-6;
        if io_silent && sidechain.is_none_or(is_silent) && self.is_asleep() {
            self.tick_asleep(io.len());
            return;
        }
        self.for_each_active_slot(low, mask, |this, n, has_next| {
            (io_silent, io_exact) = if scale_active && this.slot_is_dynamics(n) {
                this.process_slot_scaled_sc(
                    n, io, sidechain, pgm_scale, taps, tempo, io_silent, io_exact, has_next,
                )
            } else {
                this.process_slot(n, io, sidechain, taps, tempo, io_silent, io_exact, has_next)
            };
        });
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn process_slot(
        &mut self,
        n: usize,
        io: &mut [[f32; 2]],
        sidechain: Option<&[[f32; 2]]>,
        taps: &mut [Box<[[f32; 2]]>],
        tempo: f32,
        mut io_silent: bool,
        io_exact: bool,
        has_next: bool,
    ) -> (bool, bool) {
        let Some(base) = self.slots.get(n).and_then(Option::as_ref) else {
            return (io_silent, io_exact);
        };
        let mut modulated = None;
        if self.slot_has_mod(n) {
            for (m, &amount) in self.mods.iter().zip(self.amounts.iter()) {
                if let ir::ModRoute {
                    target: ir::ParamAddr::EffectParam { insert, param },
                    ..
                } = *m
                    && usize::from(insert) == n
                {
                    param.add_to(modulated.get_or_insert_with(|| base.clone()), amount);
                }
            }
        }
        let e = modulated.as_ref().unwrap_or(base);
        let rate = self.rate;
        let (Some(dsp), Some(levels), Some(quiet)) = (
            self.dsp.get_mut(n),
            self.levels.get_mut(n),
            self.quiet.get_mut(n),
        ) else {
            return (io_silent, io_exact);
        };
        let mut out_exact = io_exact;
        let mut ran_linear = false;
        match (dsp, &e.kind) {
            (Dsp::Eq(f), kind) => {
                if io_silent && f.iter().all(filters::Stage::is_silent) {
                    levels.idle_matrix(effects::matrix(e), io.len());
                    return (true, true);
                }
                if let Some(cached) = self.last_wet.get_mut(n) {
                    if !cached.as_ref().is_some_and(|(prev, _)| prev == kind) {
                        for stage in f.iter_mut() {
                            filters::retune(stage, kind, rate);
                        }
                        *cached = Some((kind.clone(), 0));
                    }
                } else {
                    for stage in f.iter_mut() {
                        filters::retune(stage, kind, rate);
                    }
                }
                filters::run(f, io);
                ran_linear = true;
            }
            (Dsp::Filter(svf), ir::EffectKind::Filter(f)) => {
                if io_silent && svf.is_silent() {
                    levels.idle_matrix(effects::matrix(e), io.len());
                    return (true, true);
                }
                svf.retune(filters::shape(f), rate);
                svf.process(io);
                ran_linear = true;
            }
            // ponytail: retuned once a span; per-sample if a sweep zippers.
            (Dsp::Bells(eq), ir::EffectKind::Eq(bells)) => {
                if io_silent && eq.is_silent() {
                    levels.idle_matrix(effects::matrix(e), io.len());
                    return (true, true);
                }
                eq.retune(*bells, rate);
                eq.process(io);
                ran_linear = true;
            }
            (
                Dsp::Bells(eq),
                ir::EffectKind::EqPass {
                    bands,
                    hp_hz,
                    lp_hz,
                },
            ) => {
                if io_silent && eq.is_silent() {
                    levels.idle_matrix(effects::matrix(e), io.len());
                    return (true, true);
                }
                eq.retune_pass(*bands, *hp_hz, *lp_hz, rate);
                eq.process(io);
                ran_linear = true;
            }
            // The wet path from the input, then the dry level, then the wet at the output gain.
            (Dsp::Wet(processor, wet), kind) => {
                // Dirty-check `(kind, tempo)` before calling `processor.set` so
                // idle/steady spans skip redundant delay/filter coefficient updates.
                let tempo_bits = tempo.to_bits();
                if let Some(cached) = self.last_wet.get_mut(n) {
                    let unchanged = cached.as_ref().is_some_and(|(prev_kind, prev_tempo)| {
                        *prev_tempo == tempo_bits && prev_kind == kind
                    });
                    if !unchanged {
                        processor.set(kind, tempo);
                        *cached = Some((kind.clone(), tempo_bits));
                    }
                } else {
                    processor.set(kind, tempo);
                }
                let max_chunk = wet.len();
                if max_chunk == 0 {
                    return (io_silent, io_exact);
                }
                let sleep_after = Self::slot_sleep_frames_at(rate, kind, processor.memory());
                let bit = if n < 64 { 1u64 << n } else { 0 };
                let unit_levels = e.dry == 0.0 && e.output == 1.0;
                let can_in_place = bit != 0
                    && unit_levels
                    && ((self.wet_unit & bit) != 0 || (self.wet_seen & bit) == 0);
                if bit != 0 {
                    self.wet_seen |= bit;
                    if can_in_place {
                        self.wet_unit |= bit;
                    } else {
                        self.wet_unit &= !bit;
                    }
                }
                let mut all_out_silent = true;
                let mut offset = 0;
                while offset < io.len() {
                    let end = (offset + max_chunk).min(io.len());
                    let whole_span = offset == 0 && end == io.len();
                    let (Some(io_chunk), Some(wet_chunk)) =
                        (io.get_mut(offset..end), wet.get_mut(..end - offset))
                    else {
                        break;
                    };
                    let key_chunk = sidechain.and_then(|s| s.get(offset..end));
                    // Silence in (or an input it cannot hear) and nothing but
                    // silence stored for longer than it remembers: its state is
                    // silent, so its clocks move on alone.
                    let deaf = processor.deaf();
                    let chunk_silent = if io_silent {
                        true
                    } else if whole_span && io_exact {
                        false
                    } else {
                        is_silent(io_chunk)
                    };
                    let key_silent = key_chunk.is_none_or(is_silent);
                    let still = deaf || (chunk_silent && key_silent);
                    if still && *quiet >= sleep_after {
                        processor.idle(wet_chunk);
                        if deaf {
                            // The input still passes at the dry level.
                            wet_chunk.fill([0.0; 2]);
                            levels.mix(io_chunk, wet_chunk, e.dry, e.output);
                            if !chunk_silent {
                                all_out_silent = false;
                            }
                        } else {
                            levels.idle(e.dry, e.output, io_chunk.len());
                        }
                        offset = end;
                        continue;
                    }
                    let wet_silent = if can_in_place && !deaf {
                        levels.idle(0.0, 1.0, io_chunk.len());
                        if let Some(key) = key_chunk {
                            processor.process_sidechain(io_chunk, key);
                        } else {
                            processor.process(io_chunk);
                        }
                        let ws = is_silent(io_chunk);
                        if !ws {
                            all_out_silent = false;
                        }
                        ws
                    } else {
                        wet_chunk.copy_from_slice(io_chunk);
                        if let Some(key) = key_chunk {
                            processor.process_sidechain(wet_chunk, key);
                        } else {
                            processor.process(wet_chunk);
                        }
                        let ws = is_silent(wet_chunk);
                        if !(chunk_silent && ws) {
                            levels.mix(io_chunk, wet_chunk, e.dry, e.output);
                            all_out_silent = false;
                        } else {
                            levels.idle(e.dry, e.output, io_chunk.len());
                        }
                        ws
                    };
                    // Its state, not only what it let out: a closed filter or
                    // a zero output may hide a tail still ringing inside.
                    let settled = processor.written() < SILENT;
                    *quiet = if still && settled && wet_silent {
                        quiet.saturating_add(io_chunk.len())
                    } else {
                        0
                    };
                    offset = end;
                }
                return (all_out_silent, all_out_silent);
            }
            (_, ir::EffectKind::Sends(send_levels)) if !io_silent => {
                for (tap, &level) in taps.iter_mut().zip(send_levels) {
                    if level == 0.0 {
                        continue;
                    }
                    kontra_dsp::core::simd::mix_scaled_stereo(tap, io, level, level);
                }
            }
            _ => {}
        }
        if ran_linear {
            (io_silent, out_exact) = if has_next {
                (is_silent(io), true)
            } else {
                (false, false)
            };
        }
        if io_silent {
            levels.idle_matrix(effects::matrix(e), io.len());
        } else {
            levels.matrix(io, effects::matrix(e));
        }
        (io_silent, out_exact)
    }

    /// Whether any slot is active (a send slot with nothing in it returns nothing).
    #[inline]
    pub fn active(&self) -> bool {
        if self.slots.len() <= 64 {
            self.active_mask_low() != 0
        } else {
            self.slots.iter().flatten().any(|e| !e.bypass)
        }
    }
}

/// Below this a span counts as silent: -140 dBFS, so a skipped wet path
/// stays under -120 dB after a slot's output gain.
const SILENT: f32 = 1e-7;
const SILENT_BITS: u32 = SILENT.to_bits();

#[inline]
pub fn is_silent_stereo(io: &[[f32; 2]]) -> bool {
    is_silent(io)
}

#[inline]
fn is_silent(io: &[[f32; 2]]) -> bool {
    let (chunks, rem) = io.as_flattened().as_chunks::<8>();
    for c in chunks {
        let mut max_bits = 0u32;
        for &x in c {
            max_bits = max_bits.max(x.to_bits() & 0x7FFF_FFFF);
        }
        if max_bits >= SILENT_BITS {
            return false;
        }
    }
    rem.iter()
        .all(|&x| (x.to_bits() & 0x7FFF_FFFF) < SILENT_BITS)
}

#[cfg(test)]
mod tests {
    use super::{Rack, ir};

    const RATE: u32 = 48_000;
    const SPAN: usize = 256;

    /// A swept echo (an LFO on its head), wet only.
    fn chorus() -> ir::Effect {
        let diagonal = |g| [[g, 0.0], [0.0, g]];
        ir::Effect {
            kind: ir::EffectKind::Delay(ir::Delay {
                direct: 0.0,
                time: ir::DelayTime::Ms(15.0),
                depth_ms: 5.0,
                second_head: true,
                input: diagonal(1.0),
                feedback: diagonal(0.3),
                output: diagonal(1.0),
                damping_hz: 8_000.0,
                low_cut_hz: 0.0,
                steep_low_cut: false,
                body: std::borrow::Cow::Borrowed(&[]),
                triangle_s: None,
                shape: std::borrow::Cow::Borrowed(&[]),
                noise: [0.0; 2],
                high_shelf: None,
                spread_ms: 1.0,
                rate: ir::Rate::Hz(0.9),
                phase: 0.25,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }
    }

    /// A notch phaser at its swept, fed-back defaults (its input mixed in).
    fn notches() -> ir::Effect {
        ir::Effect {
            kind: ir::EffectKind::Notches(ir::Notches {
                stages: 6,
                hz: 622.0,
                octaves: 4.6,
                spread: 0.0,
                spread_swing: 1.0,
                spread_limit: 2.7,
                feedback: 0.5,
                loop_width: 8.0,
                loop_top: 0.1,
                rate: ir::Rate::Hz(0.9),
                rounding: 0.0,
                depth: 1.0,
                warp: 0.1,
                phase: 0.25,
                polarity: ir::Polarity::Normal,
                mix: 1.0,
                low_cut_hz: 5.0,
                internal_hz: 90_000.0,
            }),
            ..chorus()
        }
    }

    /// Seven swept voices fed back through a scatter, the last silent
    /// (heard through the loop), and a straight-through share.
    fn ensemble() -> ir::Effect {
        static VOICES: ir::EnsembleVoices = ir::EnsembleVoices {
            delay: [0.003, 0.003, 0.007, 0.007, 0.011, 0.011, 0.013],
            rate: [1.0, 1.0, 1.4, 1.4, 1.7, 1.7, 0.7],
            start: [0.0, 0.5, 0.0, 0.5, 0.0, 0.5, 0.0],
            bend: [0.2; 7],
            wobble_rate: [6.0; 7],
            wobble: [0.0, 0.0, 0.0, 0.0, 0.1, 0.1, 0.0],
            smooth_hz: [3000.0; 7],
            filter: [ir::Section {
                hz: 5_000.0,
                num: [1.0, 0.0, 0.0],
                den: [1.0, 1.414, 1.0],
            }; 7],
        };
        ir::Effect {
            kind: ir::EffectKind::Ensemble(ir::Ensemble {
                voices: ir::Shared::Borrowed(&VOICES),
                span: 1.0,
                hz: 0.25,
                sweep: 0.004,
                levels: [1.0, 1.0, 0.7, 0.7, 0.0, 0.0, 0.0],
                angles: [-0.1, 0.1, -0.1, 0.1, 0.0, 0.0, 0.0],
                scatter: [0.5, -0.2, -0.2, 0.3, -0.2, 0.3, 0.3],
                feedback: 0.5,
                polarity: ir::Polarity::Normal,
                input: 0.9,
                wet: 0.3,
                direct: 0.7,
                shelf: ir::Section {
                    hz: 30.0,
                    num: [0.5, 1.0, 1.0],
                    den: [1.0, 1.414, 1.0],
                },
            }),
            ..chorus()
        }
    }

    /// A comb bank half way into its scan: swept heads, the window moving,
    /// three voices fed back hard, wide, through zero off.
    fn comb_bank() -> ir::Effect {
        ir::Effect {
            kind: ir::EffectKind::CombBank(ir::CombBank {
                root_hz: 110.0,
                ratio: [1.0, 1.25, 1.5, 2.0],
                detune: [1.01, 0.99, 0.98, 1.02],
                lowest_hz: 50.0,
                feedback: 0.9,
                voices: 2.0,
                damping: 0.1,
                depth: 0.5,
                rate: ir::Rate::Hz(0.9),
                offset: 0.1,
                polarity: ir::Polarity::Normal,
                mode: ir::CombMode::Scan,
                scan_depth: 0.5,
                scan_shape: ir::ScanShape::SawUp,
                width: 0.5,
                mix: 0.7,
            }),
            ..chorus()
        }
    }

    /// A burst, seconds of silence, a burst: what the rack plays, span by
    /// span; `gate` false clears its silence count each span, so it never sleeps.
    fn play(rack: &mut Rack, gate: bool) -> Vec<[f32; 2]> {
        let burst = |n: usize| [((n * 7919 % 101) as f32 / 101.0) - 0.5; 2];
        let frames = 6 * RATE as usize;
        let mut out: Vec<[f32; 2]> = (0..frames)
            .map(|n| match n % (3 * RATE as usize) {
                k if k < 4_800 => burst(n),
                _ => [0.0; 2],
            })
            .collect();
        for span in out.chunks_mut(SPAN) {
            rack.process(span, &mut [], 120.0);
            if !gate {
                rack.quiet.fill(0);
            }
        }
        out
    }

    /// A new rack fed only silence never wakes its slots.
    #[test]
    fn a_new_slot_starts_asleep() {
        let mut rack = Rack::new(&[Some(chorus())], RATE, &[]);
        rack.process(&mut [[0.0; 2]; SPAN], &mut [], 120.0);
        assert_eq!(rack.quiet.first(), Some(&usize::MAX));
    }

    /// A wet slot whose input and output stay silent sleeps, its clocks
    /// moving on, and the next note plays within -120 dB of a rack that
    /// never slept.
    #[test]
    fn a_silent_slot_sleeps_and_wakes_in_step() {
        for effect in [chorus(), notches(), ensemble(), comb_bank()] {
            sleeps_and_wakes_in_step(effect);
        }
    }

    fn sleeps_and_wakes_in_step(effect: ir::Effect) {
        let make = || Rack::new(&[Some(effect.clone())], RATE, &[]);
        let (mut gated, mut always) = (make(), make());
        let a = play(&mut gated, true);
        let b = play(&mut always, false);
        // Asleep at the end: silent for longer than its ring, not counting on.
        let memory = match gated.dsp.first() {
            Some(super::Dsp::Wet(p, _)) => p.memory(),
            _ => None,
        };
        let quiet = gated.quiet.first().copied().unwrap_or(0);
        assert!(
            memory.is_some_and(|m| quiet >= m && quiet < 2 * m),
            "{quiet} of {memory:?}"
        );
        let worst = (a.iter().flatten().zip(b.iter().flatten()))
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        let loudest = b.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(
            loudest > 0.1 && worst < 1e-6 * loudest,
            "{worst} of {loudest}"
        );
    }

    /// A small line network (31 lines on an m-sequence, two units a side).
    fn law() -> &'static ir::ReverbNetwork {
        let mut sequence = [0u8; 31];
        let mut s = 1u8;
        for bit in &mut sequence {
            *bit = s & 1;
            s = (s >> 1) | ((s ^ (s >> 2)) & 1) << 4;
        }
        let pad = |pairs: &[(u8, f32)]| {
            std::array::from_fn(|i| pairs.get(i).copied().unwrap_or((0, 0.0)))
        };
        let tap = |a: u8| {
            std::array::from_fn(|i| (a + i as u8 * 3, if i % 2 == 0 { 0.4 } else { -0.4 }, 0.3))
        };
        Box::leak(Box::new(ir::ReverbNetwork {
            growth: std::array::from_fn(|i| 20.0 + i as f32 * 3.0),
            offset: std::array::from_fn(|i| 40.0 + i as f32 * 17.0),
            sequence,
            inputs: [
                pad(&[(0, 1.0), (2, -1.0), (4, 1.0)]),
                pad(&[(1, 1.0), (3, -1.0), (5, 1.0)]),
            ],
            inject_lead: 0,
            taps: [tap(6), tap(7)],
            units: [[29, 37, 41], [43, 47, 53], [59, 61, 67], [71, 73, 79]],
            unit_count: 2,
            unit_feedback: 0.9,
            hf: [0.5, 0.95, 0.27],
            level: [4.0, 0.5],
            shelf_hz: 200.0,
            rate: 44_100.0,
            max_rate: 48_000.0,
            glide_s: [0.05, 0.2],
        }))
    }

    fn wet(kind: ir::EffectKind) -> ir::Effect {
        ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }
    }

    /// A burst into `hidden` (a tail rings inside, none comes out), `quiet`
    /// seconds of silence, then `open` lets the tail out: one second of what
    /// the rack plays then. `gate` false: a rack that never sleeps.
    fn reveal(hidden: ir::Effect, open: ir::Effect, quiet: f32, gate: bool) -> Vec<[f32; 2]> {
        let mut rack = Rack::new(&[Some(hidden)], RATE, &[]);
        let span = |rack: &mut Rack, io: &mut [[f32; 2]]| {
            rack.process(io, &mut [], 120.0);
            if !gate {
                rack.quiet.fill(0);
            }
        };
        let burst: Vec<[f32; 2]> = (0..4_800)
            .map(|n| [((n * 7919 % 101) as f32 / 101.0) - 0.5; 2])
            .collect();
        for chunk in burst.chunks(SPAN) {
            span(&mut rack, &mut chunk.to_vec());
        }
        for _ in 0..(quiet * RATE as f32) as usize / SPAN {
            span(&mut rack, &mut [[0.0; 2]; SPAN]);
        }
        if let Some(slot) = rack.slots.first_mut() {
            *slot = Some(open);
        }
        let mut out = vec![[0.0; 2]; RATE as usize];
        out.chunks_mut(SPAN).for_each(|c| span(&mut rack, c));
        out
    }

    /// What a later setting lets out of a hidden tail sounds as if the
    /// slot never slept: sleeping asks whether its state is silent, not
    /// whether its output was.
    fn assert_revealed(hidden: ir::Effect, open: ir::Effect, quiet: f32) {
        let a = reveal(hidden.clone(), open.clone(), quiet, true);
        let b = reveal(hidden, open, quiet, false);
        let worst = (a.iter().flatten().zip(b.iter().flatten()))
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        let loudest = b.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(
            (1e-3..1.0).contains(&loudest) && worst < 1e-6 * loudest,
            "{worst} of {loudest}"
        );
    }

    #[test]
    fn a_tail_behind_a_closed_high_cut_rings_on_when_it_opens() {
        let reverb = |high_cut_hz| {
            wet(ir::EffectKind::Reverb(ir::Reverb {
                seconds: 8.0,
                size: 1.0,
                network: Some(ir::Network::Lines(ir::Shared::Borrowed(law()))),
                damping: 0.2,
                diffusion: 0.5,
                predelay_ms: 0.0,
                high_cut_hz,
                low_shelf_db: 0.0,
                stereo: 1.0,
                modulation_ms: 2.0,
                modulation_hz: 0.5,
            }))
        };
        // Past the network's memory (its predelay alone is a second).
        assert_revealed(reverb(0.0), reverb(12_000.0), 3.0);
    }

    #[test]
    fn echoes_behind_a_closed_output_ring_on_when_it_opens() {
        let echo = |out| {
            let mut e = chorus();
            if let ir::EffectKind::Delay(d) = &mut e.kind {
                (d.time, d.depth_ms, d.spread_ms) = (ir::DelayTime::Ms(100.0), 1.0, 0.0);
                d.second_head = false;
                (d.feedback, d.output) = ([[0.95, 0.0], [0.0, 0.95]], [[out, 0.0], [0.0, out]]);
            }
            e
        };
        assert_revealed(echo(0.0), echo(1.0), 1.0);
    }

    #[test]
    fn infinite_tail_reverb_preserves_wet_tail_then_sleeps_and_wakes_cleanly() {
        // Hadamard/FDN reverb (`memory() == None`) with predelay + decay:
        // active tail must match ungated within -120 dB (never clipped early),
        // then transition to asleep once settled below -140 dBFS.
        let reverb = wet(ir::EffectKind::Reverb(ir::Reverb {
            seconds: 0.45,
            size: 0.8,
            network: None,
            damping: 0.4,
            diffusion: 0.7,
            predelay_ms: 40.0,
            high_cut_hz: 12_000.0,
            low_shelf_db: 0.0,
            stereo: 1.0,
            modulation_ms: 0.0,
            modulation_hz: 0.5,
        }));
        let mut gated = Rack::new(&[Some(reverb.clone())], RATE, &[]);
        let mut ungated = Rack::new(&[Some(reverb)], RATE, &[]);
        // Starts asleep on silence.
        assert!(gated.is_asleep());
        // Feed impulse burst, then 5 seconds of silence (long enough for 0.45s tail to decay below -140 dBFS + 0.5s margin),
        // then a second burst to verify clean wakeup.
        let total_frames = 6 * RATE as usize;
        let mut a = vec![[0.0f32; 2]; total_frames];
        for (i, frame) in a.iter_mut().enumerate().take(256) {
            let s = ((i * 7919 % 101) as f32 / 101.0) - 0.5;
            *frame = [s, s * 0.7];
        }
        for (i, frame) in a.iter_mut().enumerate().skip(5 * RATE as usize).take(256) {
            let s = ((i * 3571 % 97) as f32 / 97.0) - 0.5;
            *frame = [s, s];
        }
        let mut b = a.clone();
        let mut slept_midway = false;
        let mut active_tail_seen = false;
        for (idx, (sa, sb)) in a.chunks_mut(SPAN).zip(b.chunks_mut(SPAN)).enumerate() {
            gated.process(sa, &mut [], 120.0);
            ungated.process(sb, &mut [], 120.0);
            ungated.quiet.fill(0);
            if idx == (RATE as usize / 4) / SPAN {
                // At 250 ms after burst, wet tail must still be ringing and NOT asleep.
                let peak = sa.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
                assert!(peak > 1e-4, "reverb tail clipped early at 250ms: {peak}");
                assert!(
                    !gated.is_asleep(),
                    "reverb slept while tail was still audible"
                );
                active_tail_seen = true;
            }
            if idx == (5 * RATE as usize) / SPAN - 1 {
                slept_midway = gated.is_asleep();
            }
        }
        assert!(active_tail_seen);
        assert!(
            slept_midway,
            "memory()==None reverb failed to sleep after tail settled"
        );
        let worst = a
            .iter()
            .flatten()
            .zip(b.iter().flatten())
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        let loudest = b.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(
            loudest > 0.05 && worst < 1e-6 * loudest,
            "gated vs ungated reverb diff: worst={worst} loudest={loudest}"
        );
    }

    #[test]
    fn send_scales_matches_per_sample_oracle_smooth_and_discontinuous() {
        use super::{Behaviour, Live, Responses, SampleTime};

        // Multi-factor blend exercising smooth sines + smoothed 257-entry saw +
        // unsmoothed 257-entry saw (including wrap discontinuities) + CC factor.
        let tbl: Vec<f32> = (0..257)
            .map(|i| {
                let x = i as f32 / 256.0;
                0.2 + 0.8 * (x * std::f32::consts::PI).sin()
            })
            .collect();
        let lfos = vec![
            ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Beats(2.0 / 3.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Free,
            },
            ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Beats(1.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Free,
            },
            ir::Lfo {
                wave: ir::Wave::Saw,
                rate: ir::Rate::Beats(4.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Free,
            },
            ir::Lfo {
                wave: ir::Wave::Square { width: 0.5 },
                rate: ir::Rate::Hz(12.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Free,
            },
            ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(25.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Free,
            },
        ];
        let blends = vec![
            // Blend 0: smooth + saw + smoothed saw.
            ir::Blend {
                base: 0.0,
                terms: vec![ir::Term {
                    input: ir::Transfer {
                        source: ir::Source::Constant,
                        ..ir::Transfer::default()
                    },
                    amount: 1.0,
                    factors: vec![
                        ir::Factor {
                            input: ir::Transfer {
                                source: ir::Source::Controller(1),
                                ..ir::Transfer::default()
                            },
                            depth: 0.8,
                        },
                        ir::Factor {
                            input: ir::Transfer {
                                source: ir::Source::Lfo(0),
                                ..ir::Transfer::default()
                            },
                            depth: 0.5,
                        },
                        ir::Factor {
                            input: ir::Transfer {
                                source: ir::Source::Lfo(1),
                                ..ir::Transfer::default()
                            },
                            depth: 0.4,
                        },
                        ir::Factor {
                            input: ir::Transfer {
                                source: ir::Source::Lfo(2),
                                table: tbl.clone(),
                                smooth_s: 0.076_895_3,
                                stepped: false,
                            },
                            depth: 1.0,
                        },
                        ir::Factor {
                            input: ir::Transfer {
                                source: ir::Source::Lfo(2),
                                table: tbl,
                                smooth_s: 0.0,
                                stepped: false,
                            },
                            depth: 0.5,
                        },
                    ],
                }],
            },
            // Blend 1: discontinuous Square wave.
            ir::Blend {
                base: 0.5,
                terms: vec![ir::Term {
                    input: ir::Transfer {
                        source: ir::Source::Lfo(3),
                        ..ir::Transfer::default()
                    },
                    amount: 0.5,
                    factors: Vec::new(),
                }],
            },
            // Blend 2: fast 25 Hz Sine (exercises sub-span stride subdivision).
            ir::Blend {
                base: 0.5,
                terms: vec![ir::Term {
                    input: ir::Transfer {
                        source: ir::Source::Lfo(4),
                        ..ir::Transfer::default()
                    },
                    amount: 0.5,
                    factors: Vec::new(),
                }],
            },
        ];
        let mods = vec![
            ir::ModRoute::new(
                ir::Source::Blend(0),
                ir::ParamAddr::BusSend { send: 0 },
                1.0,
            ),
            ir::ModRoute::new(
                ir::Source::Blend(1),
                ir::ParamAddr::BusSend { send: 1 },
                1.0,
            ),
            ir::ModRoute::new(
                ir::Source::Blend(2),
                ir::ParamAddr::BusSend { send: 2 },
                1.0,
            ),
        ];
        let mut rack =
            Rack::routed(&[], RATE, Responses(&[], &[]), &mods, &blends).with_lfos(&lfos);
        assert!(rack.send_moves(0));
        assert!(rack.send_moves(1));
        assert!(rack.send_moves(2));
        assert!(!rack.send_moves(3));

        let plan = kontra_plan::Plan::new(Vec::new(), 1);
        let mut behaviour = Behaviour::new(&plan);
        behaviour.set_cc(0, 1, 110);
        let step = 1.0 / RATE as f32;

        // Sweep spans including the 2.0 s Saw wrap boundary and Square edges.
        let mut worst = [0.0f32; 3];
        for span_idx in 0..160usize {
            // Start near t = 1.95s so Saw (period 2.0s) wraps during this sweep.
            let base_frame = (1.95 * RATE as f64) as u64 + (span_idx * SPAN) as u64;
            let live = Live {
                behaviour: &behaviour,
                scripts: &[],
                now: SampleTime(base_frame),
                seconds: base_frame as f32 / RATE as f32,
                tempo: 120.0,
            };
            rack.follow(&live);

            for send in 0..3usize {
                let mut got = [0.0f32; SPAN];
                rack.send_scales(&live, send, step, &mut got);
                for (k, &val) in got.iter().enumerate() {
                    let exact = live
                        .read(
                            ir::Source::Blend(send as u8),
                            &rack.blends,
                            rack.clock(k as f32 * step),
                        )
                        .unwrap_or(1.0);
                    let err = (val - exact).abs();
                    if let Some(w) = worst.get_mut(send) {
                        *w = w.max(err);
                    }
                }
            }
        }
        assert!(
            worst[0] < 1e-4,
            "smooth+saw blend max error exceeded 1e-4: {}",
            worst[0]
        );
        assert!(
            worst[1] < 1e-6,
            "square edge max error exceeded 1e-6: {}",
            worst[1]
        );
        assert!(
            worst[2] < 1e-4,
            "25 Hz fast sine max error exceeded 1e-4: {}",
            worst[2]
        );
    }
}
