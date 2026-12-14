//! Format-neutral, real-time safe live parameter addressing via
//! [`kontra_ir::Scope`] and [`kontra_ir::ParamAddr`].

use kontra_ir::{EffectKind, EnvStage, ParamAddr, RackAt, Scope};

use crate::Engine;

impl Engine {
    /// Writes a live parameter addressed by `(scope, addr)` with zero heap
    /// allocations. Returns `true` if the target existed and was updated.
    pub fn set_param(&mut self, scope: Scope, addr: ParamAddr, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        let changed = match (scope, addr) {
            (Scope::Instrument, ParamAddr::Volume) => {
                self.instrument.gain = value.max(0.0);
                true
            }
            (Scope::Instrument, ParamAddr::Pan) => {
                self.instrument.pan = value.clamp(-1.0, 1.0);
                true
            }
            (Scope::Instrument, ParamAddr::Pitch) => {
                self.instrument.tune = f64::from(value);
                true
            }
            (Scope::Bus(b), ParamAddr::Volume) => {
                self.buses.get_mut(usize::from(b)).is_some_and(|bus| {
                    bus.gain = value.max(0.0);
                    true
                })
            }
            (Scope::Bus(b), ParamAddr::Pan) => {
                self.buses.get_mut(usize::from(b)).is_some_and(|bus| {
                    bus.pan = value.clamp(-1.0, 1.0);
                    true
                })
            }
            (Scope::Bus(b), ParamAddr::BusSend { send }) => self
                .buses
                .get_mut(usize::from(b))
                .and_then(|bus| bus.sends.get_mut(usize::from(send)))
                .is_some_and(|s| {
                    s.level = value.max(0.0);
                    true
                }),
            (Scope::Group(g), ParamAddr::Volume) => {
                self.groups.get_mut(usize::from(g)).is_some_and(|gr| {
                    gr.level.gain = value.max(0.0);
                    true
                })
            }
            (Scope::Group(g), ParamAddr::Pan) => {
                self.groups.get_mut(usize::from(g)).is_some_and(|gr| {
                    gr.level.pan = value.clamp(-1.0, 1.0);
                    true
                })
            }
            (Scope::Group(g), ParamAddr::Pitch) => {
                self.groups.get_mut(usize::from(g)).is_some_and(|gr| {
                    gr.level.tune = f64::from(value);
                    true
                })
            }
            (Scope::Group(g), ParamAddr::FilterCutoff { insert, .. }) => {
                let gi = usize::from(g);
                let ok = self
                    .groups
                    .get_mut(gi)
                    .and_then(|gr| gr.inserts.get_mut(usize::from(insert)))
                    .and_then(Option::as_mut)
                    .is_some_and(|e| {
                        if let EffectKind::Filter(ref mut f) = e.kind {
                            f.hz = value.clamp(20.0, 22_000.0);
                            true
                        } else {
                            false
                        }
                    });
                if ok {
                    self.group_written(gi);
                }
                ok
            }
            (Scope::Group(g), ParamAddr::FilterResonance { insert }) => {
                let gi = usize::from(g);
                let ok = self
                    .groups
                    .get_mut(gi)
                    .and_then(|gr| gr.inserts.get_mut(usize::from(insert)))
                    .and_then(Option::as_mut)
                    .is_some_and(|e| {
                        if let EffectKind::Filter(ref mut f) = e.kind {
                            f.damping = [value.clamp(0.02, 2.0); 3];
                            true
                        } else {
                            false
                        }
                    });
                if ok {
                    self.group_written(gi);
                }
                ok
            }
            (Scope::Group(g), ParamAddr::EqBandGain { insert, band }) => {
                let gi = usize::from(g);
                let ok = self
                    .groups
                    .get_mut(gi)
                    .and_then(|gr| gr.inserts.get_mut(usize::from(insert)))
                    .and_then(Option::as_mut)
                    .is_some_and(|e| {
                        if let EffectKind::Eq(ref mut bands) = e.kind
                            && let Some(b) = bands.get_mut(usize::from(band))
                        {
                            b.gain_db = value.clamp(-24.0, 24.0);
                            true
                        } else {
                            false
                        }
                    });
                if ok {
                    self.group_written(gi);
                }
                ok
            }
            (
                Scope::Group(g),
                ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage,
                },
            ) => {
                let rate = f64::from(self.rate.max(1));
                let ok = self
                    .groups
                    .get_mut(usize::from(g))
                    .is_some_and(|gr| set_amp_stage(&mut gr.envelope, stage, value, rate));
                if ok {
                    self.refresh_all(None);
                }
                ok
            }
            (
                Scope::Instrument,
                ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage,
                },
            ) => {
                let rate = f64::from(self.rate.max(1));
                let mut ok = false;
                for gr in &mut self.groups {
                    ok |= set_amp_stage(&mut gr.envelope, stage, value, rate);
                }
                if ok {
                    self.refresh_all(None);
                }
                ok
            }
            (scope, ParamAddr::EffectParam { insert, param }) => {
                let at = match scope {
                    Scope::Group(g) => Some(RackAt::Group(u32::from(g))),
                    Scope::Instrument => Some(RackAt::Inserts),
                    Scope::Bus(0) => Some(RackAt::MainBus),
                    Scope::Bus(b) => u8::try_from(b - 1).ok().map(RackAt::Bus),
                    _ => None,
                };
                let ok = at
                    .and_then(|at| self.slot_at_mut(at, i32::from(insert)))
                    .and_then(Option::as_mut)
                    .is_some_and(|e| param.set(e, value));
                if ok {
                    if let Scope::Group(g) = scope {
                        self.group_written(usize::from(g));
                    }
                    self.refresh_all(None);
                }
                ok
            }
            _ => false,
        };
        if changed && self.running.context.is_none() {
            self.fire_ui_update();
        }
        changed
    }

    /// Reads the current value of a live parameter addressed by `(scope, addr)`.
    #[must_use]
    pub fn get_param(&self, scope: Scope, addr: ParamAddr) -> Option<f32> {
        match (scope, addr) {
            (Scope::Instrument, ParamAddr::Volume) => Some(self.instrument.gain),
            (Scope::Instrument, ParamAddr::Pan) => Some(self.instrument.pan),
            (Scope::Instrument, ParamAddr::Pitch) => Some(self.instrument.tune as f32),
            (Scope::Bus(b), ParamAddr::Volume) => {
                self.buses.get(usize::from(b)).map(|bus| bus.gain)
            }
            (Scope::Bus(b), ParamAddr::Pan) => self.buses.get(usize::from(b)).map(|bus| bus.pan),
            (Scope::Bus(b), ParamAddr::BusSend { send }) => self
                .buses
                .get(usize::from(b))
                .and_then(|bus| bus.sends.get(usize::from(send)))
                .map(|s| s.level),
            (Scope::Group(g), ParamAddr::Volume) => {
                self.groups.get(usize::from(g)).map(|gr| gr.level.gain)
            }
            (Scope::Group(g), ParamAddr::Pan) => {
                self.groups.get(usize::from(g)).map(|gr| gr.level.pan)
            }
            (Scope::Group(g), ParamAddr::Pitch) => self
                .groups
                .get(usize::from(g))
                .map(|gr| gr.level.tune as f32),
            (Scope::Group(g), ParamAddr::FilterCutoff { insert, .. }) => match self
                .groups
                .get(usize::from(g))?
                .inserts
                .get(usize::from(insert))?
                .as_ref()?
                .kind
            {
                EffectKind::Filter(f) => Some(f.hz),
                _ => None,
            },
            (Scope::Group(g), ParamAddr::FilterResonance { insert }) => match self
                .groups
                .get(usize::from(g))?
                .inserts
                .get(usize::from(insert))?
                .as_ref()?
                .kind
            {
                EffectKind::Filter(f) => Some(f.damping[0]),
                _ => None,
            },
            (Scope::Group(g), ParamAddr::EqBandGain { insert, band }) => match self
                .groups
                .get(usize::from(g))?
                .inserts
                .get(usize::from(insert))?
                .as_ref()?
                .kind
            {
                EffectKind::Eq(bands) => bands.get(usize::from(band)).map(|b| b.gain_db),
                _ => None,
            },
            (
                Scope::Group(g),
                ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage,
                },
            ) => {
                let rate = f64::from(self.rate.max(1));
                self.groups
                    .get(usize::from(g))
                    .and_then(|gr| get_amp_stage(&gr.envelope, stage, rate))
            }
            (
                Scope::Instrument,
                ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage,
                },
            ) => {
                let rate = f64::from(self.rate.max(1));
                self.groups
                    .first()
                    .and_then(|gr| get_amp_stage(&gr.envelope, stage, rate))
            }
            _ => None,
        }
    }
}

fn set_amp_stage(env: &mut kontra_voice::Ahdsr, stage: EnvStage, value: f32, rate: f64) -> bool {
    let frames = |secs: f32| (f64::from(secs.max(0.0)) * rate).round() as u32;
    match stage {
        EnvStage::Attack => env.attack = frames(value),
        EnvStage::Hold => env.hold = frames(value),
        EnvStage::Decay => env.decay = frames(value),
        EnvStage::Sustain => env.sustain = value.clamp(0.0, 1.0),
        EnvStage::Release => env.release = frames(value),
        _ => return false,
    }
    true
}

fn get_amp_stage(env: &kontra_voice::Ahdsr, stage: EnvStage, rate: f64) -> Option<f32> {
    let secs = |frames: u32| (f64::from(frames) / rate) as f32;
    match stage {
        EnvStage::Attack => Some(secs(env.attack)),
        EnvStage::Hold => Some(secs(env.hold)),
        EnvStage::Decay => Some(secs(env.decay)),
        EnvStage::Sustain => Some(env.sustain),
        EnvStage::Release => Some(secs(env.release)),
        _ => None,
    }
}
