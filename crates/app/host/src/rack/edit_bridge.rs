//! Unified Editor Mode host bridge: real bidirectional RT parameter edits,
//! structural Plan/Group/FX/Script swaps, true Undo/Redo inverse computation,
//! and zero-allocation live `EditFrame` readback projection into `EditorSnapshot`.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use kontra_engine::edit::{
    MAX_EFFECT_PARAMS, ParamUnit, db_to_gain, effect_kind_name, gain_to_db, reflect_effect_params,
};
use kontra_engine::{Ahdsr, EffectRequest, Prepared, PreparedRacks, Vm, ir};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorEffectSlot, EditorEnvelope, EditorGroup, EditorLfo,
    EditorModRoute, EditorParam, EditorRack, EditorScriptSlot, EditorSnapshot, EditorZone,
};

use super::command::{Command, GroupSwap, ScriptSwap};
use super::{Plan, Rack};

const LFO_WAVE_NAMES: [&str; 8] = [
    "Sine", "Triangle", "Saw", "Ramp", "Square", "Random", "Multi", "Chaos",
];

fn scope_to_rack_at(scope: EditScope) -> Option<ir::RackAt> {
    match scope {
        EditScope::Part(_) => Some(ir::RackAt::Inserts),
        EditScope::Group { group, .. } | EditScope::Zone { group, .. } => {
            u32::try_from(group).ok().map(ir::RackAt::Group)
        }
        EditScope::Bus { bus: 0, .. } => Some(ir::RackAt::MainBus),
        EditScope::Bus { bus, .. } => u8::try_from(bus - 1).ok().map(ir::RackAt::Bus),
        EditScope::Rack { rack, .. } => match rack {
            EditorRack::Group(g) => u32::try_from(g).ok().map(ir::RackAt::Group),
            EditorRack::Inserts => Some(ir::RackAt::Inserts),
            EditorRack::Sends => Some(ir::RackAt::Sends),
            EditorRack::Main => Some(ir::RackAt::Main),
            EditorRack::Bus(0) => Some(ir::RackAt::MainBus),
            EditorRack::Bus(b) => u8::try_from(b - 1).ok().map(ir::RackAt::Bus),
        },
        EditScope::GraphNode { .. } | EditScope::Script { .. } => None,
    }
}

fn rack_at_to_editor(at: ir::RackAt) -> EditorRack {
    match at {
        ir::RackAt::Group(g) => EditorRack::Group(g as usize),
        ir::RackAt::Inserts => EditorRack::Inserts,
        ir::RackAt::Sends => EditorRack::Sends,
        ir::RackAt::Main => EditorRack::Main,
        ir::RackAt::MainBus => EditorRack::Bus(0),
        ir::RackAt::Bus(b) => EditorRack::Bus(usize::from(b) + 1),
    }
}

fn parse_mod_source(name: &str) -> ir::Source {
    match name {
        "Velocity" => ir::Source::Velocity,
        "Mod Wheel (CC1)" | "CC1" => ir::Source::Controller(1),
        "Aftertouch" => ir::Source::Pressure,
        "LFO 1" => ir::Source::Lfo(0),
        "LFO 2" => ir::Source::Lfo(1),
        "Envelope 1" => ir::Source::Envelope(0),
        "Key Track" => ir::Source::Key,
        "Pitch Bend" => ir::Source::PitchBend,
        "Slide (CC74)" | "NoteExpr::Slide" => ir::Source::Controller(74),
        _ => ir::Source::Controller(1),
    }
}

fn parse_mod_target(name: &str) -> (ir::ParamAddr, ir::RouteLaw, f32) {
    match name {
        "Volume" => (ir::ParamAddr::Volume, ir::RouteLaw::Linear, 1.0),
        "Pitch" => (ir::ParamAddr::Pitch, ir::RouteLaw::Linear, 12.0),
        "Pan" => (ir::ParamAddr::Pan, ir::RouteLaw::Linear, 1.0),
        "Filter Cutoff" | "FilterCutoff" => (
            ir::ParamAddr::FilterCutoff { insert: 0 },
            ir::RouteLaw::Linear,
            1.0,
        ),
        "Filter Reso" => (
            ir::ParamAddr::FilterResonance { insert: 0 },
            ir::RouteLaw::Linear,
            1.0,
        ),
        "Amp Attack" => (
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Attack,
            },
            ir::RouteLaw::Linear,
            1.0,
        ),
        "Amp Decay" => (
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Decay,
            },
            ir::RouteLaw::Linear,
            1.0,
        ),
        "Amp Release" => (
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Release,
            },
            ir::RouteLaw::Linear,
            1.0,
        ),
        _ => (ir::ParamAddr::Volume, ir::RouteLaw::Linear, 1.0),
    }
}

fn format_mod_source(src: &ir::Source) -> String {
    match src {
        ir::Source::Velocity => "Velocity".to_owned(),
        ir::Source::ReleaseVelocity => "Release Vel".to_owned(),
        ir::Source::Key => "Key Track".to_owned(),
        ir::Source::PitchBend => "Pitch Bend".to_owned(),
        ir::Source::Pressure => "Aftertouch".to_owned(),
        ir::Source::Controller(1) | ir::Source::ControllerFrom { cc: 1, .. } => {
            "Mod Wheel (CC1)".to_owned()
        }
        ir::Source::Controller(74) | ir::Source::ControllerFrom { cc: 74, .. } => {
            "Slide (CC74)".to_owned()
        }
        ir::Source::Controller(cc) | ir::Source::ControllerFrom { cc, .. } => format!("CC {cc}"),
        ir::Source::Lfo(n) => format!("LFO {}", n + 1),
        ir::Source::Envelope(n) => format!("Envelope {}", n + 1),
        ir::Source::Random { .. } => "Random".to_owned(),
        ir::Source::Script(n) => format!("Script Mod {}", n + 1),
        ir::Source::Shaped(n) => format!("Mod Shaper {}", n + 1),
        ir::Source::Blend(n) => format!("Macro Blend {}", n + 1),
        ir::Source::Constant => "Constant".to_owned(),
        _ => format!("{src:?}"),
    }
}

fn format_mod_target(addr: &ir::ParamAddr) -> String {
    match addr {
        ir::ParamAddr::AmpEnvelope => "Amp Env".to_owned(),
        ir::ParamAddr::Volume => "Volume".to_owned(),
        ir::ParamAddr::Pitch => "Pitch".to_owned(),
        ir::ParamAddr::Pan => "Pan".to_owned(),
        ir::ParamAddr::SampleStart => "Sample Start".to_owned(),
        ir::ParamAddr::LoopShift { .. } => "Loop Shift".to_owned(),
        ir::ParamAddr::EnvelopeStage { stage, .. } => format!("Env {stage:?}"),
        ir::ParamAddr::LfoParam { lfo, param } => format!("LFO {} {param:?}", lfo + 1),
        ir::ParamAddr::FilterCutoff { insert } => format!("Filter {} Cutoff", insert + 1),
        ir::ParamAddr::FilterResonance { insert } => format!("Filter {} Reso", insert + 1),
        ir::ParamAddr::EqBandGain { insert, band } => {
            format!("EQ {} Band {}", insert + 1, band + 1)
        }
        ir::ParamAddr::EffectParam { insert, .. } => format!("FX {} Param", insert + 1),
        ir::ParamAddr::Wavetable(_) => "Wavetable".to_owned(),
        ir::ParamAddr::BusSend { send } => format!("Send {}", send + 1),
        ir::ParamAddr::RouteIntensity { of } => format!("{} Depth", format_mod_source(of)),
        _ => format!("{addr:?}"),
    }
}

fn is_toontrack_virtual_path(path: &std::path::Path) -> bool {
    if kontra_format_toontrack::format::is_preset(path) {
        return true;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if kontra_format_toontrack::format::is_compound_file(parent) {
        return true;
    }
    parent
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("Configs") || n.eq_ignore_ascii_case("uberconf"))
}

pub(super) fn detect_format_tag(path: Option<&std::path::Path>, plan: &Plan) -> String {
    if let Some(p) = path {
        if is_toontrack_virtual_path(p) {
            return "Toontrack".to_owned();
        }
        if kontra_format_hydrogen::is_hydrogen(p) {
            return "Hydrogen".to_owned();
        }
        if let Some(ext) = p
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
        {
            return match ext.as_str() {
                "nki" | "nkm" | "nkb" | "nksn" => "Kontakt".to_owned(),
                "ufs" | "uvip" | "uvim" | "m5p" => "UVI".to_owned(),
                "s20" | "sd3p" | "s3p" | "s3m" | "ezd" | "ezp" => "Toontrack".to_owned(),
                "sfz" => "SFZ".to_owned(),
                "sf2" | "sf2p" | "sf3" => "SF2".to_owned(),
                "dspreset" => "DecentSampler".to_owned(),
                "h2drumkit" => "Hydrogen".to_owned(),
                "kontra" => "KONTRA".to_owned(),
                _ => "Instrument".to_owned(),
            };
        }
    }
    if plan.scripts.iter().any(|s| s.foreign.is_some()) {
        "UVI".to_owned()
    } else if !plan.scripts.is_empty() {
        "Kontakt".to_owned()
    } else {
        "Instrument".to_owned()
    }
}

fn plan_rack_mut(plan: &mut Plan, at: ir::RackAt) -> Option<&mut Vec<Option<ir::Effect>>> {
    match at {
        ir::RackAt::Group(g) => plan.groups.get_mut(g as usize).map(|gr| &mut gr.inserts),
        ir::RackAt::Inserts => Some(&mut plan.inserts),
        ir::RackAt::Sends => Some(&mut plan.sends),
        ir::RackAt::Main => Some(&mut plan.main),
        ir::RackAt::MainBus => plan.buses.first_mut().map(|b| &mut b.inserts),
        ir::RackAt::Bus(b) => plan
            .buses
            .get_mut(usize::from(b) + 1)
            .map(|b| &mut b.inserts),
    }
}

fn line_of_offset(src: &str, byte_offset: usize) -> u32 {
    let end = byte_offset.min(src.len());
    (src[..end].bytes().filter(|&b| b == b'\n').count() + 1) as u32
}

impl Rack {
    /// Computes the true inverse of `forward` from the current live snapshot
    /// so Undo/Redo restores the exact previous state.
    fn compute_inverse(&self, part: usize, forward: &EditOp) -> EditOp {
        let Some(snap) = self.editor_snapshot(part) else {
            return forward.clone();
        };
        match forward {
            EditOp::SetInstrumentMix { .. } => EditOp::SetInstrumentMix {
                volume_db: snap.instrument_volume_db,
                pan: snap.instrument_pan,
                tune_semitones: snap.instrument_tune_semitones,
            },
            EditOp::SetBusMix { bus, .. } => snap.buses.get(*bus).map_or_else(
                || forward.clone(),
                |b| EditOp::SetBusMix {
                    bus: *bus,
                    volume_db: b.volume_db,
                    pan: b.pan,
                },
            ),
            EditOp::SetBusMute { bus, .. } => EditOp::SetBusMute {
                bus: *bus,
                muted: snap.buses.get(*bus).is_some_and(|b| b.muted),
            },
            EditOp::SetBusSolo { bus, .. } => EditOp::SetBusSolo {
                bus: *bus,
                solo: snap.buses.get(*bus).is_some_and(|b| b.solo),
            },
            EditOp::SetBusSend { bus, send, .. } => {
                let prev = snap
                    .buses
                    .get(*bus)
                    .and_then(|b| b.sends.iter().find(|(i, _, _)| i == send))
                    .map_or(-60.0, |(_, _, db)| *db);
                EditOp::SetBusSend {
                    bus: *bus,
                    send: *send,
                    level_db: prev,
                }
            }
            EditOp::SetGroupName { group, .. } => EditOp::SetGroupName {
                group: *group,
                name: snap
                    .groups
                    .get(*group)
                    .map_or_else(String::new, |g| g.name.clone()),
            },
            EditOp::SetGroupMute { group, .. } => EditOp::SetGroupMute {
                group: *group,
                muted: snap.groups.get(*group).is_some_and(|g| g.muted),
            },
            EditOp::SetGroupSolo { group, .. } => EditOp::SetGroupSolo {
                group: *group,
                solo: snap.groups.get(*group).is_some_and(|g| g.solo),
            },
            EditOp::SetGroupPurged { group, .. } => EditOp::SetGroupPurged {
                group: *group,
                purged: snap.groups.get(*group).is_some_and(|g| g.purged),
            },
            EditOp::SetGroupGainPanTune { group, .. } => snap.groups.get(*group).map_or_else(
                || forward.clone(),
                |g| EditOp::SetGroupGainPanTune {
                    group: *group,
                    volume_db: g.volume_db,
                    pan: g.pan,
                    tune_semitones: g.tune_semitones,
                },
            ),
            EditOp::SetGroupSource { group, .. } => snap.groups.get(*group).map_or_else(
                || forward.clone(),
                |g| EditOp::SetGroupSource {
                    group: *group,
                    keytrack: g.keytrack,
                    speed: g.speed,
                    bus: g.bus,
                },
            ),
            EditOp::SetGroupEnvelope { group, .. } => snap.groups.get(*group).map_or_else(
                || forward.clone(),
                |g| EditOp::SetGroupEnvelope {
                    group: *group,
                    attack_ms: g.envelope.attack_ms,
                    hold_ms: g.envelope.hold_ms,
                    decay_ms: g.envelope.decay_ms,
                    sustain: g.envelope.sustain,
                    release_ms: g.envelope.release_ms,
                },
            ),
            EditOp::SetGroupLfo { group, lfo, .. } => snap
                .groups
                .get(*group)
                .and_then(|g| g.lfos.get(*lfo))
                .map_or_else(
                    || forward.clone(),
                    |l| EditOp::SetGroupLfo {
                        group: *group,
                        lfo: *lfo,
                        wave: l.wave,
                        rate_hz: l.rate_hz,
                        fade_ms: l.fade_ms,
                        phase: l.phase,
                        free_clock: l.free_clock,
                    },
                ),
            EditOp::SetZoneKeyRange { group, zone, .. } => {
                snap.zones.iter().find(|z| z.index == *zone).map_or_else(
                    || forward.clone(),
                    |z| EditOp::SetZoneKeyRange {
                        group: *group,
                        zone: *zone,
                        lo: z.key_lo,
                        hi: z.key_hi,
                        root: z.root,
                    },
                )
            }
            EditOp::SetZoneVelRange { group, zone, .. } => {
                snap.zones.iter().find(|z| z.index == *zone).map_or_else(
                    || forward.clone(),
                    |z| EditOp::SetZoneVelRange {
                        group: *group,
                        zone: *zone,
                        lo: z.vel_lo,
                        hi: z.vel_hi,
                    },
                )
            }
            EditOp::SetZoneMix { group, zone, .. } => {
                snap.zones.iter().find(|z| z.index == *zone).map_or_else(
                    || forward.clone(),
                    |z| EditOp::SetZoneMix {
                        group: *group,
                        zone: *zone,
                        volume_db: z.volume_db,
                        pan: z.pan,
                        tune_semitones: z.tune_semitones,
                        reverse: z.reverse,
                    },
                )
            }
            EditOp::SetEffectBypass { scope, slot, .. } => {
                let rack = scope_to_rack_at(*scope).map(rack_at_to_editor);
                let prev = rack
                    .and_then(|rk| {
                        snap.effects
                            .iter()
                            .find(|e| e.rack == rk && e.slot == *slot)
                    })
                    .is_some_and(|e| e.bypassed);
                EditOp::SetEffectBypass {
                    scope: *scope,
                    slot: *slot,
                    bypassed: prev,
                }
            }
            EditOp::SetEffectParam {
                scope, slot, param, ..
            } => {
                let rack = scope_to_rack_at(*scope).map(rack_at_to_editor);
                let prev = rack
                    .and_then(|rk| {
                        snap.effects
                            .iter()
                            .find(|e| e.rack == rk && e.slot == *slot)
                    })
                    .and_then(|e| e.params.iter().find(|p| p.id == *param))
                    .map_or(0.5, |p| p.norm);
                EditOp::SetEffectParam {
                    scope: *scope,
                    slot: *slot,
                    param: *param,
                    value: prev,
                }
            }
            EditOp::InsertEffect { scope, slot, .. } => {
                let rack = scope_to_rack_at(*scope).map(rack_at_to_editor);
                match rack
                    .and_then(|rk| {
                        snap.effects
                            .iter()
                            .find(|e| e.rack == rk && e.slot == *slot)
                    })
                    .filter(|e| !e.empty)
                {
                    Some(prev) => EditOp::InsertEffect {
                        scope: *scope,
                        slot: *slot,
                        effect_kind: prev.kind.clone(),
                    },
                    None => EditOp::RemoveEffect {
                        scope: *scope,
                        slot: *slot,
                    },
                }
            }
            EditOp::RemoveEffect { scope, slot } => {
                let rack = scope_to_rack_at(*scope).map(rack_at_to_editor);
                match rack
                    .and_then(|rk| {
                        snap.effects
                            .iter()
                            .find(|e| e.rack == rk && e.slot == *slot)
                    })
                    .filter(|e| !e.empty)
                {
                    Some(prev) => EditOp::InsertEffect {
                        scope: *scope,
                        slot: *slot,
                        effect_kind: prev.kind.clone(),
                    },
                    None => forward.clone(),
                }
            }
            EditOp::SetModRouteDepth { group, route, .. } => {
                let prev = snap
                    .mod_routes
                    .iter()
                    .find(|r| r.group == *group && r.index == *route)
                    .map_or(0.0, |r| r.depth);
                EditOp::SetModRouteDepth {
                    group: *group,
                    route: *route,
                    depth: prev,
                }
            }
            EditOp::SetModRouteBypass { group, route, .. } => {
                let prev = snap
                    .mod_routes
                    .iter()
                    .find(|r| r.group == *group && r.index == *route)
                    .is_some_and(|r| r.bypassed);
                EditOp::SetModRouteBypass {
                    group: *group,
                    route: *route,
                    bypassed: prev,
                }
            }
            EditOp::SetScriptBypass { slot, .. } => {
                let prev = snap
                    .scripts
                    .iter()
                    .find(|s| s.slot == *slot)
                    .is_some_and(|s| s.bypassed);
                EditOp::SetScriptBypass {
                    slot: *slot,
                    bypassed: prev,
                }
            }
            _ => forward.clone(),
        }
    }

    /// Applies a live Editor Mode operation onto the running `Engine` / `Plan`
    /// and records its true inverse in undo history.
    pub(super) fn apply_edit_live(
        &mut self,
        part: usize,
        tx_id: u64,
        forward: EditOp,
        inverse: EditOp,
    ) -> Option<(bool, Option<u64>)> {
        let real_inverse = if inverse == forward {
            self.compute_inverse(part, &forward)
        } else {
            inverse
        };
        self.execute_edit_op(part, &forward);
        let p = self.parts.get_mut(part)?.as_mut()?;
        p.modified = true;
        p.editor_state.edit_dirty = true;
        let res = p.editor_state.apply(tx_id, forward, real_inverse);
        self.request_edit_frame(part);
        Some(res)
    }

    pub(super) fn undo_edit_live(&mut self, part: usize) -> Option<EditOp> {
        let op = self
            .parts
            .get_mut(part)?
            .as_mut()?
            .editor_state
            .history
            .undo()?;
        self.execute_edit_op(part, &op);
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.editor_state.edit_dirty = true;
            p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
        }
        self.request_edit_frame(part);
        Some(op)
    }

    pub(super) fn redo_edit_live(&mut self, part: usize) -> Option<EditOp> {
        let op = self
            .parts
            .get_mut(part)?
            .as_mut()?
            .editor_state
            .history
            .redo()?;
        self.execute_edit_op(part, &op);
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.editor_state.edit_dirty = true;
            p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
        }
        self.request_edit_frame(part);
        Some(op)
    }

    pub(super) fn toggle_ab_live(&mut self, part: usize) -> Option<bool> {
        let is_orig = self
            .parts
            .get_mut(part)?
            .as_mut()?
            .editor_state
            .history
            .toggle_ab();
        let ops: Vec<EditOp> = self
            .parts
            .get(part)?
            .as_ref()?
            .editor_state
            .history
            .active_ops();
        if !is_orig {
            for op in &ops {
                self.execute_edit_op(part, op);
            }
        }
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.editor_state.edit_dirty = true;
            p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
        }
        self.request_edit_frame(part);
        Some(is_orig)
    }

    /// Executes one [`EditOp`] against the live audio thread (`Command::LiveEdit`)
    /// or off-thread structural rebuild (`Command::Zones` / `Command::Effect` /
    /// `Command::SwapGroup` / `Command::SwapScript`).
    pub(super) fn execute_edit_op(&mut self, part: usize, op: &EditOp) {
        use kontra_engine::edit::LiveEdit as L;
        let Some(generation) = self.part_generation(part) else {
            return;
        };
        let rate = self.rate.max(1);
        match op.clone() {
            EditOp::SetInstrumentMix {
                volume_db,
                pan,
                tune_semitones,
            } => {
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::InstrumentMix {
                        gain: db_to_gain(volume_db),
                        pan,
                        tune: f64::from(tune_semitones),
                    },
                });
            }
            EditOp::SetBusMix {
                bus,
                volume_db,
                pan,
            } => {
                let gain = db_to_gain(volume_db);
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Ok(b) = u16::try_from(bus)
                {
                    p.mixer
                        .note_param(ir::Scope::Bus(b), ir::ParamAddr::Volume, gain);
                    p.mixer
                        .note_param(ir::Scope::Bus(b), ir::ParamAddr::Pan, pan);
                }
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::BusMix { bus, gain, pan },
                });
            }
            EditOp::SetBusMute { bus, muted } => {
                if let Ok(b) = u16::try_from(bus) {
                    self.set_bus_mute(part, b, muted);
                }
            }
            EditOp::SetBusSolo { bus, solo } => {
                if let Ok(b) = u16::try_from(bus) {
                    self.set_bus_solo(part, b, solo);
                }
            }
            EditOp::SetBusSend {
                bus,
                send,
                level_db,
            } => {
                let level = db_to_gain(level_db);
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::BusSend {
                        bus,
                        send: usize::from(send),
                        level,
                    },
                });
            }
            EditOp::SetGroupMute { group, muted } => {
                let updates: Vec<(usize, bool)> = if let Some(Some(p)) = self.parts.get_mut(part) {
                    let es = &mut p.editor_state;
                    if group >= es.group_mutes.len() {
                        es.group_mutes.resize(group + 1, false);
                        es.group_solos.resize(group + 1, false);
                    }
                    if let Some(cell) = es.group_mutes.get_mut(group) {
                        *cell = muted;
                    }
                    (0..es.group_mutes.len())
                        .map(|g| (g, es.effective_group_mute(g)))
                        .collect()
                } else {
                    Vec::new()
                };
                for (g, eff_mute) in updates {
                    self.send(Command::LiveEdit {
                        part,
                        generation,
                        edit: L::GroupMute {
                            group: g,
                            muted: eff_mute,
                        },
                    });
                }
            }
            EditOp::SetGroupSolo { group, solo } => {
                let updates: Vec<(usize, bool)> = if let Some(Some(p)) = self.parts.get_mut(part) {
                    let es = &mut p.editor_state;
                    if group >= es.group_solos.len() {
                        es.group_mutes.resize(group + 1, false);
                        es.group_solos.resize(group + 1, false);
                    }
                    if let Some(cell) = es.group_solos.get_mut(group) {
                        *cell = solo;
                    }
                    (0..es.group_solos.len())
                        .map(|g| (g, es.effective_group_mute(g)))
                        .collect()
                } else {
                    Vec::new()
                };
                for (g, eff_mute) in updates {
                    self.send(Command::LiveEdit {
                        part,
                        generation,
                        edit: L::GroupMute {
                            group: g,
                            muted: eff_mute,
                        },
                    });
                }
            }
            EditOp::SetGroupPurged { group, purged } => {
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::GroupPurged { group, purged },
                });
            }
            EditOp::SetGroupGainPanTune {
                group,
                volume_db,
                pan,
                tune_semitones,
            } => {
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::GroupMix {
                        group,
                        gain: db_to_gain(volume_db),
                        pan,
                        tune: f64::from(tune_semitones),
                    },
                });
            }
            EditOp::SetGroupSource {
                group,
                keytrack,
                speed,
                bus,
            } => {
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::GroupSource {
                        group,
                        keytrack: f64::from(keytrack),
                        speed,
                        bus,
                    },
                });
            }
            EditOp::SetGroupEnvelope {
                group,
                attack_ms,
                hold_ms,
                decay_ms,
                sustain,
                release_ms,
            } => {
                let to_frames =
                    |ms: f32| ((ms.max(0.0) * 0.001) * rate as f32).round().max(0.0) as u32;
                let envelope = Ahdsr {
                    attack: to_frames(attack_ms),
                    hold: to_frames(hold_ms),
                    decay: to_frames(decay_ms),
                    sustain: sustain.clamp(0.0, 1.0),
                    release: to_frames(release_ms),
                    ..Ahdsr::GATE
                };
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.sounds.set_envelope(group, envelope);
                    p.editor_state.clear_group_envelope_sound_edits(group);
                }
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::GroupEnvelope { group, envelope },
                });
            }
            EditOp::SetGroupLfo {
                group,
                lfo,
                wave,
                rate_hz,
                fade_ms,
                phase,
                free_clock,
            } => {
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::GroupLfo {
                        group,
                        lfo,
                        wave,
                        rate_hz,
                        fade_ms,
                        phase,
                        free_clock,
                    },
                });
            }
            EditOp::SetEffectBypass {
                scope,
                slot,
                bypassed,
            } => {
                let Some(at) = scope_to_rack_at(scope) else {
                    return;
                };
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Some(plan_arc) = p.plan.as_mut()
                {
                    let mut plan = (**plan_arc).clone();
                    if let Some(Some(eff)) = plan.slot_mut(at, slot) {
                        eff.bypass = bypassed;
                        *plan_arc = Arc::new(plan);
                    }
                }
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::EffectBypass { at, slot, bypassed },
                });
            }
            EditOp::SetEffectParam {
                scope,
                slot,
                param,
                value,
            } => {
                let Some(at) = scope_to_rack_at(scope) else {
                    return;
                };
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::EffectParam {
                        at,
                        slot,
                        param,
                        norm: value,
                    },
                });
            }
            EditOp::InsertEffect {
                scope,
                slot,
                effect_kind,
            } => {
                let Some(at) = scope_to_rack_at(scope) else {
                    return;
                };
                let Some(effect) = crate::kinds::unit(&effect_kind, at) else {
                    return;
                };
                self.replace_rack_effect(part, generation, at, slot, Some(effect));
            }
            EditOp::RemoveEffect { scope, slot } => {
                let Some(at) = scope_to_rack_at(scope) else {
                    return;
                };
                self.replace_rack_effect(part, generation, at, slot, None);
            }
            EditOp::MoveEffect { scope, from, to } => {
                let Some(at) = scope_to_rack_at(scope) else {
                    return;
                };
                let swapped = self
                    .parts
                    .get_mut(part)
                    .and_then(Option::as_mut)
                    .and_then(|p| {
                        let mut plan = p.plan.as_deref()?.clone();
                        let slots = plan_rack_mut(&mut plan, at)?;
                        let (a, b) = (usize::from(from), usize::from(to));
                        if a >= slots.len() || b >= slots.len() {
                            return None;
                        }
                        slots.swap(a, b);
                        let eff_a = slots.get(a).cloned().flatten();
                        let eff_b = slots.get(b).cloned().flatten();
                        p.plan = Some(Arc::new(plan));
                        Some((eff_a, eff_b))
                    });
                if let Some((eff_a, eff_b)) = swapped {
                    self.replace_rack_effect(part, generation, at, from, eff_a);
                    self.replace_rack_effect(part, generation, at, to, eff_b);
                }
            }
            EditOp::SetModRouteDepth {
                group,
                route,
                depth,
            } => {
                let touches_start = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .and_then(|g| g.mods.get(route))
                    .is_some_and(|m| m.route.target == ir::ParamAddr::SampleStart);
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::ModRouteDepth {
                        group,
                        route,
                        depth,
                    },
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            EditOp::SetModRouteBypass {
                group,
                route,
                bypassed,
            } => {
                let touches_start = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .and_then(|g| g.mods.get(route))
                    .is_some_and(|m| m.route.target == ir::ParamAddr::SampleStart);
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::ModRouteBypass {
                        group,
                        route,
                        bypassed,
                    },
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            EditOp::AddModRoute {
                group,
                source,
                target,
                depth,
            } => {
                let src = parse_mod_source(&source);
                let (addr, law, span) = parse_mod_target(&target);
                self.mutate_group_structural(part, generation, group, |g| {
                    let slot = g.mods.len() as u16;
                    g.mods.push(ir::Mod {
                        name: format!("{source} -> {target}"),
                        slot,
                        target: 0,
                        bypass: false,
                        route: ir::ModRoute {
                            source: src,
                            target: addr,
                            depth: depth.clamp(-1.0, 1.0),
                            span,
                            law,
                            smooth_ms: 0.0,
                        },
                    });
                    g.refresh_mod_mask();
                });
                if addr == ir::ParamAddr::SampleStart {
                    self.invalidate_delays(part);
                }
            }
            EditOp::RemoveModRoute { group, route } => {
                let mut touches_start = false;
                self.mutate_group_structural(part, generation, group, |g| {
                    if route < g.mods.len() {
                        touches_start =
                            g.mods.remove(route).route.target == ir::ParamAddr::SampleStart;
                        g.refresh_mod_mask();
                    }
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            EditOp::SetGroupName { group, name } => {
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(g) = plan.groups.get_mut(group) {
                        g.name = name;
                    }
                });
            }
            EditOp::SetZoneKeyRange {
                zone, lo, hi, root, ..
            } => {
                let lo = lo.min(127);
                let hi = hi.clamp(lo, 127);
                let root = root.min(127);
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(zone) {
                        z.keys = lo..=hi;
                        z.root = root;
                    }
                });
            }
            EditOp::SetZoneVelRange { zone, lo, hi, .. } => {
                let lo = lo.min(127);
                let hi = hi.clamp(lo, 127);
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(zone) {
                        z.velocities = lo..=hi;
                    }
                });
            }
            EditOp::SetZoneMix {
                zone,
                volume_db,
                pan,
                tune_semitones,
                reverse,
                ..
            } => {
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(zone) {
                        z.gain = db_to_gain(volume_db);
                        z.pan = pan.clamp(-1.0, 1.0);
                        z.tune = f64::from(tune_semitones.clamp(-36.0, 36.0));
                        z.region.reverse = reverse;
                    }
                });
            }
            EditOp::SetZoneSampleStart {
                zone, start, end, ..
            } => {
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(zone) {
                        let s = u64::from(start);
                        let e = u64::from(end).max(s + 1);
                        z.region.start = s;
                        z.region.end = e;
                    }
                });
                self.invalidate_delays(part);
            }
            EditOp::SetZoneLoop {
                zone,
                start,
                end,
                crossfade,
                ..
            } => {
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(zone) {
                        if end > start {
                            let lp = kontra_engine::Loop {
                                start: u64::from(start),
                                end: u64::from(end),
                                count: 0,
                                alternating: false,
                                until_release: false,
                                crossfade: u64::from(crossfade),
                                tune_ratio: 1.0,
                            };
                            let mut loops = z
                                .region
                                .loops
                                .as_deref()
                                .map(<[kontra_engine::Loop]>::to_vec)
                                .unwrap_or_default();
                            if let Some(first) = loops.first_mut() {
                                *first = lp;
                            } else {
                                loops.push(lp);
                            }
                            z.region.loops = Some(loops.into());
                        } else {
                            z.region.loops = None;
                        }
                    }
                });
            }
            EditOp::SetZonePurged { zone, purged, .. } => {
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(zone) {
                        z.gain = if purged { 0.0 } else { 1.0 };
                    }
                });
            }
            EditOp::SetMpeCurve { points } => {
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.editor_state.mpe_curve = points;
                }
            }
            EditOp::SetScriptSource { slot, source } => {
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let idx = usize::from(slot);
                    let es = &mut p.editor_state;
                    while es.script_sources.len() <= idx {
                        let n = es.script_sources.len() + 1;
                        es.script_names.push(format!("Slot {n}"));
                        es.script_languages.push("KSP".to_owned());
                        es.script_sources.push(String::new());
                        es.script_diagnostics.push(Vec::new());
                    }
                    if let Some(cell) = es.script_sources.get_mut(idx) {
                        *cell = source;
                    }
                }
            }
            EditOp::SetScriptBypass { slot, bypassed } => {
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::ScriptBypass { slot, bypassed },
                });
            }
            EditOp::RecompileScript { slot } => {
                self.recompile_script_slot(part, generation, slot);
            }
            EditOp::AutoMapZones { .. } | EditOp::PinOverride { .. } => {}
        }
    }

    fn replace_rack_effect(
        &mut self,
        part: usize,
        generation: u64,
        at: ir::RackAt,
        slot: u8,
        effect: Option<ir::Effect>,
    ) {
        let rate = self.rate;
        let idx = usize::from(slot);
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let Some(mut plan) = p.plan.as_deref().cloned() else {
            return;
        };
        let Some(vec_slots) = plan_rack_mut(&mut plan, at) else {
            return;
        };
        let grew = idx >= vec_slots.len();
        if grew && idx < 8 {
            vec_slots.resize(idx + 1, None);
        }
        let Some(cell) = vec_slots.get_mut(idx) else {
            return;
        };
        *cell = effect.clone();

        if let ir::RackAt::Group(g) = at {
            let group = g as usize;
            let group_copy = plan.groups.get(group).cloned();
            let racks = PreparedRacks::build(&plan, rate, false, &[], &[group]);
            let plan = Arc::new(plan);
            p.plan = Some(Arc::clone(&plan));
            if let Some(gr) = group_copy {
                self.send(Command::SwapGroup(Box::new(GroupSwap {
                    part,
                    generation,
                    group,
                    replacement: Some(Box::new(gr)),
                })));
            }
            self.send_plan_swap(part, generation, plan, Box::default(), Some(racks));
            return;
        }

        if grew {
            let (program_dirty, dirty_buses): (bool, Vec<usize>) = match at {
                ir::RackAt::Inserts => (true, Vec::new()),
                ir::RackAt::MainBus => (false, vec![0]),
                ir::RackAt::Bus(b) => (false, vec![usize::from(b) + 1]),
                _ => (true, Vec::new()),
            };
            let racks = PreparedRacks::build(&plan, rate, program_dirty, &dirty_buses, &[]);
            let plan = Arc::new(plan);
            p.plan = Some(Arc::clone(&plan));
            self.send_plan_swap(part, generation, plan, Box::default(), Some(racks));
            return;
        }

        let plan_arc = Arc::new(plan);
        p.plan = Some(Arc::clone(&plan_arc));
        let request = EffectRequest {
            at,
            slot,
            ty: None,
            effect,
            response: None,
            script: 0,
            id: 0,
            epoch: 0,
        };
        let unit = Prepared::new(request, Some(&plan_arc), rate);
        self.send(Command::Effect {
            part,
            generation,
            unit: Box::new(Some(unit)),
        });
    }

    fn mutate_group_structural(
        &mut self,
        part: usize,
        generation: u64,
        group: usize,
        f: impl FnOnce(&mut kontra_engine::Group),
    ) {
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let Some(mut plan) = p.plan.as_deref().cloned() else {
            return;
        };
        let Some(g) = plan.groups.get_mut(group) else {
            return;
        };
        f(g);
        let group_copy = g.clone();
        let plan_arc = Arc::new(plan);
        p.plan = Some(Arc::clone(&plan_arc));
        self.send(Command::SwapGroup(Box::new(GroupSwap {
            part,
            generation,
            group,
            replacement: Some(Box::new(group_copy)),
        })));
        self.send_plan_swap(part, generation, plan_arc, Box::default(), None);
    }

    fn mutate_plan_structural(&mut self, part: usize, generation: u64, f: impl FnOnce(&mut Plan)) {
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let Some(mut plan) = p.plan.as_deref().cloned() else {
            return;
        };
        f(&mut plan);
        let plan_arc = Arc::new(plan);
        p.plan = Some(Arc::clone(&plan_arc));
        self.send_plan_swap(part, generation, plan_arc, Box::default(), None);
    }

    fn recompile_script_slot(&mut self, part: usize, generation: u64, slot: u8) {
        let idx = usize::from(slot);
        let (lang, source, mut plan) = {
            let Some(Some(p)) = self.parts.get_mut(part) else {
                return;
            };
            let Some(plan) = p.plan.as_deref().cloned() else {
                return;
            };
            let lang = p
                .editor_state
                .script_languages
                .get(idx)
                .cloned()
                .unwrap_or_else(|| "KSP".to_owned());
            let source = p
                .editor_state
                .script_sources
                .get(idx)
                .cloned()
                .unwrap_or_default();
            (lang, source, plan)
        };

        let mut compiled_lua_runtime: Option<Arc<kontra_lua::RuntimeChannel>> = None;
        let compiled_result: Result<(kontra_engine::ScriptPlan, Vm), Vec<(u32, String)>> =
            if lang.eq_ignore_ascii_case("Luau") || lang.eq_ignore_ascii_case("Lua") {
                match kontra_lua::compile(&source, &[], &[]) {
                    Ok(mut compiled) => {
                        let rt_ch = compiled.enable_runtime();
                        let wants_midi_in = compiled.callbacks.midi_in;
                        let mut planned = crate::script::lua_plan(compiled);
                        if wants_midi_in {
                            planned.callbacks.midi_in = Some(kontra_lua::Callbacks::MIDI_IN);
                        }
                        let vm = Vm::new(
                            &planned.program,
                            planned.coroutines,
                            planned.foreign.as_ref(),
                        );
                        compiled_lua_runtime = Some(rt_ch);
                        Ok((planned, vm))
                    }
                    Err(e) => Err(vec![(1, e.to_string())]),
                }
            } else {
                match kontra_ksp::compile(&source, &[]) {
                    Ok(compiled) => {
                        let planned = crate::script::plan(&compiled, &[], &[]);
                        let vm = Vm::new(&planned.program, planned.coroutines, None);
                        Ok((planned, vm))
                    }
                    Err(e) => {
                        let line = line_of_offset(&source, e.span.start as usize);
                        Err(vec![(line, e.message)])
                    }
                }
            };

        match compiled_result {
            Ok((planned, vm)) => {
                if let Some(cell) = plan.scripts.get_mut(idx) {
                    *cell = planned;
                } else {
                    while plan.scripts.len() < idx {
                        let empty = kontra_ksp::compile("on init\nend on\n", &[])
                            .map(|c| crate::script::plan(&c, &[], &[]))
                            .unwrap_or_else(|_| planned.clone());
                        plan.scripts.push(empty);
                    }
                    plan.scripts.push(planned);
                }
                let plan_arc = Arc::new(plan);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.plan = Some(Arc::clone(&plan_arc));
                    if let Some(d) = p.editor_state.script_diagnostics.get_mut(idx) {
                        d.clear();
                    }
                    p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
                }
                if let Some(rt_ch) = compiled_lua_runtime {
                    if let (Some(rt), Some(flags)) = (
                        self.lua_runtime.get_mut(part),
                        self.channels.lua_midi_flags.get(part),
                    ) {
                        rt.replace_slot_channel(usize::from(slot), rt_ch, Arc::clone(flags));
                    }
                    self.send(Command::SwapScript(Box::new(ScriptSwap {
                        part,
                        generation,
                        slot,
                        plan: plan_arc,
                        vm: Some(vm),
                    })));
                    self.send(Command::Widget {
                        part,
                        generation,
                        ui_seq: 0,
                        slot,
                        n: kontra_lua::LOAD_INTO_SLOT_WIDGET,
                        value: (part + 1) as f64,
                        cell: None,
                        continuous: false,
                        mouse: 0,
                    });
                } else {
                    if let Some(rt) = self.lua_runtime.get_mut(part) {
                        rt.remove_slot_channel(usize::from(slot));
                    }
                    self.send(Command::SwapScript(Box::new(ScriptSwap {
                        part,
                        generation,
                        slot,
                        plan: plan_arc,
                        vm: Some(vm),
                    })));
                }
            }
            Err(diags) => {
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    if let Some(d) = p.editor_state.script_diagnostics.get_mut(idx) {
                        *d = diags;
                    }
                    p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
                }
            }
        }
    }

    pub(super) fn request_edit_frame(&mut self, part: usize) {
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let Some(mut frame) = p.editor_state.edit_spare.take() else {
            return;
        };
        frame.part = part;
        frame.generation = p.script.generation;
        frame.filled = false;
        self.edit_reads_sent += 1;
        self.send(Command::ReadEdit(frame));
    }

    /// Drains returned live `EditFrame`s and retired structural swaps on control
    /// thread, and requests fresh readbacks whenever `ui_epoch` moved or edits landed.
    pub(super) fn pump_edit_frames(&mut self) {
        while self.channels.retired_groups.recv().is_some() {}
        while self.channels.retired_scripts.recv().is_some() {}
        while self.channels.retired_racks.recv().is_some() {}
        while let Some(frame) = self.channels.edit_frames.recv() {
            let part = frame.part;
            if let Some(Some(p)) = self.parts.get_mut(part) {
                if p.script.generation == frame.generation && frame.filled {
                    p.editor_state.edit_epoch_seen =
                        p.editor_state.edit_epoch_seen.max(frame.ui_epoch);
                    p.editor_state.edit_dirty = false;
                    let changed = p
                        .editor_state
                        .edit_frame
                        .as_deref()
                        .is_none_or(|prev| edit_frame_changed(prev, &frame));
                    let old = p.editor_state.edit_frame.replace(frame);
                    p.editor_state.edit_spare = old;
                    if changed {
                        p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
                    }
                } else {
                    p.editor_state.edit_spare = Some(frame);
                }
            }
        }
        if !self.edit_open || self.interfaces == crate::view::Interfaces::Hidden {
            return;
        }
        let mut to_read = Vec::new();
        for (part, slot) in self.parts.iter().enumerate() {
            let Some(p) = slot.as_ref() else { continue };
            if p.editor_state.edit_spare.is_none() {
                continue;
            }
            let audio_epoch = self
                .channels
                .ui_epochs
                .get(part)
                .map_or(0, |a| a.load(Ordering::Acquire));
            let epoch_moved = audio_epoch != 0 && audio_epoch != p.editor_state.edit_epoch_seen;
            let never_filled = p.editor_state.edit_frame.as_ref().is_none_or(|f| !f.filled);
            if p.editor_state.edit_dirty || p.script.look_needed || epoch_moved || never_filled {
                to_read.push(part);
            }
        }
        for part in to_read {
            self.request_edit_frame(part);
        }
    }

    /// Projects the full, live, script-connected [`EditorSnapshot`] for `part`.
    #[must_use]
    pub(super) fn build_editor_snapshot(&self, part: usize) -> Option<EditorSnapshot> {
        let p = self.parts.get(part)?.as_ref()?;
        let h = &p.editor_state.history;
        let es = &p.editor_state;
        let frame = es.edit_frame.as_deref().filter(|f| f.filled);
        let sr = frame.map_or(self.rate.max(1), |f| f.rate.max(1)) as f32;

        let mut snap = EditorSnapshot {
            part: u8::try_from(part).unwrap_or(0),
            library_name: p.name.clone(),
            format_tag: es.format_tag.clone(),
            active_voices: frame.map_or(0, |f| f.active_voices),
            instrument_volume_db: frame.map_or(0.0, |f| gain_to_db(f.instrument[0])),
            instrument_pan: frame.map_or(0.0, |f| f.instrument[1]),
            instrument_tune_semitones: frame.map_or(0.0, |f| f.instrument[2]),
            available_effects: crate::kinds::all()
                .iter()
                .map(|k| k.name.to_owned())
                .collect(),
            mpe_curve: es.mpe_curve,
            can_undo: h.can_undo(),
            can_redo: h.can_redo(),
            undo_label: h.undo_label().to_owned(),
            redo_label: h.redo_label().to_owned(),
            ab_original: h.is_ab_original(),
            delta_count: h.delta_count(),
            override_count: es.overrides.count(),
            revision: es.revision,
            ..EditorSnapshot::default()
        };

        if let Some(plan) = p.plan.as_deref() {
            // Buses
            snap.buses = plan
                .buses
                .iter()
                .enumerate()
                .map(|(bi, b)| {
                    let live = frame.and_then(|f| f.buses.get(bi));
                    let gain = live.map_or(b.gain, |l| l.gain);
                    let pan = live.map_or(b.pan, |l| l.pan);
                    let muted = live.is_some_and(|l| l.muted);
                    let sends = b
                        .sends
                        .iter()
                        .enumerate()
                        .map(|(si, s)| {
                            let lvl = live
                                .and_then(|l| {
                                    (si < usize::from(l.send_count))
                                        .then(|| l.sends.get(si).copied())
                                        .flatten()
                                })
                                .unwrap_or(s.level);
                            let dest_name = plan
                                .buses
                                .get(s.bus)
                                .map_or_else(|| format!("Send {}", si + 1), |db| db.name.clone());
                            (si as u8, dest_name, gain_to_db(lvl))
                        })
                        .collect();
                    EditorBus {
                        index: bi,
                        name: if b.name.is_empty() {
                            if bi == 0 {
                                "Main".to_owned()
                            } else {
                                format!("Bus {}", bi + 1)
                            }
                        } else {
                            b.name.clone()
                        },
                        volume_db: gain_to_db(gain),
                        pan,
                        muted,
                        solo: false,
                        sends,
                    }
                })
                .collect();

            // Groups (single O(Z) histogram instead of O(G × Z) per-group zone scans)
            let mut zone_counts = vec![0usize; plan.groups.len()];
            for z in &plan.zones {
                if let Some(slot) = zone_counts.get_mut(z.group as usize) {
                    *slot += 1;
                }
            }
            snap.groups = plan
                .groups
                .iter()
                .enumerate()
                .map(|(gi, g)| {
                    let live = frame.and_then(|f| f.groups.get(gi));
                    let mode = if g.oscillator.is_some() {
                        "Oscillator"
                    } else if g.wavetable.is_some() {
                        "Wavetable"
                    } else if g.granular.is_some() {
                        "Granular"
                    } else if g.speed.is_some() {
                        "Time Stretch"
                    } else {
                        "Sampler"
                    };
                    let frames_to_ms = |fr: u32| (fr as f32 / sr) * 1000.0;
                    let envelope = live.map_or(
                        EditorEnvelope {
                            attack_ms: frames_to_ms(g.envelope.attack),
                            hold_ms: frames_to_ms(g.envelope.hold),
                            decay_ms: frames_to_ms(g.envelope.decay),
                            sustain: g.envelope.sustain,
                            release_ms: frames_to_ms(g.envelope.release),
                        },
                        |l| EditorEnvelope {
                            attack_ms: frames_to_ms(l.env_frames[0]),
                            hold_ms: frames_to_ms(l.env_frames[1]),
                            decay_ms: frames_to_ms(l.env_frames[2]),
                            sustain: l.env_sustain,
                            release_ms: frames_to_ms(l.env_frames[3]),
                        },
                    );
                    let lfos = if let Some(l) = live {
                        l.lfos
                            .iter()
                            .take(usize::from(l.lfo_count))
                            .enumerate()
                            .map(|(li, &x)| EditorLfo {
                                index: li,
                                wave: x.wave,
                                wave_name: LFO_WAVE_NAMES
                                    .get(usize::from(x.wave))
                                    .copied()
                                    .unwrap_or("Sine")
                                    .to_owned(),
                                rate_hz: x.rate_hz,
                                fade_ms: x.fade_ms,
                                phase: x.phase,
                                free_clock: x.free_clock,
                                synced: x.synced,
                            })
                            .collect()
                    } else {
                        g.lfos
                            .iter()
                            .enumerate()
                            .map(|(li, x)| EditorLfo {
                                index: li,
                                wave: kontra_engine::edit::wave_to_code(&x.wave),
                                wave_name: LFO_WAVE_NAMES
                                    .get(usize::from(kontra_engine::edit::wave_to_code(&x.wave)))
                                    .copied()
                                    .unwrap_or("Sine")
                                    .to_owned(),
                                rate_hz: kontra_engine::edit::rate_to_hz(x.rate, 120.0),
                                fade_ms: x.fade_ms,
                                phase: x.phase,
                                free_clock: matches!(x.clock, ir::Clock::Free),
                                synced: !matches!(x.rate, ir::Rate::Hz(_)),
                            })
                            .collect()
                    };
                    EditorGroup {
                        index: gi,
                        name: if g.name.is_empty() {
                            format!("Group {}", gi + 1)
                        } else {
                            g.name.clone()
                        },
                        zone_count: zone_counts.get(gi).copied().unwrap_or(0),
                        active_voices: live.map_or(0, |l| l.active_voices),
                        bus: live.map_or(g.bus, |l| usize::from(l.bus)),
                        source_mode: mode.to_owned(),
                        keytrack: live.map_or(g.keytrack as f32, |l| l.keytrack),
                        speed: live.map_or(g.speed.unwrap_or(1.0), |l| l.speed),
                        muted: live.map_or(g.muted, |l| l.muted),
                        solo: es.group_solos.get(gi).copied().unwrap_or(false),
                        purged: live.map_or(g.purged, |l| l.purged),
                        volume_db: gain_to_db(live.map_or(g.level.gain, |l| l.gain)),
                        pan: live.map_or(g.level.pan, |l| l.pan),
                        tune_semitones: live.map_or(g.level.tune as f32, |l| l.tune),
                        start_rule_summary: if g.release_trigger {
                            "Release".to_owned()
                        } else {
                            "Always".to_owned()
                        },
                        fired_last_note: live.is_some_and(|l| l.active_voices > 0),
                        ram_bytes: 0,
                        envelope,
                        lfos,
                    }
                })
                .collect();

            // Zones
            snap.zones = plan
                .zones
                .iter()
                .enumerate()
                .map(|(zi, z)| {
                    let lp = z.region.loops.as_deref().and_then(|l| l.first());
                    EditorZone {
                        group: z.group as usize,
                        index: zi,
                        sample_name: format!("Zone {}", zi + 1),
                        key_lo: *z.keys.start(),
                        key_hi: *z.keys.end(),
                        vel_lo: *z.velocities.start(),
                        vel_hi: *z.velocities.end(),
                        root: z.root,
                        volume_db: gain_to_db(z.gain),
                        pan: z.pan,
                        tune_semitones: z.tune as f32,
                        reverse: z.region.reverse,
                        start: z.region.start as u32,
                        end: z.region.end as u32,
                        loop_start: lp.map_or(0, |l| l.start as u32),
                        loop_end: lp.map_or(0, |l| l.end as u32),
                        loop_crossfade: lp.map_or(0, |l| l.crossfade as u32),
                        purged: z.gain <= 1e-6,
                        peaks: Vec::new(),
                    }
                })
                .collect();

            // Effects (from live EditFrame when available, else reflected directly from Plan!)
            if let Some(f) = frame {
                snap.effects = f
                    .effects
                    .iter()
                    .map(|e| {
                        let rack = rack_at_to_editor(e.rack);
                        let params = e
                            .params
                            .iter()
                            .take(usize::from(e.param_count))
                            .map(|&p_live| EditorParam {
                                id: p_live.id,
                                name: p_live.name.to_owned(),
                                norm: p_live.norm,
                                default_norm: p_live.default_norm,
                                display: p_live.unit.format(p_live.phys),
                                pinned: false,
                            })
                            .collect();
                        EditorEffectSlot {
                            rack,
                            slot: e.slot,
                            kind: e.kind_name.to_owned(),
                            empty: !e.present,
                            bypassed: e.bypass,
                            params,
                        }
                    })
                    .collect();
            } else {
                let mut push_plan_slot = |rack: EditorRack, slot: u8, eff: Option<&ir::Effect>| {
                    let mut params = Vec::new();
                    let (kind, empty, bypassed) = if let Some(e) = eff {
                        let mut buf =
                            [kontra_engine::edit::EditParamLive::default(); MAX_EFFECT_PARAMS];
                        let cnt = reflect_effect_params(e, &mut buf);
                        for p_live in buf.iter().take(usize::from(cnt)) {
                            params.push(EditorParam {
                                id: p_live.id,
                                name: p_live.name.to_owned(),
                                norm: p_live.norm,
                                default_norm: p_live.default_norm,
                                display: ParamUnit::format(p_live.unit, p_live.phys),
                                pinned: false,
                            });
                        }
                        (effect_kind_name(&e.kind).to_owned(), false, e.bypass)
                    } else {
                        (String::new(), true, false)
                    };
                    snap.effects.push(EditorEffectSlot {
                        rack,
                        slot,
                        kind,
                        empty,
                        bypassed,
                        params,
                    });
                };
                for (gi, g) in plan.groups.iter().enumerate() {
                    for (s, e) in g.inserts.iter().enumerate().take(8) {
                        push_plan_slot(EditorRack::Group(gi), s as u8, e.as_ref());
                    }
                }
                for (s, e) in plan.inserts.iter().enumerate().take(8) {
                    push_plan_slot(EditorRack::Inserts, s as u8, e.as_ref());
                }
                for (s, e) in plan.sends.iter().enumerate().take(8) {
                    push_plan_slot(EditorRack::Sends, s as u8, e.as_ref());
                }
                for (s, e) in plan.main.iter().enumerate().take(8) {
                    push_plan_slot(EditorRack::Main, s as u8, e.as_ref());
                }
                for (bi, b) in plan.buses.iter().enumerate() {
                    for (s, e) in b.inserts.iter().enumerate().take(8) {
                        push_plan_slot(EditorRack::Bus(bi), s as u8, e.as_ref());
                    }
                }
            }

            // Modulation Routes
            for (gi, g) in plan.groups.iter().enumerate() {
                for (ri, m) in g.mods.iter().enumerate() {
                    let live = frame.and_then(|f| {
                        f.mod_routes
                            .iter()
                            .find(|r| usize::from(r.group) == gi && usize::from(r.route) == ri)
                    });
                    snap.mod_routes.push(EditorModRoute {
                        index: ri,
                        group: gi,
                        source: format_mod_source(&m.route.source),
                        target: format_mod_target(&m.route.target),
                        depth: live.map_or(m.route.depth, |l| l.depth),
                        bypassed: live.map_or(m.bypass, |l| l.bypassed),
                        telemetry_slot: None,
                        script_driven: matches!(m.route.source, ir::Source::Script(_)),
                    });
                }
            }

            // Script Slots
            let script_len = plan.scripts.len().max(es.script_sources.len());
            for si in 0..script_len {
                let live = frame.and_then(|f| f.scripts.get(si));
                let default_lang = plan
                    .scripts
                    .get(si)
                    .map_or("KSP", |s| if s.foreign.is_some() { "Luau" } else { "KSP" });
                snap.scripts.push(EditorScriptSlot {
                    slot: si as u8,
                    name: es
                        .script_names
                        .get(si)
                        .cloned()
                        .unwrap_or_else(|| format!("Slot {}", si + 1)),
                    language: es
                        .script_languages
                        .get(si)
                        .cloned()
                        .unwrap_or_else(|| default_lang.to_owned()),
                    bypassed: live.is_some_and(|l| l.bypassed),
                    runs: live.map_or(0, |l| l.runs),
                    faults: live.map_or(0, |l| l.faults),
                    last_message: live
                        .map(|l| l.last_message.as_str().to_owned())
                        .unwrap_or_default(),
                    source: es.script_sources.get(si).cloned().unwrap_or_default(),
                    diagnostics: es.script_diagnostics.get(si).cloned().unwrap_or_default(),
                    cpu_us: 0.0,
                });
            }
        }
        Some(snap)
    }
}

/// Returns `true` when two live audio `EditFrame` readbacks differ in any
/// editor-visible field (ignoring `ui_epoch` and pure script-run counter churn
/// so no-op timer ticks never force an `EditorSnapshot` rebuild).
fn edit_frame_changed(
    old: &kontra_engine::edit::EditFrame,
    new: &kontra_engine::edit::EditFrame,
) -> bool {
    if old.rate != new.rate
        || old.active_voices != new.active_voices
        || old.instrument != new.instrument
        || old.buses != new.buses
        || old.groups != new.groups
        || old.effects != new.effects
        || old.mod_routes != new.mod_routes
        || old.scripts.len() != new.scripts.len()
    {
        return true;
    }
    old.scripts.iter().zip(&new.scripts).any(|(a, b)| {
        a.slot != b.slot
            || a.bypassed != b.bypassed
            || a.faults != b.faults
            || a.last_message.as_str() != b.last_message.as_str()
    })
}

#[cfg(test)]
mod format_tag_tests {
    use super::detect_format_tag;
    use std::path::Path;

    #[test]
    fn detect_format_tag_recognizes_toontrack_extensions_virtual_paths_and_hydrogen() {
        let plan = kontra_engine::Plan::new(Vec::new(), 64);
        for p in [
            "Kit.s20",
            "Kit.sd3p",
            "Kit.s3p",
            "Mix.s3m",
            "Pop.ezd",
            "Pop.ezp",
            "SL-Avatar/compoundpresetconf/Avatar Natural",
            "SL-Avatar/compoundpresetconf/2.0 Kit",
            "CombinedPresets/SL-Avatar/Bulb Pack/Tight",
            "SL-SD3_Electronic/Configs/SD3 Electronic",
        ] {
            assert_eq!(
                detect_format_tag(Some(Path::new(p)), &plan),
                "Toontrack",
                "{p}"
            );
        }
        for p in ["GMRock.h2drumkit", "LooseKit/drumkit.xml"] {
            assert_eq!(
                detect_format_tag(Some(Path::new(p)), &plan),
                "Hydrogen",
                "{p}"
            );
        }
    }
}
