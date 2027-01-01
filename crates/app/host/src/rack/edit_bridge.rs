//! Unified Editor Mode host bridge:
//! - Lockstep `Part.plan` + `Engine` synchronization (zero split-brain drift on `SwapGroup`)
//! - Lossless `BeforeSnapshot` capture & Undo/Redo backed by `moose_core::undo::History`
//! - Real A/B Original-vs-Edited compare backed by `moose_core::compare::Compare`
//! - Real atomic `.kontra.delta` persistence (`moose_core::file::write`)
//! - Scratch authoring CRUD (`create_empty_instrument`, groups, zones, buses, LFOs, macros, slices)
//! - Semantic-ID DAW automation dispatch (`apply_semantic_param`)
//! - Cached waveform peak envelopes (`Arc<[f32]>`) & zero-crossing loop snap

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use kontra_engine::edit::{
    EditParamLive, MAX_EFFECT_PARAMS, MAX_GROUP_LFOS, ParamTaper, apply_effect_param_norm,
    apply_group_live_edit, code_to_wave, db_to_gain, drive_transfer, effect_kind_name,
    follows_tempo, gain_to_db, reflect_effect_params, wave_to_code,
};
use kontra_engine::{
    Ahdsr, Callbacks, Controls, EffectRequest, Engine, EnginePars, Executable, Prepared,
    PreparedRacks, Region, ScriptPlan, Zone, ir,
};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBandShape, EditorBus, EditorCurveKnot, EditorEffectSlot,
    EditorEnvelope, EditorFilterShape, EditorGroup, EditorLfo, EditorMacro, EditorMacroBinding,
    EditorModEnvelope, EditorModRoute, EditorParam, EditorPass, EditorRack, EditorScriptSlot,
    EditorShape, EditorSnapshot, EditorTaper, EditorZone, EffectMeterSample, LoopMode,
};
use kontra_stream::BlobKey;

use crate::edit::{
    AbSnapshot, BeforeSnapshot, SavedZoneSnapshot, ScriptBindings, auto_map_filenames,
    default_delta_path, read_delta_patch, snap_to_zero_crossing, write_delta_patch,
};

use super::command::{Command, GroupSwap, ScriptSwap};
use super::{Mix, Part, Plan, Rack, ScriptState};

mod scripts;

// Structural deletion renumbers bus/group racks and each affected bus's sends.
// Remap from the old plan before applying any edits to the replacement.
fn mixer_after_removal(
    p: &Part,
    group: Option<usize>,
    bus: Option<usize>,
) -> Vec<crate::state::MixerEdit> {
    use crate::state::{MixerEdit as E, SavedRack};
    let mut edits = p.mixer.edits().to_vec();
    edits.retain_mut(|edit| {
        if let (
            Some(removed),
            E::BusSend {
                bus: source, send, ..
            },
        ) = (bus, &mut *edit)
        {
            let Some(b) = p
                .plan
                .as_ref()
                .and_then(|plan| plan.buses.get(usize::from(*source)))
            else {
                return false;
            };
            if b.sends
                .get(usize::from(*send))
                .is_none_or(|s| s.bus == removed)
            {
                return false;
            }
            *send = b
                .sends
                .iter()
                .take(usize::from(*send))
                .filter(|s| s.bus != removed)
                .count() as u8;
        }
        match edit {
            E::Volume { bus: i, .. }
            | E::Pan { bus: i, .. }
            | E::BusSend { bus: i, .. }
            | E::Mute { bus: i, .. }
            | E::Solo { bus: i, .. }
            | E::Output { bus: i, .. }
            | E::Mode { bus: i, .. } => {
                let Some(removed) = bus else { return true };
                let old = usize::from(*i);
                *i -= u16::from(old > removed);
                old != removed
            }
            E::Bypass { rack, .. }
            | E::SlotSend { rack, .. }
            | E::SlotParam { rack, .. }
            | E::Empty { rack, .. }
            | E::Kind { rack, .. } => match (rack, group, bus) {
                (SavedRack::Group(i), Some(removed), _) => {
                    let old = *i as usize;
                    *i -= u32::from(old > removed);
                    old != removed
                }
                (SavedRack::Bus(i), _, Some(removed)) => {
                    let old = usize::from(*i) + 1; // Rack zero is IR bus one.
                    *i -= u8::from(old > removed);
                    old != removed
                }
                _ => true,
            },
        }
    });
    edits
}

const MAX_GROUP_ENVELOPES: usize = 16;

const LFO_WAVE_NAMES: [&str; 10] = [
    "Sine",
    "Triangle",
    "Saw",
    "Ramp",
    "Square",
    "Random",
    "Multi",
    "Chaos",
    "Curve",
    "Smooth Rnd",
];

fn ahdsr_ms_to_breakpoints(
    attack_ms: f32,
    hold_ms: f32,
    decay_ms: f32,
    sustain: f32,
    release_ms: f32,
) -> ir::Breakpoints {
    let clamp_ms = |ms: f32, max: f32| {
        if ms.is_finite() {
            ms.clamp(0.0, max)
        } else {
            0.0
        }
    };
    let sus = if sustain.is_finite() {
        sustain.clamp(0.0, 1.0)
    } else {
        1.0
    };
    ir::Breakpoints {
        start: 0.0,
        points: vec![
            ir::Breakpoint {
                ms: clamp_ms(attack_ms, 5000.0),
                level: 1.0,
                curve: 0.0,
            },
            ir::Breakpoint {
                ms: clamp_ms(hold_ms, 5000.0),
                level: 1.0,
                curve: 0.0,
            },
            ir::Breakpoint {
                ms: clamp_ms(decay_ms, 8000.0),
                level: sus,
                curve: 0.0,
            },
            ir::Breakpoint {
                ms: clamp_ms(release_ms, 8000.0),
                level: 0.0,
                curve: 0.0,
            },
        ],
        sustain: Some(2),
        loop_from: None,
        stages: true,
    }
}

fn ahdsr_frames_to_breakpoints(env: Ahdsr, rate: u32) -> ir::Breakpoints {
    let sr = rate.max(1) as f32;
    let to_ms = |frames: u32| (frames as f32 / sr) * 1000.0;
    ahdsr_ms_to_breakpoints(
        to_ms(env.attack),
        to_ms(env.hold),
        to_ms(env.decay),
        env.sustain,
        to_ms(env.release),
    )
}

fn is_editable_ahdsr(bp: &ir::Breakpoints) -> bool {
    bp.stages && bp.points.len() == 4 && bp.sustain == Some(2) && bp.loop_from.is_none()
}

fn breakpoints_matches_ahdsr(bp: &ir::Breakpoints, env: Ahdsr, rate: u32) -> bool {
    if !is_editable_ahdsr(bp) {
        return false;
    }
    let [a, h, d, r] = bp.points.as_slice() else {
        return false;
    };
    let sr = rate.max(1) as f32;
    let to_ms = |frames: u32| (frames as f32 / sr) * 1000.0;
    (a.ms - to_ms(env.attack)).abs() <= 1.5
        && (h.ms - to_ms(env.hold)).abs() <= 1.5
        && (d.ms - to_ms(env.decay)).abs() <= 1.5
        && (d.level - env.sustain).abs() <= 2e-3
        && (r.ms - to_ms(env.release)).abs() <= 1.5
}

fn breakpoints_to_editor_mod_env(index: usize, bp: &ir::Breakpoints) -> EditorModEnvelope {
    let editable = is_editable_ahdsr(bp);
    let kind_label = if editable {
        "AHDSR".to_owned()
    } else if bp.loop_from.is_some() {
        "Looped".to_owned()
    } else if !bp.stages && bp.sustain.is_none() && bp.points.len() == 2 {
        "DBD".to_owned()
    } else if bp.stages && bp.sustain.is_none() {
        "AHD".to_owned()
    } else {
        format!("Flex ({} pts)", bp.points.len())
    };
    let envelope = if editable && let [a, h, d, r] = bp.points.as_slice() {
        EditorEnvelope {
            attack_ms: a.ms.max(0.0),
            hold_ms: h.ms.max(0.0),
            decay_ms: d.ms.max(0.0),
            sustain: d.level.clamp(0.0, 1.0),
            release_ms: r.ms.max(0.0),
        }
    } else {
        let attack_ms = bp.points.first().map_or(0.0, |p| p.ms.max(0.0));
        let hold_ms = bp.points.get(1).map_or(0.0, |p| p.ms.max(0.0));
        let sustain_idx = bp
            .sustain
            .unwrap_or_else(|| bp.points.len().saturating_sub(1));
        let decay_ms = bp.points.get(sustain_idx).map_or(0.0, |p| p.ms.max(0.0));
        let sustain = bp
            .sustain
            .and_then(|s| bp.points.get(s))
            .map_or(0.0, |p| p.level.clamp(0.0, 1.0));
        let release_ms = bp
            .sustain
            .and_then(|s| bp.points.get(s + 1))
            .map_or(0.0, |p| p.ms.max(0.0));
        EditorEnvelope {
            attack_ms,
            hold_ms,
            decay_ms,
            sustain,
            release_ms,
        }
    };
    EditorModEnvelope {
        index,
        envelope,
        editable_ahdsr: editable,
        kind_label,
    }
}

fn shift_bitmask_remove(mask: u32, idx: usize) -> u32 {
    if idx >= 32 {
        return mask;
    }
    let low_mask = if idx == 0 { 0 } else { (1u32 << idx) - 1 };
    let lo = mask & low_mask;
    let hi = (mask >> 1) & !low_mask;
    lo | hi
}

fn remap_source_for_removed_lfo(src: &mut ir::Source, removed: u8, dead_shapers: &[bool]) -> bool {
    match src {
        ir::Source::Lfo(n) if *n == removed => false,
        ir::Source::Lfo(n) if *n > removed => {
            *n -= 1;
            true
        }
        ir::Source::Shaped(s) if dead_shapers.get(usize::from(*s)).copied().unwrap_or(false) => {
            false
        }
        _ => true,
    }
}

fn remap_source_for_removed_env(src: &mut ir::Source, removed: u8, dead_shapers: &[bool]) -> bool {
    match src {
        ir::Source::Envelope(n) if *n == removed => false,
        ir::Source::Envelope(n) if *n > removed => {
            *n -= 1;
            true
        }
        ir::Source::Shaped(s) if dead_shapers.get(usize::from(*s)).copied().unwrap_or(false) => {
            false
        }
        _ => true,
    }
}

/// Removes `g.lfos[lfo]`, shifts `lfo_oneshot_mask`, prunes routes referencing the deleted LFO,
/// and shifts higher LFO indices down by 1 across `mods` and `shapers`.
/// Returns whether any removed route targeted `ParamAddr::SampleStart`.
fn remove_lfo_and_remap_group(g: &mut kontra_engine::Group, lfo: usize) -> bool {
    if lfo >= g.lfos.len() {
        return false;
    }
    let Ok(removed) = u8::try_from(lfo) else {
        return false;
    };
    g.lfos.remove(lfo);
    g.lfo_oneshot_mask = shift_bitmask_remove(g.lfo_oneshot_mask, lfo);

    let dead_shapers: Vec<bool> = g
        .shapers
        .iter_mut()
        .map(|sh| match &mut sh.source {
            ir::Source::Lfo(n) if *n == removed => true,
            ir::Source::Lfo(n) if *n > removed => {
                *n -= 1;
                false
            }
            _ => false,
        })
        .collect();

    let mut touches_start = false;
    g.mods.retain_mut(|m| {
        let keep_src = remap_source_for_removed_lfo(&mut m.route.source, removed, &dead_shapers);
        let keep_tgt = match &mut m.route.target {
            ir::ParamAddr::LfoParam { lfo: n, .. } if *n == removed => false,
            ir::ParamAddr::LfoParam { lfo: n, .. } if *n > removed => {
                *n -= 1;
                true
            }
            ir::ParamAddr::RouteIntensity { of } | ir::ParamAddr::LegacyAddIntensity { of } => {
                remap_source_for_removed_lfo(of, removed, &dead_shapers)
            }
            _ => true,
        };
        let keep = keep_src && keep_tgt;
        if !keep && m.route.target == ir::ParamAddr::SampleStart {
            touches_start = true;
        }
        keep
    });
    g.refresh_mod_mask();
    touches_start
}

/// Removes `g.envelopes[env]` (`env >= 1`), shifts `env_tempo_sync_mask`, prunes routes
/// referencing the deleted envelope, and shifts higher envelope indices down by 1.
/// Returns whether any removed route targeted `ParamAddr::SampleStart`.
fn remove_env_and_remap_group(g: &mut kontra_engine::Group, env: usize) -> bool {
    if env == 0 || env >= g.envelopes.len() {
        return false;
    }
    let Ok(removed) = u8::try_from(env) else {
        return false;
    };
    g.envelopes.remove(env);
    g.env_tempo_sync_mask = shift_bitmask_remove(g.env_tempo_sync_mask, env);

    let dead_shapers: Vec<bool> = g
        .shapers
        .iter_mut()
        .map(|sh| match &mut sh.source {
            ir::Source::Envelope(n) if *n == removed => true,
            ir::Source::Envelope(n) if *n > removed => {
                *n -= 1;
                false
            }
            _ => false,
        })
        .collect();

    let mut touches_start = false;
    g.mods.retain_mut(|m| {
        let keep_src = remap_source_for_removed_env(&mut m.route.source, removed, &dead_shapers);
        let keep_tgt = match &mut m.route.target {
            ir::ParamAddr::EnvelopeStage {
                envelope: Some(n), ..
            }
            | ir::ParamAddr::FlexStageLevel { envelope: n, .. }
            | ir::ParamAddr::FlexStageTime { envelope: n, .. }
            | ir::ParamAddr::FlexStageSlope { envelope: n, .. }
                if *n == removed =>
            {
                false
            }
            ir::ParamAddr::EnvelopeStage {
                envelope: Some(n), ..
            }
            | ir::ParamAddr::FlexStageLevel { envelope: n, .. }
            | ir::ParamAddr::FlexStageTime { envelope: n, .. }
            | ir::ParamAddr::FlexStageSlope { envelope: n, .. }
                if *n > removed =>
            {
                *n -= 1;
                true
            }
            ir::ParamAddr::RouteIntensity { of } | ir::ParamAddr::LegacyAddIntensity { of } => {
                remap_source_for_removed_env(of, removed, &dead_shapers)
            }
            _ => true,
        };
        let keep = keep_src && keep_tgt;
        if !keep && m.route.target == ir::ParamAddr::SampleStart {
            touches_start = true;
        }
        keep
    });
    g.refresh_mod_mask();
    touches_start
}

fn mseg_curve_to_editor_knots(curve: &ir::MsegCurve) -> Vec<EditorCurveKnot> {
    curve
        .as_slice()
        .iter()
        .map(|k| EditorCurveKnot {
            x: if k.x.is_finite() {
                k.x.clamp(0.0, 1.0)
            } else {
                0.0
            },
            y: if k.y.is_finite() {
                (k.y.clamp(-1.0, 1.0) * 0.5 + 0.5).clamp(0.0, 1.0)
            } else {
                0.5
            },
            tension: if k.tension.is_finite() {
                k.tension.clamp(-1.0, 1.0)
            } else {
                0.0
            },
            mode: k.mode.code(),
        })
        .collect()
}

fn editor_knots_to_mseg_curve(knots: &[EditorCurveKnot]) -> ir::MsegCurve {
    let mut buf = [ir::MsegKnot::default(); ir::MAX_MSEG_KNOTS];
    let count = knots.len().min(ir::MAX_MSEG_KNOTS);
    for (dst, src) in buf.iter_mut().zip(knots.iter().take(count)) {
        let x = if src.x.is_finite() {
            src.x.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let y = if src.y.is_finite() {
            (src.y.clamp(0.0, 1.0) * 2.0 - 1.0).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let tension = if src.tension.is_finite() {
            src.tension.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        *dst = ir::MsegKnot::new(x, y, tension, ir::MsegMode::from_code(src.mode));
    }
    ir::MsegCurve::from_knots(buf.get(..count).unwrap_or(&[]))
}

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

/// What an editor must know of `effect` besides its parameters to draw what it does.
fn effect_shape(kind: &ir::EffectKind) -> EditorShape {
    let band = |b: &ir::Bell| match b.shape {
        ir::Shape::Peak => EditorBandShape::Bell,
        ir::Shape::LowShelf => EditorBandShape::LowShelf,
        ir::Shape::HighShelf => EditorBandShape::HighShelf,
        ir::Shape::HighPass => EditorBandShape::HighPass,
        ir::Shape::LowPass => EditorBandShape::LowPass,
    };
    match kind {
        ir::EffectKind::Eq(bands) | ir::EffectKind::EqPass { bands, .. } => {
            EditorShape::Eq(bands.each_ref().map(band))
        }
        ir::EffectKind::Filter(f) => EditorShape::Filter(filter_shape(f)),
        ir::EffectKind::Shaper(_) => {
            drive_transfer(kind, 65).map_or(EditorShape::Plain, |c| EditorShape::Transfer(c.into()))
        }
        _ => EditorShape::Plain,
    }
}

/// A ladder is drawn as the plain filter with its response, slope and resonance.
fn filter_shape(f: &ir::Filter) -> EditorFilterShape {
    use ir::Ladder as L;
    let pass = match f.pass {
        ir::Pass::Low => EditorPass::Low,
        ir::Pass::High => EditorPass::High,
        ir::Pass::Band => EditorPass::Band,
        ir::Pass::Notch => EditorPass::Notch,
    };
    let Some(ladder) = f.ladder else {
        return EditorFilterShape {
            pass,
            stages: f.stages,
            damping: f.damping,
            band_2v1: f.band_2v1,
        };
    };
    // Poles 1, 2 and 4 are 0, 1 and 2 sections.
    let (pass, stages) = match ladder {
        L::OnePole => (pass, 0),
        L::ZeroDelay(taps) | L::Explicit { taps, .. } => match taps {
            1 => (EditorPass::Low, 0),
            2 => (EditorPass::Low, 1),
            3 | 4 => (EditorPass::Low, 2),
            5 => (EditorPass::High, 0),
            6 => (EditorPass::High, 1),
            7 | 8 => (EditorPass::High, 2),
            9 => (EditorPass::Band, 1),
            10 => (EditorPass::Band, 2),
            11 => (EditorPass::Notch, 1),
            _ => (EditorPass::Notch, 2),
        },
        L::SallenKey { morph, .. } if morph < 0.5 => (EditorPass::High, 1),
        L::SallenKey { .. } => (EditorPass::Low, 1),
        L::Monark { mode, .. } => match mode {
            ir::MonarkMode::Lp1 => (EditorPass::Low, 0),
            ir::MonarkMode::Lp2 => (EditorPass::Low, 1),
            ir::MonarkMode::Lp4 => (EditorPass::Low, 2),
            ir::MonarkMode::Bp => (EditorPass::Band, 1),
        },
        L::Ar {
            mode, pole_morph, ..
        } => (
            match mode {
                ir::ArMode::Low => EditorPass::Low,
                ir::ArMode::Band => EditorPass::Band,
                ir::ArMode::High => EditorPass::High,
            },
            if pole_morph < 0.5 { 1 } else { 2 },
        ),
        L::Daft | L::SimpleLpHp { .. } | L::DualSkf { .. } | L::SvDual { .. } => {
            (pass, f.stages.clamp(1, 2))
        }
    };
    let last = usize::from(f.stages.max(1)).saturating_sub(1).min(2);
    let k = f.damping.get(last).copied().unwrap_or(1.0);
    EditorFilterShape {
        pass,
        stages,
        damping: if stages == 2 { [2.0, k, k] } else { [k; 3] },
        band_2v1: false,
    }
}

/// One reflected parameter as the editor takes it.
fn editor_param(live: &EditParamLive, pinned: bool) -> EditorParam {
    EditorParam {
        id: live.id,
        name: live.name.to_owned(),
        norm: live.norm,
        default_norm: live.default_norm,
        display: live.unit.format(live.phys),
        pinned,
        phys: live.phys,
        taper: match live.taper {
            ParamTaper::Unit => EditorTaper::Unit,
            ParamTaper::Linear(lo, hi) => EditorTaper::Linear { lo, hi },
            ParamTaper::Log(lo, hi) => EditorTaper::Log { lo, hi },
        },
    }
}

fn mod_addr_insert(addr: &ir::ParamAddr) -> Option<u8> {
    match *addr {
        ir::ParamAddr::FilterCutoff { insert }
        | ir::ParamAddr::FilterResonance { insert }
        | ir::ParamAddr::EqBandGain { insert, .. }
        | ir::ParamAddr::EffectParam { insert, .. } => Some(insert),
        _ => None,
    }
}

fn remap_mod_addr_insert(addr: &mut ir::ParamAddr, from: u8, to: u8) {
    let swap_slot = |slot: &mut u8| {
        if *slot == from {
            *slot = to;
        } else if *slot == to {
            *slot = from;
        }
    };
    match addr {
        ir::ParamAddr::FilterCutoff { insert }
        | ir::ParamAddr::FilterResonance { insert }
        | ir::ParamAddr::EqBandGain { insert, .. }
        | ir::ParamAddr::EffectParam { insert, .. } => swap_slot(insert),
        _ => {}
    }
}

const fn default_script_language() -> &'static str {
    #[cfg(feature = "compat")]
    {
        "KSP"
    }
    #[cfg(not(feature = "compat"))]
    {
        "Luau"
    }
}

fn empty_inert_script_plan() -> ScriptPlan {
    ScriptPlan {
        executable: Executable::default(),
        callbacks: Callbacks::default(),
        coroutines: 0,
        data: Vec::new(),
        text_data: Vec::new(),
        source_folder: None,
        library_folder: None,
        rc_folder: None,
        factory_folder: None,
        restore: Vec::new(),
        restore_texts: Vec::new(),
        controls: Controls::default(),
        module_pars: EnginePars::default(),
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

fn mpe_curve_table(points: [f32; 5]) -> Vec<f32> {
    const TABLE_LEN: usize = 65;
    let mut table = Vec::with_capacity(TABLE_LEN);
    for i in 0..TABLE_LEN {
        let u = i as f32 / (TABLE_LEN - 1) as f32;
        let scaled = u * 4.0;
        let seg = (scaled.floor() as usize).min(3);
        let frac = scaled - seg as f32;
        let p0 = points.get(seg).copied().unwrap_or(0.0);
        let p1 = points.get(seg + 1).copied().unwrap_or(p0);
        let v = p0 + (p1 - p0) * frac;
        table.push(v.clamp(0.0, 1.0));
    }
    table
}

fn parse_mod_source(name: &str) -> Option<ir::Source> {
    let trimmed = name.trim();
    match trimmed {
        "Velocity" => Some(ir::Source::Velocity),
        "Release Vel" | "Release Velocity" => Some(ir::Source::ReleaseVelocity),
        "Mod Wheel (CC1)" | "CC1" | "CC 1" => Some(ir::Source::Controller(1)),
        "Aftertouch" | "Pressure" => Some(ir::Source::Pressure),
        "LFO 1" => Some(ir::Source::Lfo(0)),
        "LFO 2" => Some(ir::Source::Lfo(1)),
        "Amp Env" | "Envelope 1" => Some(ir::Source::Envelope(0)),
        "Key Position" | "Key Track" => Some(ir::Source::Key),
        "Pitch Bend" => Some(ir::Source::PitchBend),
        "MPE Slide (CC74)" | "Slide (CC74)" | "NoteExpr::Slide" | "NoteExpr::Brightness" => {
            Some(ir::Source::NoteExpr(ir::NoteExpr::Brightness))
        }
        "Random" => Some(ir::Source::Random { bipolar: false }),
        "Constant" => Some(ir::Source::Constant),
        _ => {
            if let Some(rest) = trimmed.strip_prefix("LFO ") {
                let n: u8 = rest.trim().parse().ok()?;
                return n.checked_sub(1).map(ir::Source::Lfo);
            }
            if let Some(rest) = trimmed
                .strip_prefix("Envelope ")
                .or_else(|| trimmed.strip_prefix("Env "))
            {
                let n: u8 = rest.trim().parse().ok()?;
                return n.checked_sub(1).map(ir::Source::Envelope);
            }
            if let Some(rest) = trimmed
                .strip_prefix("CC ")
                .or_else(|| trimmed.strip_prefix("CC"))
            {
                let cc: u8 = rest.trim().parse().ok()?;
                return (cc <= 127).then_some(ir::Source::Controller(cc));
            }
            None
        }
    }
}

fn normalize_fx_param_slug(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .replace(['-', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_")
}

/// Canonical `fx:<slot>:<slug>` parameter name matching `mod_link::effect_target` 1:1.
fn effect_param_slug(param: ir::EffectParam) -> &'static str {
    use ir::EffectParam as E;
    match param {
        E::Output => "output",
        E::Dry | E::CompressorMix => "mix",
        E::ShaperAmount | E::OverdriveDrive => "drive",
        E::ShaperLowpassHz => "tone_lp",
        E::ShaperWarmth => "warmth",
        E::ShaperRolloff => "rolloff",
        E::OverdriveTone => "tone",
        E::CompressorThreshold => "threshold",
        E::CompressorRatio => "ratio",
        E::CompressorAttack | E::TransientAttack => "attack",
        E::CompressorRelease | E::LimiterRelease => "release",
        E::CompressorMakeup => "makeup",
        E::CompressorKnee => "knee",
        E::TransientSustain => "sustain",
        E::TransientGain | E::FilterGain | E::CascadeGain => "gain",
        E::LimiterInput => "input",
        E::FormantTalk => "talk",
        E::FormantSharp => "sharp",
        E::FormantSize => "size",
        E::CrushRate | E::ModRate | E::ModBeats => "rate",
        E::CrushBits => "bits",
        E::CrushNoise => "noise",
        E::CrushNoiseTone => "noise_tone",
        E::ModPhase => "phase",
        E::PhaserExponent => "spread",
        E::PhaserFeedback => "feedback",
        E::ReverbSeconds => "decay",
        E::ReverbDamping | E::DelayDampingHz => "damping",
        E::ReverbStereo => "stereo",
        E::ReverbHighCut => "high_cut",
        E::ReverbPredelay => "pre_delay",
        E::DelayMs => "time",
        E::DelayLowCutHz => "low_cut",
        E::DelayShelfHz => "shelf_hz",
        E::DelayShelfDb => "shelf_db",
        E::FilterHz | E::ClockedCutoff => "cutoff",
        E::PrimaryResonance | E::FilterLastDamping | E::ClockedResonance => "resonance",
        E::FilterBandwidth => "bandwidth",
        E::FilterFm => "fm",
        E::FilterFeedback => "feedback",
        E::CascadeHz => "freq",
        E::StereoWidth => "width",
        E::StereoPan => "pan",
        E::WahPeakHz => "wah",
        E::SpectralMorphPos => "morph",
        E::SurroundX => "surround_x",
        E::SurroundY => "surround_y",
        E::SurroundDistance => "distance",
        E::SurroundAzimuth => "azimuth",
        E::EqPassHpHz | E::EqPassHpOctaves => "hp_freq",
        E::EqPassLpHz | E::EqPassLpOctaves => "lp_freq",
        E::BellOctaves(0) | E::BellHz(0) => "low_freq",
        E::BellOctaves(1) | E::BellHz(1) => "lomid_freq",
        E::BellOctaves(2) | E::BellHz(2) => "himid_freq",
        E::BellOctaves(3) | E::BellHz(3) => "high_freq",
        E::BellGain(0) => "low_gain",
        E::BellGain(1) => "lomid_gain",
        E::BellGain(2) => "himid_gain",
        E::BellGain(3) => "high_gain",
        E::BellQ(0) => "low_q",
        E::BellQ(1) => "lomid_q",
        E::BellQ(2) => "himid_q",
        E::BellQ(3) => "high_q",
        _ => "param",
    }
}

/// Resolves a `fx:<slot>:<param>` modulation target to `(ir::EffectParam, ir::RouteLaw, span)`.
fn parse_fx_mod_param(
    slug: &str,
    effect: Option<&ir::Effect>,
) -> Option<(ir::EffectParam, ir::RouteLaw, f32)> {
    use ir::{EffectKind as K, EffectParam as E, RouteLaw};
    let kind = effect.map(|e| &e.kind);
    let hit = match slug {
        "output" => (E::Output, RouteLaw::Linear, 1.0),
        "mix" | "dry" => {
            if matches!(kind, Some(K::Compressor(_) | K::Strip(_))) {
                (E::CompressorMix, RouteLaw::Linear, 1.0)
            } else {
                (E::Dry, RouteLaw::Linear, -1.0)
            }
        }
        "drive" => {
            if matches!(kind, Some(K::Overdrive(_))) {
                (E::OverdriveDrive, RouteLaw::Linear, 1.0)
            } else {
                (E::ShaperAmount, RouteLaw::Linear, 1.0)
            }
        }
        "tone_lp" => (E::ShaperLowpassHz, RouteLaw::Linear, 4000.0),
        "warmth" => (E::ShaperWarmth, RouteLaw::Linear, 1.0),
        "rolloff" => (E::ShaperRolloff, RouteLaw::Linear, 2.0),
        "tone" => (E::OverdriveTone, RouteLaw::Linear, 2.0),
        "threshold" => (E::CompressorThreshold, RouteLaw::Linear, 24.0),
        "ratio" => (E::CompressorRatio, RouteLaw::Linear, 8.0),
        "attack" => {
            if matches!(kind, Some(K::Transient(_))) {
                (E::TransientAttack, RouteLaw::Linear, 1.0)
            } else {
                (E::CompressorAttack, RouteLaw::Linear, 100.0)
            }
        }
        "release" => {
            if matches!(kind, Some(K::Limiter(_))) {
                (E::LimiterRelease, RouteLaw::Linear, 250.0)
            } else {
                (E::CompressorRelease, RouteLaw::Linear, 250.0)
            }
        }
        "makeup" => (E::CompressorMakeup, RouteLaw::Linear, 12.0),
        "knee" => (E::CompressorKnee, RouteLaw::Linear, 12.0),
        "sustain" => (E::TransientSustain, RouteLaw::Linear, 1.0),
        "gain" => match kind {
            Some(K::Transient(_)) => (E::TransientGain, RouteLaw::Linear, 12.0),
            Some(K::Cascade(_)) => (E::CascadeGain, RouteLaw::Linear, 12.0),
            _ => (E::FilterGain, RouteLaw::Linear, 12.0),
        },
        "input" => (E::LimiterInput, RouteLaw::Linear, 12.0),
        "talk" => (E::FormantTalk, RouteLaw::Linear, 1.0),
        "sharp" => (E::FormantSharp, RouteLaw::Linear, 1.0),
        "size" => (E::FormantSize, RouteLaw::Linear, 1.0),
        "rate" => {
            if matches!(kind, Some(K::Crush(_))) {
                (E::CrushRate, RouteLaw::Linear, 10_000.0)
            } else {
                (E::ModRate, RouteLaw::Linear, 5.0)
            }
        }
        "bits" => (E::CrushBits, RouteLaw::Linear, 8.0),
        "noise" => (E::CrushNoise, RouteLaw::Linear, 1.0),
        "noise_tone" => (E::CrushNoiseTone, RouteLaw::Linear, 1.0),
        "phase" => (E::ModPhase, RouteLaw::Linear, 1.0),
        "spread" => (E::PhaserExponent, RouteLaw::Linear, 1.0),
        "feedback" => {
            if matches!(kind, Some(K::Filter(_))) {
                (E::FilterFeedback, RouteLaw::Linear, 1.0)
            } else {
                (E::PhaserFeedback, RouteLaw::Linear, 0.9)
            }
        }
        "decay" => (E::ReverbSeconds, RouteLaw::Linear, 4.0),
        "damping" => {
            if matches!(kind, Some(K::Delay(_))) {
                (E::DelayDampingHz, RouteLaw::Linear, 4000.0)
            } else {
                (E::ReverbDamping, RouteLaw::Linear, 1.0)
            }
        }
        "stereo" => (E::ReverbStereo, RouteLaw::Linear, 1.0),
        "high_cut" => (E::ReverbHighCut, RouteLaw::Linear, 6000.0),
        "pre_delay" | "predelay" => (E::ReverbPredelay, RouteLaw::Linear, 100.0),
        "time" => (E::DelayMs, RouteLaw::Linear, 250.0),
        "low_cut" => (E::DelayLowCutHz, RouteLaw::Linear, 500.0),
        "shelf_hz" => (E::DelayShelfHz, RouteLaw::Linear, 2000.0),
        "shelf_db" => (E::DelayShelfDb, RouteLaw::Linear, 12.0),
        "cutoff" => {
            if matches!(kind, Some(K::Clocked(_))) {
                (E::ClockedCutoff, RouteLaw::Linear, 1.0)
            } else {
                (E::FilterHz, RouteLaw::Linear, 4000.0)
            }
        }
        "resonance" | "reso" => {
            if matches!(kind, Some(K::Clocked(_))) {
                (E::ClockedResonance, RouteLaw::Linear, 1.0)
            } else {
                (E::PrimaryResonance, RouteLaw::Linear, 1.0)
            }
        }
        "bandwidth" => (E::FilterBandwidth, RouteLaw::Linear, 1.0),
        "fm" => (E::FilterFm, RouteLaw::Linear, 1.0),
        "freq" => (E::CascadeHz, RouteLaw::Linear, 4000.0),
        "width" => (E::StereoWidth, RouteLaw::Linear, 1.0),
        "pan" => (E::StereoPan, RouteLaw::Linear, 1.0),
        "wah" | "peak" => (E::WahPeakHz, RouteLaw::Linear, 2000.0),
        "morph" => (E::SpectralMorphPos, RouteLaw::Linear, 1.0),
        "surround_x" => (E::SurroundX, RouteLaw::Linear, 1.0),
        "surround_y" => (E::SurroundY, RouteLaw::Linear, 1.0),
        "distance" => (E::SurroundDistance, RouteLaw::Linear, 1.0),
        "azimuth" => (E::SurroundAzimuth, RouteLaw::Linear, 180.0),
        "hp_freq" => (E::EqPassHpOctaves, RouteLaw::Linear, 4.0),
        "lp_freq" => (E::EqPassLpOctaves, RouteLaw::Linear, 4.0),
        "low_freq" | "b1_freq" => (E::BellOctaves(0), RouteLaw::Linear, 3.0),
        "lomid_freq" | "b2_freq" => (E::BellOctaves(1), RouteLaw::Linear, 3.0),
        "himid_freq" | "b3_freq" => (E::BellOctaves(2), RouteLaw::Linear, 3.0),
        "high_freq" | "b4_freq" => (E::BellOctaves(3), RouteLaw::Linear, 3.0),
        "low_gain" | "b1_gain" => (E::BellGain(0), RouteLaw::Linear, 12.0),
        "lomid_gain" | "b2_gain" => (E::BellGain(1), RouteLaw::Linear, 12.0),
        "himid_gain" | "b3_gain" => (E::BellGain(2), RouteLaw::Linear, 12.0),
        "high_gain" | "b4_gain" => (E::BellGain(3), RouteLaw::Linear, 12.0),
        "low_q" => (E::BellQ(0), RouteLaw::Linear, 4.0),
        "lomid_q" => (E::BellQ(1), RouteLaw::Linear, 4.0),
        "himid_q" => (E::BellQ(2), RouteLaw::Linear, 4.0),
        "high_q" => (E::BellQ(3), RouteLaw::Linear, 4.0),
        _ => return None,
    };
    Some(hit)
}

fn parse_mod_target(
    name: &str,
    inserts: Option<&[Option<ir::Effect>]>,
) -> Option<(ir::ParamAddr, ir::RouteLaw, f32)> {
    let trimmed = name.trim();
    match trimmed {
        "Volume" => {
            return Some((
                ir::ParamAddr::Volume,
                ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 }),
                1.0,
            ));
        }
        "Pitch" => return Some((ir::ParamAddr::Pitch, ir::RouteLaw::Linear, 12.0)),
        "Pan" => return Some((ir::ParamAddr::Pan, ir::RouteLaw::Linear, 1.0)),
        "Filter Cutoff" | "FilterCutoff" | "Filter 1 Cutoff" => {
            return Some((
                ir::ParamAddr::FilterCutoff { insert: 0 },
                ir::RouteLaw::Linear,
                1.0,
            ));
        }
        "Filter Resonance" | "Filter Reso" | "Filter 1 Reso" | "Filter 1 Resonance" => {
            return Some((
                ir::ParamAddr::FilterResonance { insert: 0 },
                ir::RouteLaw::Linear,
                1.0,
            ));
        }
        "Sample Start" => return Some((ir::ParamAddr::SampleStart, ir::RouteLaw::Linear, 1.0)),
        "Attack Time" | "Amp Attack" => {
            return Some((
                ir::ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage: ir::EnvStage::Attack,
                },
                ir::RouteLaw::Time(ir::TimeScale::Linear { power: 1 }),
                1.0,
            ));
        }
        "Decay Time" | "Amp Decay" => {
            return Some((
                ir::ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage: ir::EnvStage::Decay,
                },
                ir::RouteLaw::Time(ir::TimeScale::Linear { power: 1 }),
                1.0,
            ));
        }
        "Release Time" | "Amp Release" => {
            return Some((
                ir::ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage: ir::EnvStage::Release,
                },
                ir::RouteLaw::Time(ir::TimeScale::Linear { power: 1 }),
                1.0,
            ));
        }
        "LFO Rate" | "LFO 1 Rate" => {
            return Some((
                ir::ParamAddr::LfoParam {
                    lfo: 0,
                    param: ir::LfoParam::Rate,
                },
                ir::RouteLaw::Range([0.05, 50.0]),
                4.0,
            ));
        }
        _ => {}
    }

    // Numbered LFO rate targets: "LFO N Rate" (1..=MAX_GROUP_LFOS).
    if let Some(rest) = trimmed
        .strip_prefix("LFO ")
        .and_then(|s| s.strip_suffix(" Rate"))
        && let Ok(n) = rest.trim().parse::<u8>()
        && (1..=MAX_GROUP_LFOS as u8).contains(&n)
    {
        return Some((
            ir::ParamAddr::LfoParam {
                lfo: n - 1,
                param: ir::LfoParam::Rate,
            },
            ir::RouteLaw::Range([0.05, 50.0]),
            4.0,
        ));
    }

    // Numbered filter slot targets: "Filter N Cutoff" / "Filter N Reso" (1..=8).
    if let Some(rest) = trimmed.strip_prefix("Filter ") {
        if let Some(n_str) = rest.strip_suffix(" Cutoff")
            && let Ok(n) = n_str.trim().parse::<u8>()
            && (1..=8).contains(&n)
        {
            return Some((
                ir::ParamAddr::FilterCutoff { insert: n - 1 },
                ir::RouteLaw::Linear,
                1.0,
            ));
        }
        if let Some(n_str) = rest
            .strip_suffix(" Reso")
            .or_else(|| rest.strip_suffix(" Resonance"))
            && let Ok(n) = n_str.trim().parse::<u8>()
            && (1..=8).contains(&n)
        {
            return Some((
                ir::ParamAddr::FilterResonance { insert: n - 1 },
                ir::RouteLaw::Linear,
                1.0,
            ));
        }
    }

    // Generic FX parameter targets: "fx:<slot>:<param>" (case-insensitive).
    if let Some(rest) = trimmed
        .strip_prefix("fx:")
        .or_else(|| trimmed.strip_prefix("FX:"))
        && let Some((slot_str, param_raw)) = rest.split_once(':')
        && let Ok(slot) = slot_str.trim().parse::<u8>()
        && slot < 8
    {
        let slug = normalize_fx_param_slug(param_raw);
        let effect = inserts
            .and_then(|s| s.get(usize::from(slot)))
            .and_then(Option::as_ref);
        let (param, law, span) = parse_fx_mod_param(&slug, effect)?;
        return Some((
            ir::ParamAddr::EffectParam {
                insert: slot,
                param,
            },
            law,
            span,
        ));
    }

    None
}

fn route_source(g: &kontra_engine::Group, src: ir::Source) -> ir::Source {
    if let ir::Source::Shaped(n) = src
        && let Some(sh) = g.shapers.get(usize::from(n))
    {
        sh.source
    } else {
        src
    }
}

fn source_available(g: &kontra_engine::Group, src: ir::Source) -> bool {
    match src {
        ir::Source::Lfo(n) => usize::from(n) < g.lfos.len(),
        ir::Source::Envelope(n) => n == 0 || usize::from(n) < g.envelopes.len(),
        _ => true,
    }
}

fn format_mod_source(src: &ir::Source) -> String {
    match src {
        ir::Source::Velocity => "Velocity".to_owned(),
        ir::Source::ReleaseVelocity => "Release Vel".to_owned(),
        ir::Source::Key => "Key Position".to_owned(),
        ir::Source::PitchBend => "Pitch Bend".to_owned(),
        ir::Source::Pressure | ir::Source::NoteExpr(ir::NoteExpr::Pressure) => {
            "Aftertouch".to_owned()
        }
        ir::Source::Controller(1) | ir::Source::ControllerFrom { cc: 1, .. } => {
            "Mod Wheel (CC1)".to_owned()
        }
        ir::Source::Controller(74)
        | ir::Source::ControllerFrom { cc: 74, .. }
        | ir::Source::NoteExpr(ir::NoteExpr::Brightness) => "MPE Slide (CC74)".to_owned(),
        ir::Source::Controller(cc) | ir::Source::ControllerFrom { cc, .. } => format!("CC {cc}"),
        ir::Source::Lfo(n) => format!("LFO {}", n + 1),
        ir::Source::Envelope(0) => "Amp Env".to_owned(),
        ir::Source::Envelope(n) => format!("Envelope {}", n + 1),
        ir::Source::Random { .. } => "Random".to_owned(),
        ir::Source::VoiceStep { .. } => "Voice Step".to_owned(),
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
        ir::ParamAddr::EnvelopeStage {
            stage: ir::EnvStage::Attack,
            ..
        } => "Attack Time".to_owned(),
        ir::ParamAddr::EnvelopeStage {
            stage: ir::EnvStage::Decay,
            ..
        } => "Decay Time".to_owned(),
        ir::ParamAddr::EnvelopeStage {
            stage: ir::EnvStage::Release,
            ..
        } => "Release Time".to_owned(),
        ir::ParamAddr::EnvelopeStage { stage, .. } => format!("Env {stage:?}"),
        ir::ParamAddr::LfoParam {
            lfo: 0,
            param: ir::LfoParam::Rate,
        } => "LFO Rate".to_owned(),
        ir::ParamAddr::LfoParam { lfo, param } => format!("LFO {} {param:?}", lfo + 1),
        ir::ParamAddr::FilterCutoff { insert: 0 } => "Filter Cutoff".to_owned(),
        ir::ParamAddr::FilterCutoff { insert } => format!("Filter {} Cutoff", insert + 1),
        ir::ParamAddr::FilterResonance { insert: 0 } => "Filter Resonance".to_owned(),
        ir::ParamAddr::FilterResonance { insert } => format!("Filter {} Reso", insert + 1),
        ir::ParamAddr::EqBandGain { insert, band } => {
            format!("EQ {} Band {}", insert + 1, band + 1)
        }
        ir::ParamAddr::EffectParam { insert, param } => {
            format!("fx:{insert}:{}", effect_param_slug(*param))
        }
        ir::ParamAddr::Wavetable(_) => "Wavetable".to_owned(),
        ir::ParamAddr::BusSend { send } => format!("Send {}", send + 1),
        ir::ParamAddr::RouteIntensity { of } => format!("{} Depth", format_mod_source(of)),
        _ => format!("{addr:?}"),
    }
}

#[cfg(feature = "compat")]
fn is_toontrack_virtual_path(path: &Path) -> bool {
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

#[cfg(not(feature = "compat"))]
fn is_toontrack_virtual_path(_path: &Path) -> bool {
    false
}

pub(super) fn detect_format_tag(path: Option<&Path>, plan: &Plan) -> String {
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
    if plan.scripts.iter().any(ScriptPlan::is_foreign) {
        "UVI".to_owned()
    } else if !plan.scripts.is_empty() {
        "Kontakt".to_owned()
    } else {
        "Instrument".to_owned()
    }
}

fn plan_rack_ref(plan: &Plan, at: ir::RackAt) -> Option<&[Option<ir::Effect>]> {
    match at {
        ir::RackAt::Group(g) => plan.groups.get(g as usize).map(|gr| gr.inserts.as_slice()),
        ir::RackAt::Inserts => Some(plan.inserts.as_slice()),
        ir::RackAt::Sends => Some(plan.sends.as_slice()),
        ir::RackAt::Main => Some(plan.main.as_slice()),
        ir::RackAt::MainBus => plan.buses.first().map(|b| b.inserts.as_slice()),
        ir::RackAt::Bus(b) => plan
            .buses
            .get(usize::from(b) + 1)
            .map(|b| b.inserts.as_slice()),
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

#[cfg(feature = "compat")]
fn line_of_offset(src: &str, byte_offset: usize) -> u32 {
    let end = byte_offset.min(src.len());
    src.get(..end).map_or(1, |s| {
        (s.bytes().filter(|&b| b == b'\n').count() + 1) as u32
    })
}

fn display_sample_name_from_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .map_or_else(|| path.to_owned(), str::to_owned)
}

impl Rack {
    /// Creates a brand-new empty scratch instrument in `part` with 1 Main bus
    /// and 1 ready-to-author Group (`"Group 1"`), ready for `AddGroup`,
    /// `AddZone`, `AutoMapZones`, FX inserts, and DAW session persistence.
    ///
    /// # Errors
    /// Returns [`crate::Error::BadPart`] if `part >= MAX_PARTS`.
    pub fn create_empty_instrument(
        &mut self,
        part: usize,
        name: impl Into<String>,
    ) -> Result<(), crate::Error> {
        if part >= kontra_protocol::MAX_PARTS {
            return Err(crate::Error::PartOutOfRange {
                part,
                max: kontra_protocol::MAX_PARTS,
            });
        }
        let name = name.into();
        let mut plan = Plan::new(Vec::new(), 64);
        let mut group = kontra_engine::Group::standard();
        group.name = "Group 1".to_owned();
        plan.groups.push(group);
        let plan = Arc::new(plan);
        let engine = Engine::new(Arc::clone(&plan), self.store.client(), self.rate);
        let sounds = crate::sound::Sounds::new(self.rate, engine.group_sounds());
        let mixer = crate::mixer::Mixer::with_edits(&plan, Vec::new());
        let mut editor_state = crate::edit::PartEditorState::default();
        editor_state.init_for_load("KONTRA".to_owned(), plan.groups.len(), Vec::new());
        let info = Part {
            path: None,
            source: None,
            preferred_container: None,
            recall: kontra_engine::Recall::Restart,
            name,
            diagnostics: Vec::new(),
            #[cfg(feature = "compat")]
            faces: Vec::new(),
            mix: self.mix_of(part),
            solo: false,
            mute: false,
            note_length: false,
            script: ScriptState::default(),
            plan: Some(Arc::clone(&plan)),
            delays: None,
            view: None,
            sounds,
            mixer,
            slot_types: Vec::new(),
            slot_responses: Vec::new(),
            load_overrides: std::collections::BTreeMap::new(),
            modified: true,
            named: super::named::Named::default(),
            editor_state,
        };
        self.install(part, Box::new(engine), info);
        if let Some(baseline) = self.capture_ab_snapshot(part)
            && let Some(Some(p)) = self.parts.get_mut(part)
        {
            p.editor_state.baseline = Some(baseline);
        }
        Ok(())
    }

    /// Atomically saves `part`'s `.kontra.delta` overlay to `explicit_path` (or
    /// next to the base instrument / user deltas dir when `None`) via
    /// [`moose_core::file::write`].
    ///
    /// # Errors
    /// Returns an error if the part is empty or serialization/file I/O fails.
    pub fn save_delta(
        &mut self,
        part: usize,
        explicit_path: Option<&Path>,
    ) -> Result<PathBuf, String> {
        let (dest, patch) = {
            let p = self
                .parts
                .get(part)
                .and_then(Option::as_ref)
                .ok_or_else(|| format!("part {} is empty", part + 1))?;
            let dest = match explicit_path {
                Some(path) => path.to_path_buf(),
                None => default_delta_path(p.path.as_deref().or(p.source.as_deref()), &p.name),
            };
            let base_path = if p.editor_state.base_path.is_empty() {
                p.path
                    .as_deref()
                    .or(p.source.as_deref())
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("kontra-scratch://{}", p.name))
            } else {
                p.editor_state.base_path.clone()
            };
            let patch = p
                .editor_state
                .history
                .to_delta_patch(base_path, &p.editor_state.base_hash);
            (dest, patch)
        };
        write_delta_patch(&dest, &patch)?;
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.modified = false;
            p.editor_state.mark_delta_saved();
        }
        Ok(dest)
    }

    /// Reads a `.kontra.delta` overlay from `path` and replays its operations
    /// onto `part`. Returns the number of replayed operations.
    ///
    /// # Errors
    /// Returns an error if the part is empty or reading/parsing fails.
    pub fn load_delta(&mut self, part: usize, path: &Path) -> Result<usize, String> {
        if self.parts.get(part).and_then(Option::as_ref).is_none() {
            return Err(format!("part {} is empty", part + 1));
        }
        let patch = read_delta_patch(path)?;
        let count = patch.ops.len();
        for op in patch.ops {
            let _ = self.apply_editor_op(part, 0, op);
        }
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.modified = false;
            p.editor_state.mark_delta_saved();
        }
        Ok(count)
    }

    /// Automatically replays a companion `.kontra.delta` overlay next to `part`'s
    /// base instrument file when one exists on disk (no-op if absent).
    pub(super) fn load_companion_delta(&mut self, part: usize) -> usize {
        let Some(companion) = self.parts.get(part).and_then(Option::as_ref).and_then(|p| {
            let base = p.path.as_deref().or(p.source.as_deref())?;
            let path = default_delta_path(Some(base), &p.name);
            path.is_file().then_some(path)
        }) else {
            return 0;
        };
        self.load_delta(part, &companion).unwrap_or(0)
    }

    /// Captures the complete current state of `part` for A/B compare.
    fn capture_ab_snapshot(&mut self, part: usize) -> Option<AbSnapshot> {
        self.drain_captures();
        let p = self.parts.get(part)?.as_ref()?;
        let plan = Arc::clone(p.plan.as_ref()?);
        let es = &p.editor_state;
        Some(AbSnapshot {
            mixer_edits: p.mixer.edits().to_vec(),
            level_overrides: p.script.level_overrides.clone(),
            plan,
            script_names: es.script_names.clone(),
            script_bindings: ScriptBindings::capture(p),
            script_channels: self.lua_runtime.get(part)?.channels().to_vec(),
            script_languages: es.script_languages.clone(),
            script_diagnostics: es.script_diagnostics.clone(),
            instrument_mix: es.instrument_mix,
            group_mutes: es.group_mutes.clone(),
            group_solos: es.group_solos.clone(),
            mpe_curve: es.mpe_curve,
            script_sources: es.script_sources.clone(),
            script_bypassed: es.script_bypassed.clone(),
            zone_purged: es.zone_purged.clone(),
            zone_slices: es.zone_slices.clone(),
            zone_sample_names: es.zone_sample_names.clone(),
            macros: es.macros.clone(),
        })
    }

    /// Restores a complete `AbSnapshot` onto `Part.plan`, `PartEditorState`,
    /// and the live audio `Engine` (rebuilding off-thread and swapping cleanly).
    fn restore_ab_snapshot(&mut self, part: usize, snap: AbSnapshot) {
        let plan = snap.plan;
        if let Some(Some(p)) = self.parts.get_mut(part) {
            snap.script_bindings.install(p, true);
            let es = &mut p.editor_state;
            p.script.level_overrides = snap.level_overrides;
            es.instrument_mix = snap.instrument_mix;
            es.group_mutes = snap.group_mutes;
            es.group_solos = snap.group_solos;
            es.mpe_curve = snap.mpe_curve;
            es.script_names = snap.script_names;
            es.script_sources = snap.script_sources;
            es.script_languages = snap.script_languages;
            es.script_diagnostics = snap.script_diagnostics;
            es.script_bypassed = snap.script_bypassed;
            es.zone_purged = snap.zone_purged;
            es.zone_slices = snap.zone_slices;
            es.zone_sample_names = snap.zone_sample_names;
            es.macros = snap.macros;
        }
        if let (Some(rt), Some(flags)) = (
            self.lua_runtime.get_mut(part),
            self.channels.lua_midi_flags.get(part),
        ) {
            rt.restore_channels(snap.script_channels, Arc::clone(flags));
        }
        self.reinstall_with_mixer(part, plan, &snap.mixer_edits);
    }

    /// Rebuilds the audio-thread `Engine` off-thread from `plan`, syncs live
    /// instrument mix, group/bus mutes, script bypasses, and `EditFrame`, and
    /// swaps it onto the audio thread via `Command::Install` (zero RT allocs).
    fn reinstall_part_plan(&mut self, part: usize, plan: Arc<Plan>) {
        let Some(p) = self.part(part) else { return };
        let edits = p.mixer.edits().to_vec();
        self.reinstall_with_mixer(part, plan, &edits);
    }

    fn reinstall_with_mixer(
        &mut self,
        part: usize,
        mut plan: Arc<Plan>,
        edits: &[crate::state::MixerEdit],
    ) {
        self.drain_captures();
        let Some(p) = self.part_mut(part) else { return };
        if p.script.latest.is_some() {
            p.script.loaded = p.script.saved();
        }
        self.refresh_lua_inputs(part, &mut plan);
        #[cfg(feature = "compat")]
        let Some(p) = self.part(part) else { return };
        #[cfg(feature = "compat")]
        for (slot, vars) in p
            .script
            .vars
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.vars.is_empty())
        {
            let Some(values) = p.script.loaded.get(vars.script).filter(|s| !s.is_empty()) else {
                continue;
            };
            let restore = vars.recall(values);
            if let Some(script) = Arc::make_mut(&mut plan).scripts.get_mut(slot) {
                script.restore = restore.ints;
                script.restore_texts = restore.texts;
            }
        }
        let Some(p) = self.part(part) else { return };
        let edits = if edits.is_empty() {
            Vec::new()
        } else {
            crate::mixer::put(Arc::make_mut(&mut plan), edits)
        };
        let mut engine = Engine::new(Arc::clone(&plan), self.store.client(), self.rate);
        if p.script.level_overrides.contains(&true) {
            let mut levels = engine.group_levels().collect::<Vec<_>>();
            for ((level, group), &edited) in levels
                .iter_mut()
                .zip(&plan.groups)
                .zip(&p.script.level_overrides)
            {
                if edited {
                    *level = group.level;
                }
            }
            engine.restore_group_levels(&levels);
        }
        super::requests::init_tables(&mut engine, &self.store.client());
        p.script.restore_controls(&mut engine);
        let plan = Arc::clone(engine.plan());
        let inst_mix = p.editor_state.instrument_mix;
        let script_bypassed = &p.editor_state.script_bypassed;
        let mix = p.mix;
        let note_length = p.note_length;
        let mixer_revision = p.mixer.revision.wrapping_add(1);
        let _ = engine.apply_live_edit(kontra_engine::edit::LiveEdit::InstrumentMix {
            gain: inst_mix.0,
            pan: inst_mix.1,
            tune: f64::from(inst_mix.2),
        });
        for (slot, &bypassed) in script_bypassed.iter().enumerate() {
            if let Ok(s) = u8::try_from(slot) {
                let _ = engine.set_script_bypass(s, bypassed);
            }
        }
        engine.set_note_length(note_length);

        self.generation = self.generation.saturating_add(1);
        let generation = self.generation;
        let mut initial_frame = Box::new(kontra_engine::edit::EditFrame::for_plan(
            part,
            generation,
            self.rate,
            engine.plan(),
        ));
        let spare_frame = Box::new(kontra_engine::edit::EditFrame::for_plan(
            part,
            generation,
            self.rate,
            engine.plan(),
        ));
        let group_sounds = engine.group_sounds();
        let sounds = crate::sound::Sounds::new(self.rate, group_sounds);
        let mut mixer = crate::mixer::Mixer::with_edits(&plan, edits);
        mixer.revision = mixer_revision;
        let muted_buses = mixer.muted();
        let telemetry_seen = self
            .channels
            .telemetry_epochs
            .get(part)
            .map_or(0, |c| c.load(Ordering::Acquire));
        if let Some(Some(p)) = self.parts.get_mut(part) {
            let scripts = plan.scripts.len();
            p.plan = Some(Arc::clone(&plan));
            p.sounds = sounds;
            p.mixer = mixer;
            p.script.generation = generation;
            // Replies to the previous generation are discarded by drain_captures.
            // Its pending flag and cell addresses cannot be reused either.
            p.script.asked = false;
            p.script.latest = None;
            p.script.spare = None;
            p.script.ui_epoch_seen = 0;
            p.script.persist_epoch_seen = 0;
            p.script.play_follow_up = false;
            p.script.mark_dirty();
            p.script.telemetry_epoch_seen = telemetry_seen;
            p.script.telemetry_needed = false;
            super::notify_slot_load(&mut engine, part, &mut p.script);
            if p.editor_state.rebuild_script_view {
                p.script.loaded = crate::persist::Capture::initialized(
                    &mut engine,
                    &p.script.vars,
                    &p.script.loaded,
                );
            }
            p.refresh_script_view(&engine);
            engine.fill_edit_frame(&mut initial_frame);
            p.editor_state.instrument_mix = initial_frame.instrument.into();
            super::sync_runtime_evidence(&mut p.script, &engine);
            if let Some(view) = p.view.as_mut()
                && let Some(frame) = view.frame.as_mut()
            {
                frame.ensure_script_slots(scripts);
            } else if scripts > 0 {
                if let Some(frame) = p.script.faults_frame.as_mut() {
                    frame.ensure_script_slots(scripts);
                } else if p.view.as_ref().is_none_or(crate::view::View::is_direct) {
                    p.script.faults_frame = Some(crate::view::LookFrame::faults_only(scripts));
                }
            }
            p.editor_state.edit_frame = Some(initial_frame);
            p.editor_state.edit_spare = Some(spare_frame);
            p.editor_state.edit_epoch_seen = 0;
            p.editor_state.edit_dirty = false;
            p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
        }
        self.send(Command::Install {
            part,
            engine: Box::new(engine),
            mix: Mix {
                silent: self.silent(part),
                ..mix
            },
            generation,
        });
        for (bus, muted) in muted_buses {
            self.send_coalesced(Command::BusMute {
                part,
                generation,
                ui_seq: 0,
                bus,
                muted,
            });
        }
        self.resend_mix();
    }

    /// Loads an audio file (WAV/FLAC/AIFF/etc.) from disk into `self.store`
    /// and returns `(Sample, sample_rate, frames, display_name)`.
    fn load_sample_from_path(
        &mut self,
        path: &Path,
    ) -> Option<(Arc<kontra_stream::Sample>, u32, u64, String)> {
        let ir_sample = kontra_stream::describe(path).ok()?;
        let (source, fmt) = kontra_stream::open(&ir_sample).ok()?;
        let key = BlobKey {
            file: Arc::from(ir_sample.file.to_string_lossy()),
            offset: ir_sample.offset,
            fmt,
        };
        let pin_end = ir_sample.frames.min(32_768);
        let pin_range = 0..pin_end;
        let pin: &[std::ops::Range<u64>] = if pin_end > 0 {
            std::slice::from_ref(&pin_range)
        } else {
            &[]
        };
        let sample = self.store.load(&key, source, ir_sample.frames, pin).ok()?;
        let name = display_sample_name_from_path(&path.to_string_lossy());
        Some((sample, ir_sample.rate.max(1), ir_sample.frames, name))
    }

    /// How to bring back the parameters `ids` of the effect in `slot`: with `op` of their values
    /// now, or with the whole effect where a control does not reach what it was, as a time tied to
    /// the tempo or a gain past the end of its range.
    fn effect_params_before(
        plan: &Plan,
        live: Option<&kontra_engine::edit::EditFrame>,
        scope: EditScope,
        slot: u8,
        ids: &[u16],
        op: impl FnOnce(Vec<(u16, f32)>) -> EditOp,
    ) -> BeforeSnapshot {
        let mut params = [EditParamLive::default(); MAX_EFFECT_PARAMS];
        let mut count = 0;
        if let Some(at) = scope_to_rack_at(scope) {
            let effect = plan_rack_ref(plan, at)
                .and_then(|slots| slots.get(usize::from(slot)))
                .and_then(Option::as_ref);
            if let Some(effect) = effect {
                count = reflect_effect_params(effect, &mut params);
                let reached = params
                    .iter()
                    .take(usize::from(count))
                    .filter(|p| ids.contains(&p.id))
                    .all(|p| p.taper.reaches(p.phys));
                if !reached || follows_tempo(&effect.kind) {
                    return BeforeSnapshot::EffectSlot {
                        at,
                        slot,
                        previous: Some(effect.clone()),
                        orphaned_mods: Vec::new(),
                    };
                }
            }
            // A script may have moved it since.
            let now = live.and_then(|f| {
                f.effects
                    .iter()
                    .find(|e| e.present && e.rack == at && e.slot == slot)
            });
            if let Some(now) = now {
                (params, count) = (now.params, now.param_count);
            }
        }
        let values = ids
            .iter()
            .map(|&id| {
                let now = params
                    .iter()
                    .take(usize::from(count))
                    .find(|p| p.id == id)
                    .map_or(0.5, |p| p.norm);
                (id, now)
            })
            .collect();
        BeforeSnapshot::Op(op(values))
    }

    /// Captures the exact lossless [`BeforeSnapshot`] of `part` BEFORE applying
    /// `forward`. Every single `EditOp` variant has an explicit, lossless branch.
    fn capture_before_snapshot(&self, part: usize, forward: &EditOp) -> BeforeSnapshot {
        let Some(p) = self.parts.get(part).and_then(Option::as_ref) else {
            return BeforeSnapshot::Op(forward.clone());
        };
        let Some(plan) = p.plan.as_deref() else {
            return BeforeSnapshot::Op(forward.clone());
        };
        let es = &p.editor_state;
        // What the engine runs now, unless an edit it has not read back yet moved the plan on.
        let live = es
            .edit_frame
            .as_deref()
            .filter(|f| f.filled && !es.edit_dirty);

        match forward {
            EditOp::SetInstrumentMix { .. } => BeforeSnapshot::Op(EditOp::SetInstrumentMix {
                volume_db: gain_to_db(es.instrument_mix.0),
                pan: es.instrument_mix.1,
                tune_semitones: es.instrument_mix.2,
            }),
            EditOp::SetBusMix { bus, .. } => plan.buses.get(*bus).map_or_else(
                || BeforeSnapshot::Op(forward.clone()),
                |b| {
                    BeforeSnapshot::Op(EditOp::SetBusMix {
                        bus: *bus,
                        volume_db: gain_to_db(b.gain),
                        pan: b.pan,
                    })
                },
            ),
            EditOp::SetBusMute { bus, .. } => {
                let muted = live
                    .and_then(|f| f.buses.get(*bus))
                    .map(|b| b.muted)
                    .or_else(|| plan.buses.get(*bus).map(|b| b.muted))
                    .unwrap_or(false);
                BeforeSnapshot::Op(EditOp::SetBusMute { bus: *bus, muted })
            }
            EditOp::SetBusSolo { bus, .. } => {
                let solo = u16::try_from(*bus)
                    .ok()
                    .and_then(|id| p.mixer.model().strips.iter().find(|s| s.bus == Some(id)))
                    .map(|s| s.solo)
                    .or_else(|| plan.buses.get(*bus).map(|b| b.solo))
                    .unwrap_or(false);
                BeforeSnapshot::Op(EditOp::SetBusSolo { bus: *bus, solo })
            }
            EditOp::SetBusSend { bus, send, .. } => {
                let prev = plan
                    .buses
                    .get(*bus)
                    .and_then(|b| b.sends.get(usize::from(*send)))
                    .map_or(-60.0, |s| gain_to_db(s.level));
                BeforeSnapshot::Op(EditOp::SetBusSend {
                    bus: *bus,
                    send: *send,
                    level_db: prev,
                })
            }
            EditOp::AddBus { .. } => BeforeSnapshot::AddedBus {
                bus_index: plan.buses.len(),
            },
            EditOp::RemoveBus { bus } => {
                if *bus > 0
                    && let Some(removed) = plan.buses.get(*bus).cloned()
                {
                    let group_buses = plan.groups.iter().map(|g| g.bus).collect();
                    let bus_sends = plan.buses.iter().map(|b| b.sends.clone()).collect();
                    BeforeSnapshot::RemovedBus {
                        bus_index: *bus,
                        bus: Box::new(removed),
                        mixer_edits: p.mixer.edits().to_vec(),
                        group_buses,
                        bus_sends,
                    }
                } else {
                    BeforeSnapshot::Op(forward.clone())
                }
            }
            EditOp::SetBusOutput { bus, .. } => {
                let prev = plan.buses.get(*bus).map_or(0, |b| b.output);
                BeforeSnapshot::Op(EditOp::SetBusOutput {
                    bus: *bus,
                    output: prev,
                })
            }
            EditOp::AddGroup { .. } => BeforeSnapshot::AddedGroup {
                group_index: plan.groups.len(),
            },
            EditOp::RemoveGroup { group } => {
                if let Some(removed) = plan.groups.get(*group).cloned() {
                    let zones = plan
                        .zones
                        .iter()
                        .enumerate()
                        .filter(|(_, z)| z.group as usize == *group)
                        .map(|(zi, z)| SavedZoneSnapshot {
                            index: zi,
                            zone: z.clone(),
                            sample_name: es.zone_sample_names.get(zi).cloned().unwrap_or_default(),
                            purged: es.zone_purged.get(zi).copied().flatten(),
                            slices: es.zone_slices.get(zi).cloned().unwrap_or_default(),
                        })
                        .collect();
                    BeforeSnapshot::RemovedGroup {
                        group_index: *group,
                        group: Box::new(removed),
                        mixer_edits: p.mixer.edits().to_vec(),
                        level_override: p
                            .script
                            .level_overrides
                            .get(*group)
                            .copied()
                            .unwrap_or(false),
                        zones,
                        mute: es.group_mutes.get(*group).copied().unwrap_or(false),
                        solo: es.group_solos.get(*group).copied().unwrap_or(false),
                    }
                } else {
                    BeforeSnapshot::Op(forward.clone())
                }
            }
            EditOp::SetGroupName { group, .. } => BeforeSnapshot::Op(EditOp::SetGroupName {
                group: *group,
                name: plan
                    .groups
                    .get(*group)
                    .map_or_else(String::new, |g| g.name.clone()),
            }),
            EditOp::RenameGroup { group, .. } => BeforeSnapshot::Op(EditOp::RenameGroup {
                group: *group,
                name: plan
                    .groups
                    .get(*group)
                    .map_or_else(String::new, |g| g.name.clone()),
            }),
            EditOp::SetGroupMute { group, .. } => BeforeSnapshot::Op(EditOp::SetGroupMute {
                group: *group,
                muted: es.group_mutes.get(*group).copied().unwrap_or(false),
            }),
            EditOp::SetGroupSolo { group, .. } => BeforeSnapshot::Op(EditOp::SetGroupSolo {
                group: *group,
                solo: es.group_solos.get(*group).copied().unwrap_or(false),
            }),
            EditOp::SetGroupPurged { group, .. } => BeforeSnapshot::Op(EditOp::SetGroupPurged {
                group: *group,
                purged: plan.groups.get(*group).is_some_and(|g| g.purged),
            }),
            EditOp::SetGroupGainPanTune { group, .. } => plan.groups.get(*group).map_or_else(
                || BeforeSnapshot::Op(forward.clone()),
                |g| BeforeSnapshot::GroupMix {
                    group: *group,
                    level: g.level,
                    overridden: p
                        .script
                        .level_overrides
                        .get(*group)
                        .copied()
                        .unwrap_or(false),
                },
            ),
            EditOp::SetGroupSource { group, .. } => plan.groups.get(*group).map_or_else(
                || BeforeSnapshot::Op(forward.clone()),
                |g| {
                    BeforeSnapshot::Op(EditOp::SetGroupSource {
                        group: *group,
                        keytrack: g.keytrack as f32,
                        speed: g.speed.unwrap_or(1.0),
                        bus: g.bus,
                    })
                },
            ),
            EditOp::SetGroupEnvelope { group, .. } => {
                let sr = self.rate.max(1) as f32;
                let frames_to_ms = |fr: u32| (fr as f32 / sr) * 1000.0;
                plan.groups.get(*group).map_or_else(
                    || BeforeSnapshot::Op(forward.clone()),
                    |g| {
                        BeforeSnapshot::Op(EditOp::SetGroupEnvelope {
                            group: *group,
                            attack_ms: frames_to_ms(g.envelope.attack),
                            hold_ms: frames_to_ms(g.envelope.hold),
                            decay_ms: frames_to_ms(g.envelope.decay),
                            sustain: g.envelope.sustain,
                            release_ms: frames_to_ms(g.envelope.release),
                        })
                    },
                )
            }
            EditOp::AddModEnvelope { group, .. } => BeforeSnapshot::AddedModEnvelope {
                group: *group,
                prev_len: plan.groups.get(*group).map_or(0, |g| g.envelopes.len()),
            },
            EditOp::SetModEnvelope {
                group, envelope, ..
            } => plan
                .groups
                .get(*group)
                .and_then(|g| g.envelopes.get(*envelope))
                .cloned()
                .map_or_else(
                    || BeforeSnapshot::Op(forward.clone()),
                    |prev| BeforeSnapshot::GroupModEnvelope {
                        group: *group,
                        envelope_index: *envelope,
                        envelope: prev,
                    },
                ),
            EditOp::RemoveModEnvelope { group, envelope } => plan
                .groups
                .get(*group)
                .and_then(|g| {
                    g.envelopes.get(*envelope).cloned().map(|prev| {
                        BeforeSnapshot::RemovedModEnvelope {
                            group: *group,
                            envelope_index: *envelope,
                            envelope: prev,
                            prev_mods: g.mods.clone(),
                            prev_shapers: g.shapers.clone(),
                            prev_tempo_sync_mask: g.env_tempo_sync_mask,
                        }
                    })
                })
                .unwrap_or_else(|| BeforeSnapshot::Op(forward.clone())),
            EditOp::SetGroupLfo { group, lfo, .. }
            | EditOp::SetGroupLfoCurve { group, lfo, .. } => plan
                .groups
                .get(*group)
                .and_then(|g| g.lfos.get(*lfo))
                .copied()
                .map_or_else(
                    || BeforeSnapshot::Op(forward.clone()),
                    |prev| BeforeSnapshot::GroupLfo {
                        group: *group,
                        lfo_index: *lfo,
                        lfo: prev,
                    },
                ),
            EditOp::AddLfo { group, .. } => BeforeSnapshot::AddedLfo {
                group: *group,
                lfo_index: plan.groups.get(*group).map_or(0, |g| g.lfos.len()),
            },
            EditOp::RemoveLfo { group, lfo } => plan
                .groups
                .get(*group)
                .and_then(|g| {
                    g.lfos
                        .get(*lfo)
                        .copied()
                        .map(|prev| BeforeSnapshot::RemovedLfo {
                            group: *group,
                            lfo_index: *lfo,
                            lfo: prev,
                            prev_mods: g.mods.clone(),
                            prev_shapers: g.shapers.clone(),
                            prev_oneshot_mask: g.lfo_oneshot_mask,
                        })
                })
                .unwrap_or_else(|| BeforeSnapshot::Op(forward.clone())),
            EditOp::AddZone { .. } => BeforeSnapshot::AddedZone {
                zone_index: plan.zones.len(),
            },
            EditOp::RemoveZone { zone, .. } => plan.zones.get(*zone).cloned().map_or_else(
                || BeforeSnapshot::Op(forward.clone()),
                |z| BeforeSnapshot::RemovedZone {
                    zone_index: *zone,
                    zone: Box::new(z),
                    sample_name: es.zone_sample_names.get(*zone).cloned().unwrap_or_default(),
                    purged: es.zone_purged.get(*zone).copied().flatten(),
                    slices: es.zone_slices.get(*zone).cloned().unwrap_or_default(),
                },
            ),
            EditOp::SetZoneKeyRange { group, zone, .. } => plan.zones.get(*zone).map_or_else(
                || BeforeSnapshot::Op(forward.clone()),
                |z| {
                    BeforeSnapshot::Op(EditOp::SetZoneKeyRange {
                        group: *group,
                        zone: *zone,
                        lo: *z.keys.start(),
                        hi: *z.keys.end(),
                        root: z.root,
                    })
                },
            ),
            EditOp::SetZoneVelRange { group, zone, .. } => plan.zones.get(*zone).map_or_else(
                || BeforeSnapshot::Op(forward.clone()),
                |z| {
                    let (lo, hi) = es
                        .zone_purged
                        .get(*zone)
                        .copied()
                        .flatten()
                        .unwrap_or((*z.velocities.start(), *z.velocities.end()));
                    BeforeSnapshot::Op(EditOp::SetZoneVelRange {
                        group: *group,
                        zone: *zone,
                        lo,
                        hi,
                    })
                },
            ),
            EditOp::SetZoneMix { group, zone, .. } => plan.zones.get(*zone).map_or_else(
                || BeforeSnapshot::Op(forward.clone()),
                |z| {
                    BeforeSnapshot::Op(EditOp::SetZoneMix {
                        group: *group,
                        zone: *zone,
                        volume_db: gain_to_db(z.gain),
                        pan: z.pan,
                        tune_semitones: z.tune as f32,
                        reverse: z.region.reverse,
                    })
                },
            ),
            EditOp::SetZoneCrossfade { group, zone, .. } => plan.zones.get(*zone).map_or_else(
                || BeforeSnapshot::Op(forward.clone()),
                |z| {
                    BeforeSnapshot::Op(EditOp::SetZoneCrossfade {
                        group: *group,
                        zone: *zone,
                        vel_in: z.fades[0].0,
                        vel_out: z.fades[0].1,
                        key_in: z.fades[1].0,
                        key_out: z.fades[1].1,
                    })
                },
            ),
            EditOp::SetZoneSlice { group, zone, .. } => BeforeSnapshot::Op(EditOp::SetZoneSlice {
                group: *group,
                zone: *zone,
                slices: es.zone_slices.get(*zone).cloned().unwrap_or_default(),
                zero_crossing_snap: false,
            }),
            EditOp::SetZoneLoop { zone, .. } => BeforeSnapshot::ZoneLoop {
                zone: *zone,
                previous: plan.zones.get(*zone).and_then(|z| z.region.loops.clone()),
                prev_one_shot: plan.zones.get(*zone).is_some_and(|z| z.one_shot),
            },
            EditOp::SetZoneSampleStart { group, zone, .. } => plan.zones.get(*zone).map_or_else(
                || BeforeSnapshot::Op(forward.clone()),
                |z| {
                    BeforeSnapshot::Op(EditOp::SetZoneSampleStart {
                        group: *group,
                        zone: *zone,
                        start: z.region.start as u32,
                        end: z.region.end as u32,
                    })
                },
            ),
            EditOp::SetZonePurged { group, zone, .. } => {
                BeforeSnapshot::Op(EditOp::SetZonePurged {
                    group: *group,
                    zone: *zone,
                    purged: es.is_zone_purged(*zone),
                })
            }
            EditOp::AutoMapZones { .. } => BeforeSnapshot::AutoMappedZones {
                prev_zone_count: plan.zones.len(),
                prev_sample_names: es.zone_sample_names.clone(),
            },
            EditOp::SetEffectBypass { scope, slot, .. } => {
                let prev = scope_to_rack_at(*scope)
                    .and_then(|at| plan_rack_ref(plan, at))
                    .and_then(|slots| slots.get(usize::from(*slot)))
                    .and_then(Option::as_ref)
                    .is_some_and(|e| e.bypass);
                BeforeSnapshot::Op(EditOp::SetEffectBypass {
                    scope: *scope,
                    slot: *slot,
                    bypassed: prev,
                })
            }
            EditOp::SetEffectParam {
                scope, slot, param, ..
            } => Self::effect_params_before(plan, live, *scope, *slot, &[*param], |values| {
                EditOp::SetEffectParam {
                    scope: *scope,
                    slot: *slot,
                    param: *param,
                    value: values.first().map_or(0.5, |v| v.1),
                }
            }),
            EditOp::SetEffectParams {
                scope,
                slot,
                values,
            } => {
                let ids: Vec<u16> = values.iter().map(|v| v.0).collect();
                Self::effect_params_before(plan, live, *scope, *slot, &ids, |values| {
                    EditOp::SetEffectParams {
                        scope: *scope,
                        slot: *slot,
                        values,
                    }
                })
            }
            EditOp::InsertEffect { scope, slot, .. } => {
                let Some(at) = scope_to_rack_at(*scope) else {
                    return BeforeSnapshot::Op(forward.clone());
                };
                let previous = plan_rack_ref(plan, at)
                    .and_then(|slots| slots.get(usize::from(*slot)))
                    .cloned()
                    .flatten();
                BeforeSnapshot::EffectSlot {
                    at,
                    slot: *slot,
                    previous,
                    orphaned_mods: Vec::new(),
                }
            }
            EditOp::RemoveEffect { scope, slot } => {
                let Some(at) = scope_to_rack_at(*scope) else {
                    return BeforeSnapshot::Op(forward.clone());
                };
                let previous = plan_rack_ref(plan, at)
                    .and_then(|slots| slots.get(usize::from(*slot)))
                    .cloned()
                    .flatten();
                let mut orphaned_mods = Vec::new();
                if let ir::RackAt::Group(g) = at
                    && let Some(gr) = plan.groups.get(g as usize)
                {
                    for (ri, m) in gr.mods.iter().enumerate() {
                        if mod_addr_insert(&m.route.target) == Some(*slot) {
                            orphaned_mods.push((g as usize, ri, m.clone()));
                        }
                    }
                }
                BeforeSnapshot::EffectSlot {
                    at,
                    slot: *slot,
                    previous,
                    orphaned_mods,
                }
            }
            EditOp::MoveEffect { scope, from, to } => {
                let Some(at) = scope_to_rack_at(*scope) else {
                    return BeforeSnapshot::Op(forward.clone());
                };
                let mut prev_mods = Vec::new();
                if let ir::RackAt::Group(g) = at
                    && let Some(gr) = plan.groups.get(g as usize)
                {
                    prev_mods.push((g as usize, gr.mods.clone()));
                }
                BeforeSnapshot::MovedEffect {
                    at,
                    from: *from,
                    to: *to,
                    prev_mods,
                }
            }
            EditOp::SetModRouteDepth { group, route, .. } => {
                let prev = plan
                    .groups
                    .get(*group)
                    .and_then(|g| g.mods.get(*route))
                    .map_or(0.0, |m| m.route.depth);
                BeforeSnapshot::Op(EditOp::SetModRouteDepth {
                    group: *group,
                    route: *route,
                    depth: prev,
                })
            }
            EditOp::SetModRouteBypass { group, route, .. } => {
                let prev = plan
                    .groups
                    .get(*group)
                    .and_then(|g| g.mods.get(*route))
                    .is_some_and(|m| m.bypass);
                BeforeSnapshot::Op(EditOp::SetModRouteBypass {
                    group: *group,
                    route: *route,
                    bypassed: prev,
                })
            }
            EditOp::SetModRoute {
                group,
                route,
                source,
                ..
            } => {
                let seeded_env0 = parse_mod_source(source) == Some(ir::Source::Envelope(0))
                    && plan
                        .groups
                        .get(*group)
                        .is_some_and(|g| g.envelopes.is_empty());
                plan.groups
                    .get(*group)
                    .and_then(|g| g.mods.get(*route))
                    .cloned()
                    .map_or_else(
                        || BeforeSnapshot::Op(forward.clone()),
                        |prev| BeforeSnapshot::ModRoute {
                            group: *group,
                            route_index: *route,
                            route: prev,
                            seeded_env0,
                        },
                    )
            }
            EditOp::AddModRoute { group, source, .. } => BeforeSnapshot::AddedModRoute {
                group: *group,
                route_index: plan.groups.get(*group).map_or(0, |g| g.mods.len()),
                seeded_env0: parse_mod_source(source) == Some(ir::Source::Envelope(0))
                    && plan
                        .groups
                        .get(*group)
                        .is_some_and(|g| g.envelopes.is_empty()),
            },
            EditOp::RemoveModRoute { group, route } => plan
                .groups
                .get(*group)
                .and_then(|g| g.mods.get(*route))
                .cloned()
                .map_or_else(
                    || BeforeSnapshot::Op(forward.clone()),
                    |prev| BeforeSnapshot::RemovedModRoute {
                        group: *group,
                        route_index: *route,
                        route: prev,
                    },
                ),
            EditOp::SetMpeCurve { .. } => BeforeSnapshot::MpeCurve {
                prev_curve: es.mpe_curve,
                prev_groups: plan
                    .groups
                    .iter()
                    .map(|g| (g.shapers.clone(), g.mods.clone()))
                    .collect(),
            },
            EditOp::AddMacro { .. } => BeforeSnapshot::AddedMacro {
                macro_index: es.macros.len(),
            },
            EditOp::RemoveMacro { macro_index } => {
                es.macros.get(*macro_index).cloned().map_or_else(
                    || BeforeSnapshot::Op(forward.clone()),
                    |previous| BeforeSnapshot::RemovedMacro {
                        macro_index: *macro_index,
                        previous,
                    },
                )
            }
            EditOp::BindMacro { macro_index, .. } => {
                es.macros.get(*macro_index).cloned().map_or_else(
                    || BeforeSnapshot::Op(forward.clone()),
                    |previous| BeforeSnapshot::MacroState {
                        macro_index: *macro_index,
                        previous,
                    },
                )
            }
            EditOp::SetMacroValue { macro_index, .. } => {
                let prev = es.macros.get(*macro_index).map_or(0.0, |m| m.value);
                BeforeSnapshot::Op(EditOp::SetMacroValue {
                    macro_index: *macro_index,
                    value: prev,
                })
            }
            EditOp::SetScriptSource { slot, .. } => BeforeSnapshot::Op(EditOp::SetScriptSource {
                slot: *slot,
                source: es
                    .script_sources
                    .get(usize::from(*slot))
                    .cloned()
                    .unwrap_or_default(),
            }),
            EditOp::SetScriptLanguage { slot, .. } => {
                BeforeSnapshot::Op(EditOp::SetScriptLanguage {
                    slot: *slot,
                    language: es
                        .script_languages
                        .get(usize::from(*slot))
                        .cloned()
                        .unwrap_or_else(|| default_script_language().to_owned()),
                })
            }
            EditOp::SetScriptBypass { slot, .. } => BeforeSnapshot::Op(EditOp::SetScriptBypass {
                slot: *slot,
                bypassed: es
                    .script_bypassed
                    .get(usize::from(*slot))
                    .copied()
                    .unwrap_or(false),
            }),
            EditOp::RecompileScript { slot } => BeforeSnapshot::ScriptCompile {
                slot: *slot,
                prev_scripts: Vec::new(),
                prev_len: plan.scripts.len(),
                prev_channels: self
                    .lua_runtime
                    .get(part)
                    .map(|rt| rt.channels().to_vec())
                    .unwrap_or_default(),
                prev_bindings: Box::new(ScriptBindings::capture(p)),
                prev_diagnostics: es
                    .script_diagnostics
                    .get(usize::from(*slot))
                    .cloned()
                    .unwrap_or_default(),
            },
            EditOp::PinOverride { scope, param, .. } => BeforeSnapshot::Op(EditOp::PinOverride {
                scope: *scope,
                param: *param,
                pinned: es.is_override_pinned(*scope, *param),
            }),
        }
    }

    /// Restores an exact [`BeforeSnapshot`] onto `Part.plan`, `PartEditorState`,
    /// and the live `Engine` during Undo.
    fn apply_before_snapshot(&mut self, part: usize, before: &BeforeSnapshot) {
        let Some(generation) = self.part_generation(part) else {
            return;
        };
        match before {
            BeforeSnapshot::Op(op) => {
                let _ = self.execute_edit_op(part, op);
            }
            BeforeSnapshot::GroupMix {
                group,
                level,
                overridden,
            } => {
                let edit = kontra_engine::edit::LiveEdit::GroupMix {
                    group: *group,
                    gain: level.gain,
                    pan: level.pan,
                    tune: level.tune,
                };
                self.sync_group_live_edit_to_plan(part, edit);
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Some(flag) = p.script.level_overrides.get_mut(*group)
                {
                    *flag = *overridden;
                }
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit,
                });
            }
            BeforeSnapshot::EffectSlot {
                at,
                slot,
                previous,
                orphaned_mods,
            } => {
                self.replace_rack_effect(part, generation, *at, *slot, previous.clone());
                if !orphaned_mods.is_empty()
                    && let ir::RackAt::Group(g) = *at
                {
                    let group = g as usize;
                    let mut sorted = orphaned_mods.clone();
                    sorted.sort_by_key(|(_, idx, _)| *idx);
                    self.mutate_group_structural(part, generation, group, |gr| {
                        for (_, idx, m) in sorted {
                            let pos = idx.min(gr.mods.len());
                            gr.mods.insert(pos, m);
                        }
                        gr.refresh_mod_mask();
                    });
                }
            }
            BeforeSnapshot::MovedEffect {
                at,
                from,
                to,
                prev_mods,
            } => {
                self.swap_rack_slots(part, generation, *at, *from, *to, false);
                for (group, mods) in prev_mods {
                    let mods_clone = mods.clone();
                    self.mutate_group_structural(part, generation, *group, |gr| {
                        gr.mods = mods_clone;
                        gr.refresh_mod_mask();
                    });
                }
            }
            BeforeSnapshot::ZoneLoop {
                zone,
                previous,
                prev_one_shot,
            } => {
                let prev = previous.clone();
                let prev_os = *prev_one_shot;
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(*zone) {
                        z.region.loops = prev;
                        z.one_shot = prev_os;
                    }
                });
            }
            BeforeSnapshot::GroupLfo {
                group,
                lfo_index,
                lfo,
            } => {
                let prev_lfo = *lfo;
                self.mutate_group_structural(part, generation, *group, |g| {
                    if let Some(slot) = g.lfos.get_mut(*lfo_index) {
                        *slot = prev_lfo;
                    }
                });
            }
            BeforeSnapshot::MpeCurve {
                prev_curve,
                prev_groups,
            } => {
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.editor_state.mpe_curve = *prev_curve;
                }
                let group_count = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref())
                    .map_or(0, |pl| pl.groups.len());
                for (gi, (shapers, mods)) in prev_groups.iter().enumerate() {
                    if gi < group_count {
                        let sh = shapers.clone();
                        let md = mods.clone();
                        self.mutate_group_structural(part, generation, gi, |g| {
                            g.shapers = sh;
                            g.mods = md;
                            g.refresh_mod_mask();
                        });
                    }
                }
            }
            BeforeSnapshot::AddedModRoute {
                group,
                route_index,
                seeded_env0,
            } => {
                let mut touches_start = false;
                self.mutate_group_structural(part, generation, *group, |g| {
                    if *route_index < g.mods.len() {
                        touches_start =
                            g.mods.remove(*route_index).route.target == ir::ParamAddr::SampleStart;
                        g.refresh_mod_mask();
                    }
                    if *seeded_env0 && g.envelopes.len() == 1 {
                        g.envelopes.clear();
                    }
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            BeforeSnapshot::ModRoute {
                group,
                route_index,
                route,
                seeded_env0,
            } => {
                let prev = route.clone();
                let mut touches_start = prev.route.target == ir::ParamAddr::SampleStart;
                self.mutate_group_structural(part, generation, *group, |g| {
                    if let Some(cell) = g.mods.get_mut(*route_index) {
                        if cell.route.target == ir::ParamAddr::SampleStart {
                            touches_start = true;
                        }
                        *cell = prev;
                        g.refresh_mod_mask();
                    }
                    if *seeded_env0 && g.envelopes.len() == 1 {
                        g.envelopes.clear();
                    }
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            BeforeSnapshot::RemovedModRoute {
                group,
                route_index,
                route,
            } => {
                let r = route.clone();
                let touches_start = r.route.target == ir::ParamAddr::SampleStart;
                self.mutate_group_structural(part, generation, *group, |g| {
                    let pos = (*route_index).min(g.mods.len());
                    g.mods.insert(pos, r);
                    g.refresh_mod_mask();
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            BeforeSnapshot::ScriptCompile {
                slot,
                prev_scripts,
                prev_len,
                prev_channels,
                prev_diagnostics,
                prev_bindings,
            } => {
                let idx = usize::from(*slot);
                let Some(Some(p)) = self.parts.get_mut(part) else {
                    return;
                };
                if let Some(d) = p.editor_state.script_diagnostics.get_mut(idx) {
                    d.clone_from(prev_diagnostics);
                }
                let Some(mut plan) = p.plan.as_deref().cloned() else {
                    return;
                };
                // A rejected compile changed only diagnostics.
                if plan.scripts.len() == *prev_len && prev_scripts.is_empty() {
                    return;
                }
                plan.scripts.truncate(*prev_len);
                for (at, old) in prev_scripts {
                    if let Some(current) = plan.scripts.get_mut(*at) {
                        current.clone_from(old);
                    }
                }
                // A sibling Lua machine may also have been rebound to its
                // latest onSave table. Restore the matching channel set.
                if let (Some(rt), Some(flags)) = (
                    self.lua_runtime.get_mut(part),
                    self.channels.lua_midi_flags.get(part),
                ) {
                    rt.restore_channels(prev_channels.clone(), Arc::clone(flags));
                }
                #[cfg(feature = "compat")]
                let plan = prev_bindings.with_system_modes(p, plan);
                prev_bindings.as_ref().clone().install(p, true);
                self.reinstall_part_plan(part, Arc::new(plan));
            }
            BeforeSnapshot::AutoMappedZones {
                prev_zone_count,
                prev_sample_names,
            } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return;
                };
                plan.zones.truncate(*prev_zone_count);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.editor_state.zone_sample_names = prev_sample_names.clone();
                    p.editor_state.zone_purged.truncate(*prev_zone_count);
                    p.editor_state.zone_slices.truncate(*prev_zone_count);
                }
                self.reinstall_part_plan(part, Arc::new(plan));
            }
            BeforeSnapshot::AddedGroup { group_index } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return;
                };
                if *group_index < plan.groups.len() {
                    plan.groups.remove(*group_index);
                }
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.script.level_overrides.truncate(*group_index);
                    if *group_index < p.editor_state.group_mutes.len() {
                        p.editor_state.group_mutes.remove(*group_index);
                    }
                    if *group_index < p.editor_state.group_solos.len() {
                        p.editor_state.group_solos.remove(*group_index);
                    }
                }
                self.reinstall_part_plan(part, Arc::new(plan));
            }
            BeforeSnapshot::RemovedGroup {
                group_index,
                group,
                mixer_edits,
                level_override,
                zones,
                mute,
                solo,
            } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return;
                };
                let gi = (*group_index).min(plan.groups.len());
                plan.groups.insert(gi, (**group).clone());
                // Shift existing zones whose group >= gi back up by 1 before restoring removed zones.
                for z in &mut plan.zones {
                    if (z.group as usize) >= gi {
                        z.group = z.group.saturating_add(1);
                    }
                }
                let mut sorted_zones = zones.clone();
                sorted_zones.sort_by_key(|z| z.index);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let es = &mut p.editor_state;
                    p.script
                        .level_overrides
                        .resize(plan.groups.len() - 1, false);
                    p.script.level_overrides.insert(gi, *level_override);
                    let mpos = gi.min(es.group_mutes.len());
                    es.group_mutes.insert(mpos, *mute);
                    let spos = gi.min(es.group_solos.len());
                    es.group_solos.insert(spos, *solo);
                    for saved in sorted_zones {
                        let zpos = saved.index.min(plan.zones.len());
                        plan.zones.insert(zpos, saved.zone);
                        while es.zone_sample_names.len() < zpos {
                            es.zone_sample_names.push(String::new());
                        }
                        es.zone_sample_names.insert(zpos, saved.sample_name);
                        while es.zone_purged.len() < zpos {
                            es.zone_purged.push(None);
                        }
                        es.zone_purged.insert(zpos, saved.purged);
                        while es.zone_slices.len() < zpos {
                            es.zone_slices.push(Vec::new());
                        }
                        es.zone_slices.insert(zpos, saved.slices);
                    }
                }
                self.reinstall_with_mixer(part, Arc::new(plan), mixer_edits);
            }
            BeforeSnapshot::AddedZone { zone_index } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return;
                };
                if *zone_index < plan.zones.len() {
                    plan.zones.remove(*zone_index);
                }
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    if *zone_index < p.editor_state.zone_sample_names.len() {
                        p.editor_state.zone_sample_names.remove(*zone_index);
                    }
                    if *zone_index < p.editor_state.zone_purged.len() {
                        p.editor_state.zone_purged.remove(*zone_index);
                    }
                    if *zone_index < p.editor_state.zone_slices.len() {
                        p.editor_state.zone_slices.remove(*zone_index);
                    }
                }
                self.reinstall_part_plan(part, Arc::new(plan));
            }
            BeforeSnapshot::RemovedZone {
                zone_index,
                zone,
                sample_name,
                purged,
                slices,
            } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return;
                };
                let pos = (*zone_index).min(plan.zones.len());
                plan.zones.insert(pos, (**zone).clone());
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let es = &mut p.editor_state;
                    while es.zone_sample_names.len() < pos {
                        es.zone_sample_names.push(String::new());
                    }
                    es.zone_sample_names.insert(pos, sample_name.clone());
                    while es.zone_purged.len() < pos {
                        es.zone_purged.push(None);
                    }
                    es.zone_purged.insert(pos, *purged);
                    while es.zone_slices.len() < pos {
                        es.zone_slices.push(Vec::new());
                    }
                    es.zone_slices.insert(pos, slices.clone());
                }
                self.reinstall_part_plan(part, Arc::new(plan));
            }
            BeforeSnapshot::AddedBus { bus_index } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return;
                };
                if *bus_index > 0 && *bus_index < plan.buses.len() {
                    plan.buses.remove(*bus_index);
                    for g in &mut plan.groups {
                        if g.bus == *bus_index {
                            g.bus = 0;
                        } else if g.bus > *bus_index {
                            g.bus -= 1;
                        }
                    }
                }
                self.reinstall_part_plan(part, Arc::new(plan));
            }
            BeforeSnapshot::RemovedBus {
                bus_index,
                bus,
                mixer_edits,
                group_buses,
                bus_sends,
            } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return;
                };
                let pos = (*bus_index).min(plan.buses.len());
                plan.buses.insert(pos, (**bus).clone());
                for (g, &prev_bus) in plan.groups.iter_mut().zip(group_buses) {
                    g.bus = prev_bus.min(plan.buses.len().saturating_sub(1));
                }
                for (b, prev_sends) in plan.buses.iter_mut().zip(bus_sends) {
                    b.sends = prev_sends.clone();
                }
                self.reinstall_with_mixer(part, Arc::new(plan), mixer_edits);
            }
            BeforeSnapshot::AddedLfo { group, lfo_index } => {
                self.mutate_group_structural(part, generation, *group, |g| {
                    if *lfo_index < g.lfos.len() {
                        g.lfos.remove(*lfo_index);
                    }
                });
            }
            BeforeSnapshot::RemovedLfo {
                group,
                lfo_index,
                lfo,
                prev_mods,
                prev_shapers,
                prev_oneshot_mask,
            } => {
                let restored = *lfo;
                let restored_mods = prev_mods.clone();
                let restored_shapers = prev_shapers.clone();
                let touches_start = restored_mods
                    .iter()
                    .any(|m| m.route.target == ir::ParamAddr::SampleStart);
                self.mutate_group_structural(part, generation, *group, |g| {
                    let pos = (*lfo_index).min(g.lfos.len());
                    g.lfos.insert(pos, restored);
                    g.mods = restored_mods;
                    g.shapers = restored_shapers;
                    g.lfo_oneshot_mask = *prev_oneshot_mask;
                    g.refresh_mod_mask();
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            BeforeSnapshot::AddedModEnvelope { group, prev_len } => {
                self.mutate_group_structural(part, generation, *group, |g| {
                    g.envelopes.truncate(*prev_len);
                });
            }
            BeforeSnapshot::GroupModEnvelope {
                group,
                envelope_index,
                envelope,
            } => {
                let restored = envelope.clone();
                self.mutate_group_structural(part, generation, *group, |g| {
                    if let Some(slot) = g.envelopes.get_mut(*envelope_index) {
                        *slot = restored;
                    }
                });
            }
            BeforeSnapshot::RemovedModEnvelope {
                group,
                envelope_index,
                envelope,
                prev_mods,
                prev_shapers,
                prev_tempo_sync_mask,
            } => {
                let restored = envelope.clone();
                let restored_mods = prev_mods.clone();
                let restored_shapers = prev_shapers.clone();
                let touches_start = restored_mods
                    .iter()
                    .any(|m| m.route.target == ir::ParamAddr::SampleStart);
                self.mutate_group_structural(part, generation, *group, |g| {
                    let pos = (*envelope_index).min(g.envelopes.len());
                    g.envelopes.insert(pos, restored);
                    g.mods = restored_mods;
                    g.shapers = restored_shapers;
                    g.env_tempo_sync_mask = *prev_tempo_sync_mask;
                    g.refresh_mod_mask();
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            BeforeSnapshot::AddedMacro { macro_index } => {
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && *macro_index < p.editor_state.macros.len()
                {
                    p.editor_state.macros.remove(*macro_index);
                    for (i, m) in p.editor_state.macros.iter_mut().enumerate() {
                        m.index = i;
                    }
                }
            }
            BeforeSnapshot::RemovedMacro {
                macro_index,
                previous,
            } => {
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let pos = (*macro_index).min(p.editor_state.macros.len());
                    p.editor_state.macros.insert(pos, previous.clone());
                    for (i, m) in p.editor_state.macros.iter_mut().enumerate() {
                        m.index = i;
                    }
                }
            }
            BeforeSnapshot::MacroState {
                macro_index,
                previous,
            } => {
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Some(cell) = p.editor_state.macros.get_mut(*macro_index)
                {
                    *cell = previous.clone();
                }
            }
        }
    }

    /// Authoritative entry point for applying an Editor Mode operation onto
    /// `part`: captures baseline on first edit, computes exact lossless
    /// `BeforeSnapshot`, syncs `Part.plan` + `Engine`, and records into
    /// `moose_core::undo::History`.
    pub fn apply_editor_op(
        &mut self,
        part: usize,
        tx_id: u64,
        forward: EditOp,
    ) -> Option<(bool, Option<u64>)> {
        self.apply_editor_op_with_saved(part, tx_id, forward, None)
    }

    pub(crate) fn apply_editor_op_with_saved(
        &mut self,
        part: usize,
        tx_id: u64,
        forward: EditOp,
        saved: Option<&[Vec<String>]>,
    ) -> Option<(bool, Option<u64>)> {
        if matches!(forward, EditOp::RecompileScript { .. }) {
            self.drain_captures();
        }
        // Ensure unmodified baseline is captured BEFORE the first mutation.
        let needs_baseline = self
            .parts
            .get(part)?
            .as_ref()?
            .editor_state
            .baseline
            .is_none();
        if needs_baseline
            && let Some(base) = self.capture_ab_snapshot(part)
            && let Some(Some(p)) = self.parts.get_mut(part)
        {
            p.editor_state.baseline = Some(base);
        }
        // If previewing Original via A/B, switch back to Edited before applying a new edit
        // so the unmodified baseline stays intact.
        let in_original = self.parts.get(part)?.as_ref()?.editor_state.ab.second();
        if in_original {
            let _ = self.toggle_ab_live(part);
        }

        if let Some(Some(p)) = self.parts.get_mut(part)
            && let Some(plan) = p.plan.as_mut()
        {
            let mut prepare = |scope, slot| {
                if let Some(at) = scope_to_rack_at(scope) {
                    p.mixer.prepare_editor_slot(plan, at, slot);
                }
            };
            match &forward {
                EditOp::SetEffectParam { scope, slot, .. }
                | EditOp::SetEffectParams { scope, slot, .. }
                | EditOp::SetEffectBypass { scope, slot, .. }
                | EditOp::InsertEffect { scope, slot, .. }
                | EditOp::RemoveEffect { scope, slot } => prepare(*scope, *slot),
                EditOp::MoveEffect { scope, from, to } => {
                    prepare(*scope, *from);
                    prepare(*scope, *to);
                }
                _ => {}
            }
        }
        let mut before = self.capture_before_snapshot(part, &forward);
        let original = if matches!(before, BeforeSnapshot::ScriptCompile { .. }) {
            self.part(part)?.plan.clone()
        } else {
            None
        };
        if let (Some(saved), EditOp::RecompileScript { slot }) = (saved, &forward) {
            self.recompile_script_slot(part, self.part_generation(part)?, *slot, Some(saved));
        } else if !self.execute_edit_op(part, &forward) {
            return None;
        }
        let p = self.parts.get_mut(part)?.as_mut()?;
        // Retain only changed programs. Unrelated slots can carry large sample
        // tables that would otherwise be duplicated for every undo step.
        if let BeforeSnapshot::ScriptCompile {
            slot, prev_scripts, ..
        } = &mut before
            && let Some((old, new)) = original.as_ref().zip(p.plan.as_ref())
            && !Arc::ptr_eq(old, new)
            && p.editor_state
                .script_diagnostics
                .get(usize::from(*slot))
                .is_none_or(Vec::is_empty)
        {
            for (i, (a, b)) in old.scripts.iter().zip(&new.scripts).enumerate() {
                // A sibling Lua VM can be rebuilt after this edit. Undo restores
                // all runtime channels, so keep their matching executables.
                if i == usize::from(*slot) || a.is_foreign() || !a.executable.ptr_eq(&b.executable)
                {
                    prev_scripts.push((i, a.clone()));
                }
            }
        }
        p.modified = true;
        p.editor_state.edit_dirty = true;
        let res = p.editor_state.record_delta(tx_id, forward, before);
        self.request_edit_frame(part);
        Some(res)
    }

    /// Back-compat wrapper called by `extra.rs::Rack::apply_edit`: ignores any
    /// caller-supplied `inverse` and always computes exact lossless `BeforeSnapshot`.
    pub(super) fn apply_edit_live(
        &mut self,
        part: usize,
        tx_id: u64,
        forward: EditOp,
        _inverse: EditOp,
    ) -> Option<(bool, Option<u64>)> {
        self.apply_editor_op(part, tx_id, forward)
    }

    pub(super) fn undo_edit_live(&mut self, part: usize) -> Option<EditOp> {
        self.drain_captures();
        let in_original = self.parts.get(part)?.as_ref()?.editor_state.ab.second();
        if in_original {
            let _ = self.toggle_ab_live(part);
        }
        let delta = self
            .parts
            .get_mut(part)?
            .as_mut()?
            .editor_state
            .history
            .undo_delta()?;
        self.apply_before_snapshot(part, &delta.before);
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.modified = p.editor_state.history.delta_count() > 0;
            p.editor_state.delta_saved = false;
            p.editor_state.edit_dirty = true;
            p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
        }
        self.request_edit_frame(part);
        Some(delta.forward)
    }

    pub(super) fn redo_edit_live(&mut self, part: usize) -> Option<EditOp> {
        self.drain_captures();
        let in_original = self.parts.get(part)?.as_ref()?.editor_state.ab.second();
        if in_original {
            let _ = self.toggle_ab_live(part);
        }
        let delta = self
            .parts
            .get_mut(part)?
            .as_mut()?
            .editor_state
            .history
            .redo_delta()?;
        let _ = self.execute_edit_op(part, &delta.forward);
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.modified = true;
            p.editor_state.delta_saved = false;
            p.editor_state.edit_dirty = true;
            p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
        }
        self.request_edit_frame(part);
        Some(delta.forward)
    }

    /// Real A/B Compare via [`moose_core::compare::Compare<AbSnapshot>`]:
    /// toggling to Original genuinely restores the unmodified baseline onto
    /// `Part.plan` and the live `Engine`; toggling back restores the edited
    /// state losslessly; DAW session `editor_ops` are NEVER erased.
    pub(super) fn toggle_ab_live(&mut self, part: usize) -> Option<bool> {
        let current = self.capture_ab_snapshot(part)?;
        let (target, is_orig) = {
            let p = self.parts.get_mut(part)?.as_mut()?;
            let es = &mut p.editor_state;
            if !es.ab.second() {
                // Switching Edited -> Original: load immutable unmodified baseline into `other`.
                let base = es.baseline.clone().unwrap_or_else(|| current.clone());
                es.ab.copy(base);
            }
            let next = es.ab.switch(current);
            let is_orig = es.ab.second();
            es.history.set_ab_original(is_orig);
            (next, is_orig)
        };
        self.restore_ab_snapshot(part, target);
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.editor_state.edit_dirty = true;
            p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
        }
        self.request_edit_frame(part);
        Some(is_orig)
    }

    /// Executes a semantic-ID parameter update from DAW host automation
    /// (`KontraParams::slots[0..512]`) WITHOUT recording an undo step.
    pub fn apply_semantic_param(&mut self, part: usize, semantic_id: &str, value: f32) -> bool {
        if let Some(rest) = semantic_id.strip_prefix("macro:") {
            let Ok(idx) = rest.parse::<usize>() else {
                return false;
            };
            let bindings: Vec<EditorMacroBinding> = {
                let Some(Some(p)) = self.parts.get_mut(part) else {
                    return false;
                };
                let Some(m) = p.editor_state.macros.get_mut(idx) else {
                    return false;
                };
                m.value = value.clamp(0.0, 1.0);
                p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
                m.bindings.clone()
            };
            let norm = value.clamp(0.0, 1.0);
            for b in bindings {
                let mapped = (b.min + norm * (b.max - b.min)).clamp(0.0, 1.0);
                let _ = self.apply_semantic_param(part, &b.target_id, mapped);
            }
            return true;
        }

        let Some(rest) = semantic_id.strip_prefix("editor:") else {
            return false;
        };
        let Some(op) = self.resolve_semantic_edit_op(part, rest, value.clamp(0.0, 1.0)) else {
            return false;
        };
        if !self.execute_edit_op(part, &op) {
            return false;
        }
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.editor_state.edit_dirty = true;
            p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
        }
        self.request_edit_frame(part);
        true
    }

    fn resolve_semantic_edit_op(&self, part: usize, id: &str, norm: f32) -> Option<EditOp> {
        let norm = norm.clamp(0.0, 1.0);
        let p = self.parts.get(part)?.as_ref()?;
        let plan = p.plan.as_deref()?;
        let es = &p.editor_state;
        let norm_to_db = |n: f32| -60.0 + n * 72.0; // -60 dB .. +12 dB
        let norm_to_pan = |n: f32| -1.0 + n * 2.0; // -1.0 .. +1.0
        let norm_to_tune = |n: f32| -24.0 + n * 48.0; // -24 .. +24 semitones
        let norm_to_env_ms = |n: f32| n * n * 5000.0; // 0 .. 5000 ms perceptual curve
        let norm_to_rel_ms = |n: f32| 5.0 + n * n * 9995.0; // 5 .. 10000 ms perceptual curve
        let parts: Vec<&str> = id.split('.').collect();
        match parts.as_slice() {
            ["instrument", "volume_db"] => Some(EditOp::SetInstrumentMix {
                volume_db: norm_to_db(norm),
                pan: es.instrument_mix.1,
                tune_semitones: es.instrument_mix.2,
            }),
            ["instrument", "pan"] => Some(EditOp::SetInstrumentMix {
                volume_db: gain_to_db(es.instrument_mix.0),
                pan: norm_to_pan(norm),
                tune_semitones: es.instrument_mix.2,
            }),
            ["instrument", "tune"] => Some(EditOp::SetInstrumentMix {
                volume_db: gain_to_db(es.instrument_mix.0),
                pan: es.instrument_mix.1,
                tune_semitones: norm_to_tune(norm),
            }),
            ["bus", b_s, field] => {
                let bus = b_s.parse::<usize>().ok()?;
                let b = plan.buses.get(bus)?;
                match *field {
                    "volume_db" => Some(EditOp::SetBusMix {
                        bus,
                        volume_db: norm_to_db(norm),
                        pan: b.pan,
                    }),
                    "pan" => Some(EditOp::SetBusMix {
                        bus,
                        volume_db: gain_to_db(b.gain),
                        pan: norm_to_pan(norm),
                    }),
                    "mute" => Some(EditOp::SetBusMute {
                        bus,
                        muted: norm >= 0.5,
                    }),
                    "solo" => Some(EditOp::SetBusSolo {
                        bus,
                        solo: norm >= 0.5,
                    }),
                    _ => None,
                }
            }
            ["group", g_s, field] => {
                let group = g_s.parse::<usize>().ok()?;
                let g = plan.groups.get(group)?;
                match *field {
                    "volume_db" => Some(EditOp::SetGroupGainPanTune {
                        group,
                        volume_db: norm_to_db(norm),
                        pan: g.level.pan,
                        tune_semitones: g.level.tune as f32,
                    }),
                    "pan" => Some(EditOp::SetGroupGainPanTune {
                        group,
                        volume_db: gain_to_db(g.level.gain),
                        pan: norm_to_pan(norm),
                        tune_semitones: g.level.tune as f32,
                    }),
                    "tune" => Some(EditOp::SetGroupGainPanTune {
                        group,
                        volume_db: gain_to_db(g.level.gain),
                        pan: g.level.pan,
                        tune_semitones: norm_to_tune(norm),
                    }),
                    "mute" => Some(EditOp::SetGroupMute {
                        group,
                        muted: norm >= 0.5,
                    }),
                    _ => None,
                }
            }
            ["group", g_s, "env", stage] => {
                let group = g_s.parse::<usize>().ok()?;
                let g = plan.groups.get(group)?;
                let sr = self.rate.max(1) as f32;
                let to_ms = |fr: u32| (fr as f32 / sr) * 1000.0;
                let mut attack_ms = to_ms(g.envelope.attack);
                let mut hold_ms = to_ms(g.envelope.hold);
                let mut decay_ms = to_ms(g.envelope.decay);
                let mut sustain = g.envelope.sustain;
                let mut release_ms = to_ms(g.envelope.release);
                match *stage {
                    "attack_ms" => attack_ms = norm_to_env_ms(norm),
                    "hold_ms" => hold_ms = norm_to_env_ms(norm),
                    "decay_ms" => decay_ms = norm_to_env_ms(norm),
                    "sustain" => sustain = norm,
                    "release_ms" => release_ms = norm_to_rel_ms(norm),
                    _ => return None,
                }
                Some(EditOp::SetGroupEnvelope {
                    group,
                    attack_ms,
                    hold_ms,
                    decay_ms,
                    sustain,
                    release_ms,
                })
            }
            ["mod", g_s, r_s, "depth"] => Some(EditOp::SetModRouteDepth {
                group: g_s.parse().ok()?,
                route: r_s.parse().ok()?,
                depth: norm_to_pan(norm),
            }),
            ["fx", rack_kind, slot_s, "param", param_s] => {
                let part_u8 = u8::try_from(part).ok()?;
                let rack = match *rack_kind {
                    "inserts" => EditorRack::Inserts,
                    "sends" => EditorRack::Sends,
                    "main" => EditorRack::Main,
                    _ => return None,
                };
                Some(EditOp::SetEffectParam {
                    scope: EditScope::Rack {
                        part: part_u8,
                        rack,
                    },
                    slot: slot_s.parse().ok()?,
                    param: param_s.parse().ok()?,
                    value: norm,
                })
            }
            ["fx", rack_kind, owner_s, slot_s, "param", param_s] => {
                let part_u8 = u8::try_from(part).ok()?;
                let owner = owner_s.parse::<usize>().ok()?;
                let rack = match *rack_kind {
                    "group" => EditorRack::Group(owner),
                    "bus" => EditorRack::Bus(owner),
                    _ => return None,
                };
                Some(EditOp::SetEffectParam {
                    scope: EditScope::Rack {
                        part: part_u8,
                        rack,
                    },
                    slot: slot_s.parse().ok()?,
                    param: param_s.parse().ok()?,
                    value: norm,
                })
            }
            _ => None,
        }
    }

    /// Executes one [`EditOp`] against BOTH the authoritative `Part.plan`
    /// (preventing split-brain drift on subsequent `SwapGroup` / `Zones`) AND
    /// the live audio thread (`Command::LiveEdit` / `Command::Zones` /
    /// `Command::Effect` / `Command::SwapGroup` / `Command::Install`).
    ///
    /// Returns `true` when the edit applied, or `false` if validation/loading failed
    /// (so callers do not record a bogus undo step).
    pub(super) fn execute_edit_op(&mut self, part: usize, op: &EditOp) -> bool {
        use kontra_engine::edit::LiveEdit as L;
        let Some(generation) = self.part_generation(part) else {
            return false;
        };
        let rate = self.rate.max(1);
        match op.clone() {
            EditOp::SetInstrumentMix {
                volume_db,
                pan,
                tune_semitones,
            } => {
                let gain = db_to_gain(volume_db);
                let pan = pan.clamp(-1.0, 1.0);
                let tune = tune_semitones.clamp(-36.0, 36.0);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.editor_state.instrument_mix = (gain, pan, tune);
                    if let Some(plan_arc) = p.plan.as_mut() {
                        let plan = Arc::make_mut(plan_arc);
                        plan.output.volume_db = volume_db;
                        plan.output.pan = pan;
                    }
                }
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::InstrumentMix {
                        gain,
                        pan,
                        tune: f64::from(tune),
                    },
                });
            }
            EditOp::SetBusMix {
                bus,
                volume_db,
                pan,
            } => {
                let gain = db_to_gain(volume_db).max(0.0);
                let pan = pan.clamp(-1.0, 1.0);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    if let Ok(b) = u16::try_from(bus) {
                        p.mixer
                            .note_param(ir::Scope::Bus(b), ir::ParamAddr::Volume, gain);
                        p.mixer
                            .note_param(ir::Scope::Bus(b), ir::ParamAddr::Pan, pan);
                    }
                    if let Some(plan_arc) = p.plan.as_mut() {
                        let plan = Arc::make_mut(plan_arc);
                        if let Some(b) = plan.buses.get_mut(bus) {
                            b.gain = gain;
                            b.pan = pan;
                        }
                    }
                }
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::BusMix { bus, gain, pan },
                });
            }
            EditOp::SetBusMute { bus, muted } => {
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Some(plan_arc) = p.plan.as_mut()
                {
                    let plan = Arc::make_mut(plan_arc);
                    if let Some(b) = plan.buses.get_mut(bus) {
                        b.muted = muted;
                    }
                }
                if let Ok(b) = u16::try_from(bus) {
                    self.set_bus_mute(part, b, muted);
                }
            }
            EditOp::SetBusSolo { bus, solo } => {
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Some(plan_arc) = p.plan.as_mut()
                {
                    let plan = Arc::make_mut(plan_arc);
                    if let Some(b) = plan.buses.get_mut(bus) {
                        b.solo = solo;
                    }
                }
                if let Ok(b) = u16::try_from(bus) {
                    self.set_bus_solo(part, b, solo);
                }
            }
            EditOp::SetBusSend {
                bus,
                send,
                level_db,
            } => {
                let level = db_to_gain(level_db).max(0.0);
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Some(plan_arc) = p.plan.as_mut()
                {
                    let plan = Arc::make_mut(plan_arc);
                    if let Some(s) = plan
                        .buses
                        .get_mut(bus)
                        .and_then(|b| b.sends.get_mut(usize::from(send)))
                    {
                        s.level = level;
                        if let Ok(id) = u16::try_from(bus) {
                            p.mixer.note_param(
                                ir::Scope::Bus(id),
                                ir::ParamAddr::BusSend { send },
                                level,
                            );
                        }
                    }
                }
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
            EditOp::AddBus { name } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return false;
                };
                let bus_name = if name.is_empty() {
                    format!("Bus {}", plan.buses.len() + 1)
                } else {
                    name
                };
                plan.buses.push(kontra_engine::Bus {
                    name: bus_name,
                    gain: 1.0,
                    pan: 0.0,
                    inserts: Vec::new(),
                    sends: Vec::new(),
                    to_main: true,
                    output: 0,
                    muted: false,
                    solo: false,
                    solo_safe: false,
                    enabled: true,
                    mono: false,
                    mods: Vec::new(),
                    blends: Vec::new(),
                    lfos: Vec::new(),
                });
                self.reinstall_part_plan(part, Arc::new(plan));
            }
            EditOp::RemoveBus { bus } => {
                if bus == 0 {
                    return false;
                }
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return false;
                };
                if bus >= plan.buses.len() {
                    return false;
                }
                plan.buses.remove(bus);
                for g in &mut plan.groups {
                    if g.bus == bus {
                        g.bus = 0;
                    } else if g.bus > bus {
                        g.bus -= 1;
                    }
                }
                for b in &mut plan.buses {
                    b.sends.retain(|s| s.bus != bus);
                    for s in &mut b.sends {
                        if s.bus > bus {
                            s.bus -= 1;
                        }
                    }
                }
                let Some(p) = self.part(part) else {
                    return false;
                };
                let edits = mixer_after_removal(p, None, Some(bus));
                self.reinstall_with_mixer(part, Arc::new(plan), &edits);
            }
            EditOp::SetBusOutput { bus, output } => {
                let max_out = (super::OUTPUTS as u8).saturating_sub(1);
                let out = output.min(max_out);
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return false;
                };
                let Some(b) = plan.buses.get_mut(bus) else {
                    return false;
                };
                b.output = out;
                b.to_main = true;
                let dest_ch = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .map_or(out, |p| p.mix.output.saturating_add(out));
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Ok(bus_u16) = u16::try_from(bus)
                {
                    p.mixer.route(bus_u16, out);
                }
                let racks =
                    PreparedRacks::build(&plan, rate, false, &[], &[]).route(&plan, rate, bus);
                let plan_arc = Arc::new(plan);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.plan = Some(Arc::clone(&plan_arc));
                }
                self.console.ensure_visible(dest_ch);
                self.send_plan_swap(part, generation, plan_arc, Box::default(), Some(racks));
            }
            EditOp::AddGroup { name } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return false;
                };
                let mut g = kontra_engine::Group::standard();
                g.name = if name.is_empty() {
                    format!("Group {}", plan.groups.len() + 1)
                } else {
                    name
                };
                plan.groups.push(g);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.editor_state.group_mutes.push(false);
                    p.editor_state.group_solos.push(false);
                }
                self.reinstall_part_plan(part, Arc::new(plan));
            }
            EditOp::RemoveGroup { group } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return false;
                };
                if group >= plan.groups.len() {
                    return false;
                }
                plan.groups.remove(group);
                let mut keep_indices = Vec::with_capacity(plan.zones.len());
                let mut new_zones = Vec::with_capacity(plan.zones.len());
                for (zi, mut z) in plan.zones.into_iter().enumerate() {
                    let zg = z.group as usize;
                    if zg == group {
                        continue;
                    }
                    if zg > group {
                        z.group = z.group.saturating_sub(1);
                    }
                    keep_indices.push(zi);
                    new_zones.push(z);
                }
                plan.zones = new_zones;
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let es = &mut p.editor_state;
                    if group < p.script.level_overrides.len() {
                        p.script.level_overrides.remove(group);
                    }
                    if group < es.group_mutes.len() {
                        es.group_mutes.remove(group);
                    }
                    if group < es.group_solos.len() {
                        es.group_solos.remove(group);
                    }
                    es.zone_sample_names = keep_indices
                        .iter()
                        .map(|&zi| es.zone_sample_names.get(zi).cloned().unwrap_or_default())
                        .collect();
                    es.zone_purged = keep_indices
                        .iter()
                        .map(|&zi| es.zone_purged.get(zi).copied().flatten())
                        .collect();
                    es.zone_slices = keep_indices
                        .iter()
                        .map(|&zi| es.zone_slices.get(zi).cloned().unwrap_or_default())
                        .collect();
                }
                let Some(p) = self.part(part) else {
                    return false;
                };
                let edits = mixer_after_removal(p, Some(group), None);
                self.reinstall_with_mixer(part, Arc::new(plan), &edits);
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
                    let updates: Vec<(usize, bool)> = (0..es.group_mutes.len())
                        .map(|g| (g, es.effective_group_mute(g)))
                        .collect();
                    if let Some(plan_arc) = p.plan.as_mut() {
                        let plan = Arc::make_mut(plan_arc);
                        for &(g, eff_mute) in &updates {
                            if let Some(gr) = plan.groups.get_mut(g) {
                                gr.muted = eff_mute;
                            }
                        }
                    }
                    updates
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
                    let updates: Vec<(usize, bool)> = (0..es.group_solos.len())
                        .map(|g| (g, es.effective_group_mute(g)))
                        .collect();
                    if let Some(plan_arc) = p.plan.as_mut() {
                        let plan = Arc::make_mut(plan_arc);
                        for &(g, eff_mute) in &updates {
                            if let Some(gr) = plan.groups.get_mut(g) {
                                gr.muted = eff_mute;
                            }
                        }
                    }
                    updates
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
                let edit = L::GroupPurged { group, purged };
                self.sync_group_live_edit_to_plan(part, edit);
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit,
                });
            }
            EditOp::SetGroupGainPanTune {
                group,
                volume_db,
                pan,
                tune_semitones,
            } => {
                let edit = L::GroupMix {
                    group,
                    gain: db_to_gain(volume_db),
                    pan,
                    tune: f64::from(tune_semitones),
                };
                self.sync_group_live_edit_to_plan(part, edit);
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit,
                });
            }
            EditOp::SetGroupSource {
                group,
                keytrack,
                speed,
                bus,
            } => {
                let edit = L::GroupSource {
                    group,
                    keytrack: f64::from(keytrack),
                    speed,
                    bus,
                };
                self.sync_group_live_edit_to_plan(part, edit);
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit,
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
                let mirror_env0 = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .is_some_and(|g| {
                        g.envelopes
                            .first()
                            .is_some_and(|bp| breakpoints_matches_ahdsr(bp, g.envelope, rate))
                    });
                let envelope = Ahdsr {
                    attack: to_frames(attack_ms),
                    hold: to_frames(hold_ms),
                    decay: to_frames(decay_ms),
                    sustain: sustain.clamp(0.0, 1.0),
                    release: to_frames(release_ms),
                    ..Ahdsr::GATE
                };
                let edit = L::GroupEnvelope { group, envelope };
                self.sync_group_live_edit_to_plan(part, edit);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.sounds.set_envelope(group, envelope);
                    p.editor_state.clear_group_envelope_sound_edits(group);
                }
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit,
                });
                if mirror_env0 {
                    let bp = ahdsr_frames_to_breakpoints(envelope, rate);
                    self.mutate_group_structural(part, generation, group, |g| {
                        if let Some(slot0) = g.envelopes.first_mut() {
                            *slot0 = bp;
                        }
                    });
                }
            }
            EditOp::AddModEnvelope {
                group,
                attack_ms,
                hold_ms,
                decay_ms,
                sustain,
                release_ms,
            } => {
                let can_add = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .is_some_and(|g| {
                        let needed = if g.envelopes.is_empty() { 2 } else { 1 };
                        g.envelopes.len() + needed <= MAX_GROUP_ENVELOPES
                    });
                if !can_add {
                    return false;
                }
                let bp = ahdsr_ms_to_breakpoints(attack_ms, hold_ms, decay_ms, sustain, release_ms);
                self.mutate_group_structural(part, generation, group, |g| {
                    if g.envelopes.is_empty() {
                        g.envelopes
                            .push(ahdsr_frames_to_breakpoints(g.envelope, rate));
                    }
                    if g.envelopes.len() < MAX_GROUP_ENVELOPES {
                        g.envelopes.push(bp);
                    }
                });
            }
            EditOp::SetModEnvelope {
                group,
                envelope,
                attack_ms,
                hold_ms,
                decay_ms,
                sustain,
                release_ms,
            } => {
                let editable = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .and_then(|g| g.envelopes.get(envelope))
                    .is_some_and(is_editable_ahdsr);
                if !editable {
                    return false;
                }
                let next =
                    ahdsr_ms_to_breakpoints(attack_ms, hold_ms, decay_ms, sustain, release_ms);
                self.mutate_group_structural(part, generation, group, |g| {
                    if let Some(slot) = g.envelopes.get_mut(envelope)
                        && is_editable_ahdsr(slot)
                    {
                        for (dst, src) in slot.points.iter_mut().zip(next.points.iter()) {
                            dst.ms = src.ms;
                            dst.level = src.level;
                        }
                    }
                });
            }
            EditOp::RemoveModEnvelope { group, envelope } => {
                let valid = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .is_some_and(|g| envelope >= 1 && envelope < g.envelopes.len());
                if !valid {
                    return false;
                }
                let mut touches_start = false;
                self.mutate_group_structural(part, generation, group, |g| {
                    touches_start = remove_env_and_remap_group(g, envelope);
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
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
                let edit = L::GroupLfo {
                    group,
                    lfo,
                    wave,
                    rate_hz,
                    fade_ms,
                    phase,
                    free_clock,
                };
                self.sync_group_live_edit_to_plan(part, edit);
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit,
                });
            }
            EditOp::SetGroupLfoCurve { group, lfo, knots } => {
                let valid = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .is_some_and(|g| lfo < g.lfos.len());
                if !valid {
                    return false;
                }
                let curve = editor_knots_to_mseg_curve(&knots);
                self.mutate_group_structural(part, generation, group, |g| {
                    if let Some(slot) = g.lfos.get_mut(lfo) {
                        slot.wave = ir::Wave::Curve(curve);
                    }
                });
            }
            EditOp::AddLfo {
                group,
                wave,
                rate_hz,
            } => {
                let can_add = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .is_some_and(|g| g.lfos.len() < MAX_GROUP_LFOS);
                if !can_add {
                    return false;
                }
                let lfo = ir::Lfo {
                    wave: code_to_wave(wave),
                    rate: ir::Rate::Hz(rate_hz.clamp(0.01, 50.0)),
                    phase: 0.0,
                    fade_ms: 0.0,
                    clock: ir::Clock::Voice,
                };
                self.mutate_group_structural(part, generation, group, |g| {
                    if g.lfos.len() < MAX_GROUP_LFOS {
                        g.lfos.push(lfo);
                    }
                });
            }
            EditOp::RemoveLfo { group, lfo } => {
                let valid = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .is_some_and(|g| lfo < g.lfos.len());
                if !valid {
                    return false;
                }
                let mut touches_start = false;
                self.mutate_group_structural(part, generation, group, |g| {
                    touches_start = remove_lfo_and_remap_group(g, lfo);
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            EditOp::SetEffectBypass {
                scope,
                slot,
                bypassed,
            } => {
                let Some(at) = scope_to_rack_at(scope) else {
                    return false;
                };
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Some(plan_arc) = p.plan.as_mut()
                {
                    let plan = Arc::make_mut(plan_arc);
                    if let Some(Some(eff)) = plan.slot_mut(at, slot) {
                        eff.bypass = bypassed;
                        p.mixer.editor_control(
                            at,
                            slot,
                            kontra_protocol::mixer::SlotEdit::Bypass(bypassed),
                        );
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
                return self.set_effect_params(part, generation, scope, slot, &[(param, value)]);
            }
            EditOp::SetEffectParams {
                scope,
                slot,
                values,
            } => return self.set_effect_params(part, generation, scope, slot, &values),
            EditOp::InsertEffect {
                scope,
                slot,
                effect_kind,
            } => {
                let Some(at) = scope_to_rack_at(scope) else {
                    return false;
                };
                let Some(effect) = crate::kinds::unit(&effect_kind, at) else {
                    return false;
                };
                self.replace_rack_effect(part, generation, at, slot, Some(effect));
            }
            EditOp::RemoveEffect { scope, slot } => {
                let Some(at) = scope_to_rack_at(scope) else {
                    return false;
                };
                self.replace_rack_effect(part, generation, at, slot, None);
            }
            EditOp::MoveEffect { scope, from, to } => {
                let Some(at) = scope_to_rack_at(scope) else {
                    return false;
                };
                self.swap_rack_slots(part, generation, at, from, to, true);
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
                let edit = L::ModRouteDepth {
                    group,
                    route,
                    depth,
                };
                self.sync_group_live_edit_to_plan(part, edit);
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit,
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
                let edit = L::ModRouteBypass {
                    group,
                    route,
                    bypassed,
                };
                self.sync_group_live_edit_to_plan(part, edit);
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit,
                });
                if touches_start {
                    self.invalidate_delays(part);
                }
            }
            EditOp::SetModRoute {
                group,
                route,
                source,
                target,
            } => {
                let Some(src) = parse_mod_source(&source) else {
                    return false;
                };
                let Some(g) = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                else {
                    return false;
                };
                let Some(existing) = g.mods.get(route) else {
                    return false;
                };
                let visible = route_source(g, existing.route.source);
                if matches!(
                    visible,
                    ir::Source::Script(_) | ir::Source::ScriptBipolar(_)
                ) || !source_available(g, src)
                {
                    return false;
                }
                let final_src = if format_mod_source(&visible).eq_ignore_ascii_case(source.trim()) {
                    existing.route.source
                } else {
                    src
                };
                let prev_target = existing.route.target;
                let (addr, law, span) =
                    if format_mod_target(&prev_target).eq_ignore_ascii_case(target.trim()) {
                        (prev_target, existing.route.law, existing.route.span)
                    } else if let Some(parsed) = parse_mod_target(&target, Some(&g.inserts)) {
                        parsed
                    } else {
                        return false;
                    };
                if matches!(addr, ir::ParamAddr::LfoParam { lfo, .. } if usize::from(lfo) >= g.lfos.len())
                {
                    return false;
                }
                let touches_start =
                    prev_target == ir::ParamAddr::SampleStart || addr == ir::ParamAddr::SampleStart;
                self.mutate_group_structural(part, generation, group, |g| {
                    if final_src == ir::Source::Envelope(0) && g.envelopes.is_empty() {
                        g.envelopes
                            .push(ahdsr_frames_to_breakpoints(g.envelope, rate));
                    }
                    if let Some(m) = g.mods.get_mut(route) {
                        m.name = format!("{source} -> {target}");
                        m.route.source = final_src;
                        if m.route.target != addr {
                            m.route.target = addr;
                            m.route.law = law;
                            m.route.span = span;
                        }
                        g.refresh_mod_mask();
                    }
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
                let Some(src) = parse_mod_source(&source) else {
                    return false;
                };
                let Some(g) = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                else {
                    return false;
                };
                let Some((addr, law, span)) = parse_mod_target(&target, Some(&g.inserts)) else {
                    return false;
                };
                if !source_available(g, src)
                    || matches!(addr, ir::ParamAddr::LfoParam { lfo, .. } if usize::from(lfo) >= g.lfos.len())
                {
                    return false;
                }
                self.mutate_group_structural(part, generation, group, |g| {
                    if src == ir::Source::Envelope(0) && g.envelopes.is_empty() {
                        g.envelopes
                            .push(ahdsr_frames_to_breakpoints(g.envelope, rate));
                    }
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
                let valid = self
                    .part(part)
                    .and_then(|p| p.plan.as_deref())
                    .and_then(|pl| pl.groups.get(group))
                    .is_some_and(|g| route < g.mods.len());
                if !valid {
                    return false;
                }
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
            EditOp::SetGroupName { group, name } | EditOp::RenameGroup { group, name } => {
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(g) = plan.groups.get_mut(group) {
                        g.name = name;
                    }
                });
            }
            EditOp::AddZone {
                group,
                path,
                key_lo,
                key_hi,
                root,
                vel_lo,
                vel_hi,
            } => {
                if path.trim().is_empty() {
                    return false;
                }
                let Some((sample, sample_rate, frames, display_name)) =
                    self.load_sample_from_path(Path::new(&path))
                else {
                    return false;
                };
                let lo = key_lo.min(127);
                let hi = key_hi.clamp(lo, 127);
                let vlo = vel_lo.clamp(1, 127);
                let vhi = vel_hi.clamp(vlo, 127);
                let root = root.min(127);
                let region = Region {
                    sample,
                    start: 0,
                    end: frames,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                };
                let mut zone = Zone::new(region, root, sample_rate);
                zone.keys = lo..=hi;
                zone.velocities = vlo..=vhi;
                let mut added_idx = None;
                self.mutate_plan_structural(part, generation, |plan| {
                    if plan.groups.is_empty() {
                        let mut g = kontra_engine::Group::standard();
                        g.name = "Group 1".to_owned();
                        plan.groups.push(g);
                    }
                    let g_idx = group.min(plan.groups.len().saturating_sub(1));
                    zone.group = g_idx as u32;
                    let next_id = plan
                        .zones
                        .iter()
                        .map(|z| z.id)
                        .max()
                        .unwrap_or(0)
                        .saturating_add(1);
                    zone.id = next_id;
                    added_idx = Some(plan.zones.len());
                    plan.zones.push(zone);
                });
                if let (Some(zi), Some(Some(p))) = (added_idx, self.parts.get_mut(part)) {
                    let es = &mut p.editor_state;
                    while es.zone_sample_names.len() < zi {
                        es.zone_sample_names.push(String::new());
                    }
                    es.zone_sample_names.push(display_name);
                    while es.zone_purged.len() < zi {
                        es.zone_purged.push(None);
                    }
                    es.zone_purged.push(None);
                    while es.zone_slices.len() < zi {
                        es.zone_slices.push(Vec::new());
                    }
                    es.zone_slices.push(Vec::new());
                }
            }
            EditOp::RemoveZone { zone, .. } => {
                let Some(mut plan) = self
                    .parts
                    .get(part)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.plan.as_deref().cloned())
                else {
                    return false;
                };
                if zone >= plan.zones.len() {
                    return false;
                }
                plan.zones.remove(zone);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let es = &mut p.editor_state;
                    if zone < es.zone_sample_names.len() {
                        es.zone_sample_names.remove(zone);
                    }
                    if zone < es.zone_purged.len() {
                        es.zone_purged.remove(zone);
                    }
                    if zone < es.zone_slices.len() {
                        es.zone_slices.remove(zone);
                    }
                }
                self.reinstall_part_plan(part, Arc::new(plan));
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
                        z.range_crossfades();
                    }
                });
            }
            EditOp::SetZoneVelRange { zone, lo, hi, .. } => {
                let lo = lo.clamp(1, 127);
                let hi = hi.clamp(lo, 127);
                let is_purged = self
                    .parts
                    .get_mut(part)
                    .and_then(Option::as_mut)
                    .is_some_and(|p| {
                        if let Some(Some(saved)) = p.editor_state.zone_purged.get_mut(zone) {
                            *saved = (lo, hi);
                            true
                        } else {
                            false
                        }
                    });
                if !is_purged {
                    self.mutate_plan_structural(part, generation, |plan| {
                        if let Some(z) = plan.zones.get_mut(zone) {
                            z.velocities = lo..=hi;
                            z.range_crossfades();
                        }
                    });
                }
            }
            EditOp::SetZoneCrossfade {
                zone,
                key_in,
                key_out,
                vel_in,
                vel_out,
                ..
            } => {
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(zone) {
                        z.fades = [(vel_in, vel_out), (key_in, key_out)];
                        z.range_crossfades();
                    }
                });
            }
            EditOp::SetZoneSlice {
                zone,
                slices,
                zero_crossing_snap,
                ..
            } => {
                let mut sorted = slices;
                if zero_crossing_snap
                    && let Some(Some(p)) = self.parts.get(part)
                    && let Some(z) = p.plan.as_deref().and_then(|plan| plan.zones.get(zone))
                {
                    let there = p.editor_state.zone_slices.get(zone);
                    let sample = &z.region.sample;
                    let last = sample.frames().saturating_sub(1);
                    for slice in &mut sorted {
                        if there.is_some_and(|there| there.contains(slice)) {
                            continue;
                        }
                        let at = snap_to_zero_crossing(sample, u64::from(*slice), 0, last, 512);
                        *slice = u32::try_from(at).unwrap_or(*slice);
                    }
                }
                sorted.sort_unstable();
                sorted.dedup();
                let all_slices = {
                    let Some(Some(p)) = self.parts.get_mut(part) else {
                        return false;
                    };
                    let es = &mut p.editor_state;
                    if zone >= es.zone_slices.len() {
                        es.zone_slices.resize(zone + 1, Vec::new());
                    }
                    if let Some(cell) = es.zone_slices.get_mut(zone) {
                        *cell = sorted.clone();
                    }
                    es.zone_slices.clone()
                };
                self.mutate_plan_structural(part, generation, |plan| {
                    let Some(target_zone_id) = plan.zones.get(zone).map(|z| z.id) else {
                        return;
                    };
                    // Ensure every zone has a unique non-zero id if zone_table needs seeding
                    let needs_table = plan.zone_table.len() < plan.zones.len()
                        || plan.zone_table.row_of(target_zone_id).is_none();
                    if needs_table {
                        let mut next_id = plan
                            .zones
                            .iter()
                            .map(|z| z.id)
                            .max()
                            .unwrap_or(0)
                            .saturating_add(1);
                        let mut seen = std::collections::HashSet::with_capacity(plan.zones.len());
                        for z in &mut plan.zones {
                            if z.id == 0 || !seen.insert(z.id) {
                                z.id = next_id;
                                next_id = next_id.saturating_add(1);
                                seen.insert(z.id);
                            }
                        }
                        let mut table = kontra_engine::ZoneTable::from_zones(&plan.zones);
                        for (zi, sl) in all_slices.iter().enumerate() {
                            if zi < table.len() && !sl.is_empty() {
                                table.set_slices(zi, sl);
                            }
                        }
                        plan.zone_table = Arc::new(table);
                    }
                    if let Some(zid) = plan.zones.get(zone).map(|z| z.id) {
                        plan.set_zone_slices(zid, &sorted);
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
                        let max_frames = z.region.sample.frames().max(1);
                        let s = u64::from(start).min(max_frames.saturating_sub(1));
                        let e = u64::from(end).clamp(s + 1, max_frames);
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
                zero_crossing_snap,
                mode,
                ..
            } => {
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(zone) {
                        match mode {
                            LoopMode::Off => {
                                z.one_shot = false;
                                z.region.loops = None;
                            }
                            LoopMode::OneShot => {
                                z.one_shot = true;
                                z.region.loops = None;
                            }
                            LoopMode::Forward | LoopMode::PingPong => {
                                z.one_shot = false;
                                let alternating = mode == LoopMode::PingPong;
                                let max_frames = z.region.sample.frames();
                                let mut s = u64::from(start).min(max_frames);
                                let mut e = u64::from(end).min(max_frames);
                                if e > s {
                                    if zero_crossing_snap && max_frames >= 2 {
                                        s = snap_to_zero_crossing(
                                            &z.region.sample,
                                            s,
                                            0,
                                            e.saturating_sub(1),
                                            512,
                                        );
                                        e = snap_to_zero_crossing(
                                            &z.region.sample,
                                            e,
                                            s.saturating_add(1).min(max_frames),
                                            max_frames,
                                            512,
                                        );
                                    }
                                    let xfade = u64::from(crossfade).min(e.saturating_sub(s));
                                    let mut loops = z
                                        .region
                                        .loops
                                        .as_deref()
                                        .map(<[kontra_engine::Loop]>::to_vec)
                                        .unwrap_or_default();
                                    if let Some(first) = loops.first_mut() {
                                        // Preserve existing count, until_release, tune_ratio!
                                        first.start = s;
                                        first.end = e;
                                        first.crossfade = xfade;
                                        first.alternating = alternating;
                                    } else {
                                        loops.push(kontra_engine::Loop {
                                            start: s,
                                            end: e,
                                            crossfade: xfade,
                                            alternating,
                                            ..kontra_engine::Loop::default()
                                        });
                                    }
                                    z.region.loops = Some(loops.into());
                                } else {
                                    z.region.loops = None;
                                }
                            }
                        }
                    }
                });
            }
            EditOp::SetZonePurged { zone, purged, .. } => {
                let restore_vel = {
                    let Some(Some(p)) = self.parts.get_mut(part) else {
                        return false;
                    };
                    let es = &mut p.editor_state;
                    if zone >= es.zone_purged.len() {
                        es.zone_purged.resize(zone + 1, None);
                    }
                    if purged {
                        let already = es.zone_purged.get(zone).copied().flatten();
                        if already.is_none()
                            && let Some(z) = p.plan.as_deref().and_then(|pl| pl.zones.get(zone))
                            && let Some(cell) = es.zone_purged.get_mut(zone)
                        {
                            *cell = Some((*z.velocities.start(), *z.velocities.end()));
                        }
                        None
                    } else {
                        es.zone_purged
                            .get_mut(zone)
                            .and_then(Option::take)
                            .or(Some((1, 127)))
                    }
                };
                self.mutate_plan_structural(part, generation, |plan| {
                    if let Some(z) = plan.zones.get_mut(zone) {
                        if purged {
                            // Empty velocity range prevents voices from starting while
                            // preserving z.gain untouched!
                            z.velocities = std::ops::RangeInclusive::new(1, 0);
                        } else if let Some((lo, hi)) = restore_vel {
                            z.velocities = lo..=hi;
                        }
                    }
                });
            }
            EditOp::AutoMapZones { group, paths } => {
                let mapped = auto_map_filenames(&paths);
                let mut built = Vec::with_capacity(mapped.len());
                for m in mapped {
                    if let Some((sample, sample_rate, frames, name)) =
                        self.load_sample_from_path(Path::new(&m.path))
                    {
                        let region = Region {
                            sample,
                            start: 0,
                            end: frames,
                            loops: None,
                            mix: None,
                            table: None,
                            reverse: false,
                        };
                        let mut z = Zone::new(region, m.root, sample_rate);
                        z.keys = m.key_lo..=m.key_hi;
                        z.velocities = m.vel_lo..=m.vel_hi;
                        built.push((z, name));
                    }
                }
                if built.is_empty() {
                    return false;
                }
                let mut names_to_add = Vec::with_capacity(built.len());
                let mut base_len = 0usize;
                self.mutate_plan_structural(part, generation, |plan| {
                    if plan.groups.is_empty() {
                        let mut g = kontra_engine::Group::standard();
                        g.name = "Group 1".to_owned();
                        plan.groups.push(g);
                    }
                    let g_idx = group.min(plan.groups.len().saturating_sub(1));
                    base_len = plan.zones.len();
                    for (mut z, name) in built {
                        z.group = g_idx as u32;
                        plan.zones.push(z);
                        names_to_add.push(name);
                    }
                });
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let es = &mut p.editor_state;
                    while es.zone_sample_names.len() < base_len {
                        es.zone_sample_names.push(String::new());
                    }
                    while es.zone_purged.len() < base_len {
                        es.zone_purged.push(None);
                    }
                    while es.zone_slices.len() < base_len {
                        es.zone_slices.push(Vec::new());
                    }
                    for name in names_to_add {
                        es.zone_sample_names.push(name);
                        es.zone_purged.push(None);
                        es.zone_slices.push(Vec::new());
                    }
                }
            }
            EditOp::SetMpeCurve { points } => {
                let group_count = {
                    let Some(Some(p)) = self.parts.get_mut(part) else {
                        return false;
                    };
                    p.editor_state.mpe_curve = points;
                    p.plan.as_deref().map_or(0, |pl| pl.groups.len())
                };
                let table = mpe_curve_table(points);
                for gi in 0..group_count {
                    let tbl = table.clone();
                    self.mutate_group_structural(part, generation, gi, |g| {
                        let upsert_shaper = |shapers: &mut Vec<ir::Transfer>, src: ir::Source| {
                            if let Some((idx, slot)) = shapers
                                .iter_mut()
                                .enumerate()
                                .find(|(_, s)| s.source == src)
                            {
                                slot.table = tbl.clone();
                                idx
                            } else {
                                let idx = shapers.len();
                                shapers.push(ir::Transfer {
                                    source: src,
                                    table: tbl.clone(),
                                    smooth_s: 0.0,
                                    stepped: false,
                                });
                                idx
                            }
                        };
                        let pressure_idx = upsert_shaper(&mut g.shapers, ir::Source::Pressure);
                        let slide_idx = upsert_shaper(
                            &mut g.shapers,
                            ir::Source::NoteExpr(ir::NoteExpr::Brightness),
                        );
                        if let Ok(p_u8) = u8::try_from(pressure_idx) {
                            for m in &mut g.mods {
                                if matches!(
                                    m.route.source,
                                    ir::Source::Pressure
                                        | ir::Source::NoteExpr(ir::NoteExpr::Pressure)
                                ) {
                                    m.route.source = ir::Source::Shaped(p_u8);
                                }
                            }
                        }
                        if let Ok(s_u8) = u8::try_from(slide_idx) {
                            for m in &mut g.mods {
                                if matches!(
                                    m.route.source,
                                    ir::Source::Controller(74)
                                        | ir::Source::NoteExpr(ir::NoteExpr::Brightness)
                                ) {
                                    m.route.source = ir::Source::Shaped(s_u8);
                                }
                            }
                        }
                        g.refresh_mod_mask();
                    });
                }
            }
            EditOp::AddMacro {
                name,
                default_value,
            } => {
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let idx = p.editor_state.macros.len();
                    let v = default_value.clamp(0.0, 1.0);
                    let macro_name = if name.is_empty() {
                        format!("Macro {}", idx + 1)
                    } else {
                        name
                    };
                    p.editor_state.macros.push(EditorMacro {
                        index: idx,
                        name: macro_name,
                        value: v,
                        default_value: v,
                        bindings: Vec::new(),
                    });
                }
            }
            EditOp::RemoveMacro { macro_index } => {
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && macro_index < p.editor_state.macros.len()
                {
                    p.editor_state.macros.remove(macro_index);
                    for (i, m) in p.editor_state.macros.iter_mut().enumerate() {
                        m.index = i;
                    }
                } else {
                    return false;
                }
            }
            EditOp::BindMacro {
                macro_index,
                target_id,
                min,
                max,
            } => {
                if let Some(Some(p)) = self.parts.get_mut(part)
                    && let Some(m) = p.editor_state.macros.get_mut(macro_index)
                {
                    if let Some(existing) = m.bindings.iter_mut().find(|b| b.target_id == target_id)
                    {
                        existing.min = min;
                        existing.max = max;
                    } else {
                        m.bindings.push(EditorMacroBinding {
                            target_id,
                            min,
                            max,
                        });
                    }
                } else {
                    return false;
                }
            }
            EditOp::SetMacroValue { macro_index, value } => {
                return self.apply_semantic_param(part, &format!("macro:{macro_index}"), value);
            }
            EditOp::SetScriptSource { slot, source } => {
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let idx = usize::from(slot);
                    let es = &mut p.editor_state;
                    while es.script_sources.len() <= idx {
                        let n = es.script_sources.len() + 1;
                        es.script_names.push(format!("Slot {n}"));
                        es.script_languages
                            .push(default_script_language().to_owned());
                        es.script_sources.push(String::new());
                        es.script_bypassed.push(false);
                        es.script_diagnostics.push(Vec::new());
                    }
                    if let Some(cell) = es.script_sources.get_mut(idx) {
                        *cell = source;
                    }
                }
            }
            EditOp::SetScriptLanguage { slot, language } => {
                let norm_lang = if language.eq_ignore_ascii_case("Luau")
                    || language.eq_ignore_ascii_case("Lua")
                {
                    "Luau".to_owned()
                } else {
                    #[cfg(feature = "compat")]
                    {
                        "KSP".to_owned()
                    }
                    #[cfg(not(feature = "compat"))]
                    {
                        "Luau".to_owned()
                    }
                };
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let idx = usize::from(slot);
                    let es = &mut p.editor_state;
                    while es.script_languages.len() <= idx {
                        let n = es.script_languages.len() + 1;
                        es.script_names.push(format!("Slot {n}"));
                        es.script_languages
                            .push(default_script_language().to_owned());
                        es.script_sources.push(String::new());
                        es.script_bypassed.push(false);
                        es.script_diagnostics.push(Vec::new());
                    }
                    if let Some(cell) = es.script_languages.get_mut(idx) {
                        *cell = norm_lang;
                    }
                }
            }
            EditOp::SetScriptBypass { slot, bypassed } => {
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    let idx = usize::from(slot);
                    if idx >= p.editor_state.script_bypassed.len() {
                        p.editor_state.script_bypassed.resize(idx + 1, false);
                    }
                    if let Some(cell) = p.editor_state.script_bypassed.get_mut(idx) {
                        *cell = bypassed;
                    }
                }
                self.send(Command::LiveEdit {
                    part,
                    generation,
                    edit: L::ScriptBypass { slot, bypassed },
                });
            }
            EditOp::RecompileScript { slot } => {
                self.recompile_script_slot(part, generation, slot, None);
            }
            EditOp::PinOverride {
                scope,
                param,
                pinned,
            } => {
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.editor_state.set_override_pinned(scope, param, pinned);
                }
            }
        }
        true
    }

    /// Applies a group-scoped `LiveEdit` directly to the control-thread
    /// authoritative `Part.plan.groups` so `Part.plan` never drifts behind
    /// `Engine` before a subsequent `SwapGroup`.
    fn sync_group_live_edit_to_plan(&mut self, part: usize, edit: kontra_engine::edit::LiveEdit) {
        let rate = self.rate.max(1);
        if let Some(Some(p)) = self.parts.get_mut(part)
            && let Some(plan_arc) = p.plan.as_mut()
        {
            let plan = Arc::make_mut(plan_arc);
            let bus_count = plan.buses.len();
            if apply_group_live_edit(&mut plan.groups, bus_count, rate, edit).0
                && let kontra_engine::edit::LiveEdit::GroupMix { group, .. } = edit
            {
                p.script.level_overrides.resize(plan.groups.len(), false);
                if let Some(flag) = p.script.level_overrides.get_mut(group) {
                    *flag = true;
                }
            }
        }
    }

    fn swap_rack_slots(
        &mut self,
        part: usize,
        generation: u64,
        at: ir::RackAt,
        from: u8,
        to: u8,
        remap_mods: bool,
    ) {
        let (a, b) = (usize::from(from), usize::from(to));
        if a >= 8 || b >= 8 || a == b {
            return;
        }
        let rate = self.rate;
        let Some(mut plan) = self
            .parts
            .get(part)
            .and_then(Option::as_ref)
            .and_then(|p| p.plan.as_deref().cloned())
        else {
            return;
        };
        let Some(slots) = plan_rack_mut(&mut plan, at) else {
            return;
        };
        let needed = a.max(b) + 1;
        if slots.len() < needed {
            slots.resize(needed, None);
        }
        slots.swap(a, b);
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.mixer.editor_slots_changed(&plan, at, from, Some(to));
        }
        if remap_mods
            && let ir::RackAt::Group(g) = at
            && let Some(gr) = plan.groups.get_mut(g as usize)
        {
            for m in &mut gr.mods {
                remap_mod_addr_insert(&mut m.route.target, from, to);
            }
            gr.refresh_mod_mask();
        }

        match at {
            ir::RackAt::Group(g) => {
                let group = g as usize;
                let group_copy = plan.groups.get(group).cloned();
                let racks = PreparedRacks::build(&plan, rate, false, &[], &[group]);
                let plan_arc = Arc::new(plan);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.plan = Some(Arc::clone(&plan_arc));
                }
                if let Some(gr) = group_copy {
                    self.send(Command::SwapGroup(Box::new(GroupSwap {
                        part,
                        generation,
                        group,
                        replacement: Some(Box::new(gr)),
                    })));
                }
                self.send_plan_swap(part, generation, plan_arc, Box::default(), Some(racks));
            }
            ir::RackAt::Sends => {
                let racks =
                    PreparedRacks::build(&plan, rate, false, &[], &[]).with_sends(&plan, rate);
                let plan_arc = Arc::new(plan);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.plan = Some(Arc::clone(&plan_arc));
                }
                self.send_plan_swap(part, generation, plan_arc, Box::default(), Some(racks));
            }
            ir::RackAt::Main => {
                let racks =
                    PreparedRacks::build(&plan, rate, false, &[], &[]).with_main(&plan, rate);
                let plan_arc = Arc::new(plan);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.plan = Some(Arc::clone(&plan_arc));
                }
                self.send_plan_swap(part, generation, plan_arc, Box::default(), Some(racks));
            }
            ir::RackAt::Inserts => {
                let racks = PreparedRacks::build(&plan, rate, true, &[], &[]);
                let plan_arc = Arc::new(plan);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.plan = Some(Arc::clone(&plan_arc));
                }
                self.send_plan_swap(part, generation, plan_arc, Box::default(), Some(racks));
            }
            ir::RackAt::MainBus => {
                let racks = PreparedRacks::build(&plan, rate, false, &[0], &[]);
                let plan_arc = Arc::new(plan);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.plan = Some(Arc::clone(&plan_arc));
                }
                self.send_plan_swap(part, generation, plan_arc, Box::default(), Some(racks));
            }
            ir::RackAt::Bus(bus_idx) => {
                let b = usize::from(bus_idx) + 1;
                let racks = PreparedRacks::build(&plan, rate, false, &[b], &[]);
                let plan_arc = Arc::new(plan);
                if let Some(Some(p)) = self.parts.get_mut(part) {
                    p.plan = Some(Arc::clone(&plan_arc));
                }
                self.send_plan_swap(part, generation, plan_arc, Box::default(), Some(racks));
            }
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
        p.mixer.editor_slots_changed(&plan, at, slot, None);

        if let ir::RackAt::Group(g) = at {
            let group = g as usize;
            if effect.is_none()
                && let Some(gr) = plan.groups.get_mut(group)
            {
                gr.mods
                    .retain(|m| mod_addr_insert(&m.route.target) != Some(slot));
                gr.refresh_mod_mask();
            }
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

        // Sends & Main ALWAYS swap via PreparedRacks::with_sends / with_main so
        // growing or mutating them never drops slots on the live Engine.
        if matches!(at, ir::RackAt::Sends) {
            let racks = PreparedRacks::build(&plan, rate, false, &[], &[]).with_sends(&plan, rate);
            let plan = Arc::new(plan);
            p.plan = Some(Arc::clone(&plan));
            self.send_plan_swap(part, generation, plan, Box::default(), Some(racks));
            return;
        }
        if matches!(at, ir::RackAt::Main) {
            let racks = PreparedRacks::build(&plan, rate, false, &[], &[]).with_main(&plan, rate);
            let plan = Arc::new(plan);
            p.plan = Some(Arc::clone(&plan));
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
        let racks = p
            .plan
            .as_ref()
            .and_then(|old| old.groups.get(group))
            .and_then(|old| PreparedRacks::for_group_edit(old, &plan, group, self.rate));
        let plan_arc = Arc::new(plan);
        p.plan = Some(Arc::clone(&plan_arc));
        self.send(Command::SwapGroup(Box::new(GroupSwap {
            part,
            generation,
            group,
            replacement: Some(Box::new(group_copy)),
        })));
        self.send_plan_swap(part, generation, plan_arc, Box::default(), racks);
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

    /// Recompilation and undo must publish the same executable, host channel
    /// and callback storage together. Frame arrays are sized at engine creation.
    fn publish_script(
        &mut self,
        part: usize,
        generation: u64,
        slot: u8,
        plan: Plan,
        channel: Option<(Arc<kontra_lua::RuntimeChannel>, String)>,
        bindings: ScriptBindings,
    ) {
        let idx = usize::from(slot);
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let Some(old) = p.plan.as_deref() else { return };
        let has_channel = channel.is_some();
        if let (Some(rt), Some(flags)) = (
            self.lua_runtime.get_mut(part),
            self.channels.lua_midi_flags.get(part),
        ) {
            if old.scripts.iter().filter(|s| s.is_foreign()).count() != rt.channels().len() {
                if let Some(d) = p.editor_state.script_diagnostics.get_mut(idx) {
                    *d = vec![(
                        1,
                        "Script channel state is out of sync. Reload the instrument.".into(),
                    )];
                }
                return;
            }
            rt.update_slot_channel(old, idx, channel, Arc::clone(flags));
        }
        // Initialization and persistence callbacks run only on a prepared engine.
        #[cfg(feature = "compat")]
        let plan = bindings.with_system_modes(p, plan);
        // A Lua machine owns its UI and saved table even when the list of
        // persistent widget names did not change. Start a new capture generation.
        let reinstall = has_channel
            || old.scripts.get(idx).is_some_and(ScriptPlan::is_foreign)
            || !plan.can_swap_script(old, idx)
            || p.script.vars != bindings.vars
            || plan.sustain_pedal != old.sustain_pedal
            || plan.release_zones != old.release_zones
            || plan.group_start != old.group_start
            || plan
                .scripts
                .iter()
                .zip(&old.scripts)
                .enumerate()
                .any(|(i, (a, b))| i != idx && !a.executable.ptr_eq(&b.executable));
        bindings.install(p, reinstall);
        let mut plan = Arc::new(plan);
        if !reinstall {
            // A previously inert slot can now compile. Refresh its diagnostic
            // even when the VM layout permits an in-place swap.
            p.rebind_knob_mods(&mut plan);
        }
        p.plan = Some(Arc::clone(&plan));
        if reinstall {
            self.reinstall_part_plan(part, plan);
        } else {
            let vm = plan.scripts.get(idx).map(ScriptPlan::build_vm);
            self.send(Command::SwapScript(Box::new(ScriptSwap {
                part,
                generation,
                slot,
                plan,
                vm,
            })));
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

    fn set_effect_params(
        &mut self,
        part: usize,
        generation: u64,
        scope: EditScope,
        slot: u8,
        values: &[(u16, f32)],
    ) -> bool {
        let Some(at) = scope_to_rack_at(scope) else {
            return false;
        };
        if values.is_empty() {
            return false;
        }
        if let Some(Some(p)) = self.parts.get_mut(part)
            && let Some(plan_arc) = p.plan.as_mut()
        {
            let plan = Arc::make_mut(plan_arc);
            if let Some(Some(eff)) = plan.slot_mut(at, slot) {
                for &(param, norm) in values {
                    if apply_effect_param_norm(eff, param, norm).is_some() {
                        p.mixer.editor_control(
                            at,
                            slot,
                            kontra_protocol::mixer::SlotEdit::Param { param, norm },
                        );
                    }
                }
            }
        }
        for &(param, norm) in values {
            self.send(Command::LiveEdit {
                part,
                generation,
                edit: kontra_engine::edit::LiveEdit::EffectParam {
                    at,
                    slot,
                    param,
                    norm,
                },
            });
        }
        true
    }

    /// Reads on at the waveforms the editor shows, and has it draw again when one is ready.
    fn pump_peaks(&mut self) {
        let client = self.store.client();
        for p in self.parts.iter_mut().flatten() {
            let (wanted, open) = p.editor_state.peak_wants.wanted();
            let Some(plan) = p.plan.as_deref() else {
                continue;
            };
            let samples = |zones: &[usize]| -> Vec<_> {
                let zones = zones.iter().filter_map(|&zi| plan.zones.get(zi));
                zones.map(|z| Arc::clone(&z.region.sample)).collect()
            };
            let es = &p.editor_state;
            let rows = es.peak_cache.advance(&samples(&wanted), &client);
            if es.open_peaks.advance(&samples(open.as_slice()), &client) || rows {
                p.editor_state.revision = p.editor_state.revision.wrapping_add(1);
            }
        }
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
        self.pump_peaks();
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
            let audible = self
                .channels
                .part_audible
                .get(part)
                .is_some_and(|a| a.load(Ordering::Relaxed));
            let gr_decaying = p.editor_state.edit_frame.as_ref().is_some_and(|f| {
                f.active_voices > 0 || f.effects.iter().any(|e| e.gain_reduction_db < -1e-3)
            });
            if p.editor_state.edit_dirty
                || p.script.look_needed
                || epoch_moved
                || never_filled
                || audible
                || gr_decaying
            {
                to_read.push(part);
            }
        }
        for part in to_read {
            self.request_edit_frame(part);
        }
    }

    /// Projects a lightweight live Perform snapshot (macros, playable key range,
    /// counts, group names, and keyswitch-backed articulations) for `part` without
    /// hydrating or cloning the full zone table.
    #[must_use]
    pub(super) fn build_perform_projection(
        &self,
        part: usize,
    ) -> Option<crate::state::PerformProjection> {
        let p = self.parts.get(part)?.as_ref()?;
        let mut proj = crate::state::PerformProjection {
            macros: p.editor_state.macros.clone(),
            ..crate::state::PerformProjection::default()
        };
        let keys = p.played_keys();
        if let (Some(first), Some(last)) = (keys.first(), keys.last()) {
            proj.key_range = Some((first.0, last.1));
        }
        if let Some(plan) = p.plan.as_deref() {
            proj.zone_count = plan.zones.len();
            proj.group_count = plan.groups.len();
            proj.group_names = plan
                .groups
                .iter()
                .enumerate()
                .map(|(gi, g)| {
                    if g.name.is_empty() {
                        format!("Group {}", gi + 1)
                    } else {
                        g.name.clone()
                    }
                })
                .collect();

            // Extract real engine keyswitch-backed articulations from `plan.switches`.
            if !plan.switches.is_empty() {
                let mut entries: Vec<(String, Option<u8>)> =
                    Vec::with_capacity(plan.switches.len());
                let mut default_idx = 0usize;
                for (sw_idx, range) in plan.switches.iter().enumerate() {
                    let ks = *range.start();
                    let label = plan
                        .groups
                        .iter()
                        .enumerate()
                        .find_map(|(gi, g)| {
                            let matches_sw = g.zones.start.iter().any(|(_, atom)| {
                                matches!(atom, kontra_engine::Atom::Switch(idx) if usize::from(*idx) == sw_idx)
                            });
                            if matches_sw {
                                Some(if g.name.is_empty() {
                                    format!("Group {}", gi + 1)
                                } else {
                                    g.name.clone()
                                })
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| format!("Keyswitch {}", sw_idx + 1));
                    if plan.default_keyswitch == Some(ks) {
                        default_idx = entries.len();
                    }
                    entries.push((label, Some(ks)));
                }
                if !entries.is_empty() {
                    proj.articulations = entries;
                    proj.default_articulation = default_idx;
                    proj.articulations_playable = true;
                }
            }
        }
        Some(proj)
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
            instrument_volume_db: frame.map_or_else(
                || gain_to_db(es.instrument_mix.0),
                |f| gain_to_db(f.instrument[0]),
            ),
            instrument_pan: frame.map_or(es.instrument_mix.1, |f| f.instrument[1]),
            instrument_tune_semitones: frame.map_or(es.instrument_mix.2, |f| f.instrument[2]),
            available_effects: crate::kinds::all()
                .iter()
                .map(|k| k.name.to_owned())
                .collect(),
            macros: es.macros.clone(),
            mpe_curve: es.mpe_curve,
            can_undo: h.can_undo(),
            can_redo: h.can_redo(),
            undo_label: h.undo_label().to_owned(),
            redo_label: h.redo_label().to_owned(),
            ab_original: es.ab.second(),
            delta_count: h.delta_count(),
            delta_saved: es.delta_saved,
            override_count: es.override_count(),
            revision: es.revision,
            peak_wants: es.peak_wants.clone(),
            ..EditorSnapshot::default()
        };

        if let Some(plan) = p.plan.as_deref() {
            // Buses (with real live solo state from Mixer/Plan and real multi-out assignment!)
            let mixer_strips = &p.mixer.model().strips;
            snap.buses = plan
                .buses
                .iter()
                .enumerate()
                .map(|(bi, b)| {
                    let live = frame.and_then(|f| f.buses.get(bi));
                    let gain = live.map_or(b.gain, |l| l.gain);
                    let pan = live.map_or(b.pan, |l| l.pan);
                    let muted = live.map_or(b.muted, |l| l.muted);
                    let solo = u16::try_from(bi)
                        .ok()
                        .and_then(|bus_id| mixer_strips.iter().find(|s| s.bus == Some(bus_id)))
                        .map_or(b.solo, |s| s.solo);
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
                            (si as u8, s.bus, dest_name, gain_to_db(lvl))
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
                        solo,
                        output: b.output,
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
                            .map(|(li, &x)| {
                                let curve = match g.lfos.get(li) {
                                    Some(plan_lfo) if wave_to_code(&plan_lfo.wave) == x.wave => {
                                        ir::MsegCurve::for_wave(plan_lfo.wave)
                                    }
                                    _ => ir::MsegCurve::for_wave(code_to_wave(x.wave)),
                                };
                                EditorLfo {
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
                                    curve: mseg_curve_to_editor_knots(&curve),
                                }
                            })
                            .collect()
                    } else {
                        g.lfos
                            .iter()
                            .enumerate()
                            .map(|(li, x)| {
                                let code = wave_to_code(&x.wave);
                                EditorLfo {
                                    index: li,
                                    wave: code,
                                    wave_name: LFO_WAVE_NAMES
                                        .get(usize::from(code))
                                        .copied()
                                        .unwrap_or("Sine")
                                        .to_owned(),
                                    rate_hz: kontra_engine::edit::rate_to_hz(x.rate, 120.0),
                                    fade_ms: x.fade_ms,
                                    phase: x.phase,
                                    free_clock: matches!(x.clock, ir::Clock::Free),
                                    synced: !matches!(x.rate, ir::Rate::Hz(_)),
                                    curve: mseg_curve_to_editor_knots(&ir::MsegCurve::for_wave(
                                        x.wave,
                                    )),
                                }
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
                        voice_inserts: live.map_or(0, |l| l.voice_inserts),
                        sum_inserts: live.map_or(0, |l| l.sum_inserts),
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
                        mod_envelopes: g
                            .envelopes
                            .iter()
                            .enumerate()
                            .map(|(ei, bp)| breakpoints_to_editor_mod_env(ei, bp))
                            .collect(),
                        lfos,
                    }
                })
                .collect();

            // Zones (real sample filenames, real purge state, the peaks read so far)
            let unread: Arc<[[f32; 2]]> = Arc::from([]);
            snap.zones = plan
                .zones
                .iter()
                .enumerate()
                .map(|(zi, z)| {
                    let lp = z.region.loops.as_deref().and_then(|l| l.first());
                    let sample_name = es
                        .zone_sample_names
                        .get(zi)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| {
                            let group_name = plan
                                .groups
                                .get(z.group as usize)
                                .map(|g| g.name.as_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or("Sample");
                            format!("{group_name} (root {})", z.root)
                        });
                    let (vel_lo, vel_hi, purged) = match es.zone_purged.get(zi).copied().flatten() {
                        Some((lo, hi)) => (lo, hi, true),
                        None => (*z.velocities.start(), *z.velocities.end(), false),
                    };
                    let peaks = es
                        .open_peaks
                        .get(&z.region.sample)
                        .or_else(|| es.peak_cache.get(&z.region.sample))
                        .unwrap_or_else(|| Arc::clone(&unread));
                    EditorZone {
                        group: z.group as usize,
                        index: zi,
                        sample_name,
                        key_lo: *z.keys.start(),
                        key_hi: *z.keys.end(),
                        vel_lo,
                        vel_hi,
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
                        loop_mode: if z.one_shot {
                            LoopMode::OneShot
                        } else if let Some(l) = lp.filter(|l| l.end > l.start) {
                            if l.alternating {
                                LoopMode::PingPong
                            } else {
                                LoopMode::Forward
                            }
                        } else {
                            LoopMode::Off
                        },
                        purged,
                        crossfade: (z.fades[1].0, z.fades[1].1, z.fades[0].0, z.fades[0].1),
                        slices: es.zone_slices.get(zi).cloned().unwrap_or_default(),
                        peaks,
                        sample_rate: z.sample_rate,
                        frames: u32::try_from(z.region.sample.frames()).unwrap_or(u32::MAX),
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
                        let scope = EditScope::Rack {
                            part: snap.part,
                            rack,
                        };
                        let params = e
                            .params
                            .iter()
                            .take(usize::from(e.param_count))
                            .map(|p| editor_param(p, es.is_override_pinned(scope, p.id)))
                            .collect();
                        EditorEffectSlot {
                            rack,
                            slot: e.slot,
                            kind: e.kind_name.to_owned(),
                            empty: !e.present,
                            bypassed: e.bypass,
                            params,
                            shape: plan_rack_ref(plan, e.rack)
                                .and_then(|slots| slots.get(usize::from(e.slot)))
                                .and_then(Option::as_ref)
                                .map_or(EditorShape::Plain, |fx| effect_shape(&fx.kind)),
                        }
                    })
                    .collect();
            } else {
                let mut push_plan_slot = |rack: EditorRack, slot: u8, eff: Option<&ir::Effect>| {
                    let mut params = Vec::new();
                    let scope = EditScope::Rack {
                        part: snap.part,
                        rack,
                    };
                    let (kind, empty, bypassed) = if let Some(e) = eff {
                        let mut buf = [EditParamLive::default(); MAX_EFFECT_PARAMS];
                        let cnt = reflect_effect_params(e, &mut buf);
                        for p_live in buf.iter().take(usize::from(cnt)) {
                            params.push(editor_param(
                                p_live,
                                es.is_override_pinned(scope, p_live.id),
                            ));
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
                        shape: eff.map_or(EditorShape::Plain, |e| effect_shape(&e.kind)),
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
                        source: format_mod_source(&route_source(g, m.route.source)),
                        target: format_mod_target(&m.route.target),
                        depth: live.map_or(m.route.depth, |l| l.depth),
                        bypassed: live.map_or(m.bypass, |l| l.bypassed),
                        telemetry_slot: None,
                        script_driven: matches!(
                            route_source(g, m.route.source),
                            ir::Source::Script(_) | ir::Source::ScriptBipolar(_)
                        ),
                    });
                }
            }

            // Script Slots
            let script_len = plan.scripts.len().max(es.script_sources.len());
            for si in 0..script_len {
                let live = frame.and_then(|f| f.scripts.get(si));
                let default_lang = plan.scripts.get(si).map_or(default_script_language(), |s| {
                    if s.is_foreign() {
                        "Luau"
                    } else {
                        default_script_language()
                    }
                });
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
                    bypassed: live.map_or_else(
                        || es.script_bypassed.get(si).copied().unwrap_or(false),
                        |l| l.bypassed,
                    ),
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

    /// Projects live RT gain-reduction telemetry for all populated FX slots in `part`.
    #[must_use]
    pub(super) fn build_effect_meters(&self, part: usize) -> Vec<EffectMeterSample> {
        let Some(Some(p)) = self.parts.get(part) else {
            return Vec::new();
        };
        let Some(frame) = p.editor_state.edit_frame.as_deref().filter(|f| f.filled) else {
            return Vec::new();
        };
        frame
            .effects
            .iter()
            .filter(|e| e.present)
            .map(|e| EffectMeterSample {
                rack: rack_at_to_editor(e.rack),
                slot: e.slot,
                gain_reduction_db: e.gain_reduction_db,
                band_gr_db: e.band_gr_db,
                has_bands: e.has_band_gr,
            })
            .collect()
    }

    /// Projects live RT gain-reduction telemetry for one specific `(rack, slot)` in `part`.
    #[must_use]
    pub(super) fn build_effect_meter(
        &self,
        part: usize,
        rack: EditorRack,
        slot: u8,
    ) -> Option<EffectMeterSample> {
        let p = self.parts.get(part)?.as_ref()?;
        let frame = p.editor_state.edit_frame.as_deref().filter(|f| f.filled)?;
        frame.effects.iter().find_map(|e| {
            (e.present && rack_at_to_editor(e.rack) == rack && e.slot == slot).then_some(
                EffectMeterSample {
                    rack,
                    slot: e.slot,
                    gain_reduction_db: e.gain_reduction_db,
                    band_gr_db: e.band_gr_db,
                    has_bands: e.has_band_gr,
                },
            )
        })
    }
}

/// Returns `true` when two live audio `EditFrame` readbacks differ in any
/// editor-visible field (ignoring `ui_epoch`, live GR needle jitter, and pure
/// script-run counter churn so no-op timer ticks never force an `EditorSnapshot`
/// rebuild).
fn edit_frame_changed(
    old: &kontra_engine::edit::EditFrame,
    new: &kontra_engine::edit::EditFrame,
) -> bool {
    if old.rate != new.rate
        || old.active_voices != new.active_voices
        || old.instrument != new.instrument
        || old.buses != new.buses
        || old.groups != new.groups
        || old.effects.len() != new.effects.len()
        || old.mod_routes != new.mod_routes
        || old.scripts.len() != new.scripts.len()
    {
        return true;
    }
    let effects_changed = old.effects.iter().zip(&new.effects).any(|(a, b)| {
        a.rack != b.rack
            || a.slot != b.slot
            || a.present != b.present
            || a.bypass != b.bypass
            || a.kind_name != b.kind_name
            || a.param_count != b.param_count
            || a.params != b.params
    });
    if effects_changed {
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
        #[cfg(feature = "compat")]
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

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::indexing_slicing)]
mod lane_d_tests {
    use super::*;
    use crate::rack::RackAudio;
    use crate::state::Saved;
    use kontra_engine::edit::{WAVE_CODE_CHAOS, WAVE_CODE_CURVE, WAVE_CODE_MULTI};
    use kontra_engine::{Event, HostNote, Loop};
    use kontra_stream::{Encoding, MemSource, SampleFmt, Store, StoreConfig};

    const RATE: u32 = 48_000;
    const BLOCK: usize = 256;

    fn write_wav_pcm16_mono(path: &Path, sample_rate: u32, samples: &[f32]) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let data_bytes = (samples.len() * 2) as u32;
        let riff_size = 36 + data_bytes;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        out.extend_from_slice(b"fmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        for &s in samples {
            let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            out.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(path, out).expect("write wav");
    }

    fn sine_samples(frames: usize, freq_hz: f32, amp: f32) -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                amp * (std::f32::consts::TAU * freq_hz * t).sin()
            })
            .collect()
    }

    fn make_zone(store: &mut Store, tag: &str, freq_hz: f32, amp: f32, group: u32) -> Zone {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let frames = 24_000u64;
        let bytes: Vec<u8> = (0..frames)
            .flat_map(|i| {
                let t = i as f32 / RATE as f32;
                let s = amp * (std::f32::consts::TAU * freq_hz * t).sin();
                s.to_le_bytes()
            })
            .collect();
        let key = BlobKey {
            file: format!("lane_d_{tag}_{group}").into(),
            offset: 0,
            fmt,
        };
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(fmt, bytes)),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .expect("load sample");
        let region = Region {
            sample,
            start: 0,
            end: frames,
            loops: None,
            mix: None,
            table: None,
            reverse: false,
        };
        let mut z = Zone::new(region, 60, RATE);
        z.group = group;
        z.keys = 0..=127;
        z.velocities = 1..=127;
        z
    }

    fn build_rack_with_sine(tag: &str) -> (Rack, RackAudio) {
        build_rack(tag, 440.0, None)
    }

    /// One zone with a sine at `hz` on every key, `effect` in the first slot of its group.
    fn build_rack(tag: &str, hz: f32, effect: Option<ir::Effect>) -> (Rack, RackAudio) {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let z = make_zone(&mut store, tag, hz, 0.5, 0);
        let mut plan = Plan::new(vec![z], 16);
        plan.groups[0].name = "Lead".to_owned();
        plan.groups[0].mods.clear();
        if effect.is_some() {
            plan.groups[0].inserts = vec![effect];
        }
        plan.groups[0].lfos.push(ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Hz(2.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        });
        let mut bus2 = plan.buses[0].clone();
        bus2.name = "Aux".to_owned();
        plan.buses.push(bus2);
        plan.buses[0].sends.push(ir::BusSend {
            bus: 1,
            level: 0.25,
            pan: 0.0,
            pre_fx: false,
            post_fader: true,
        });
        let plan = Arc::new(plan);
        let engine = Box::new(Engine::new(Arc::clone(&plan), store.client(), RATE));
        let (mut rack, audio) = Rack::new(RATE, store, BLOCK);
        rack.set_edit_open(true);
        let mut es = crate::edit::PartEditorState::default();
        es.init_for_load("KONTRA".to_owned(), plan.groups.len(), Vec::new());
        es.zone_sample_names.push(format!("{tag}.wav"));
        let mixer = crate::mixer::Mixer::with_edits(&plan, Vec::new());
        let part = Part {
            editor_state: es,
            path: None,
            source: None,
            preferred_container: None,
            recall: kontra_engine::Recall::Restart,
            name: "LaneD".into(),
            diagnostics: vec![],
            #[cfg(feature = "compat")]
            faces: vec![],
            mix: Mix::DEFAULT,
            solo: false,
            mute: false,
            note_length: false,
            script: ScriptState::default(),
            plan: Some(plan),
            delays: None,
            view: None,
            slot_types: Vec::new(),
            slot_responses: Vec::new(),
            load_overrides: Default::default(),
            modified: false,
            named: Default::default(),
            sounds: Default::default(),
            mixer,
        };
        rack.install(0, engine, part);
        (rack, audio)
    }

    fn pump(rack: &mut Rack, audio: &mut RackAudio, blocks: usize) -> Vec<[f32; 2]> {
        let mut out = Vec::with_capacity(blocks * BLOCK);
        for _ in 0..blocks {
            rack.tick();
            audio.process(BLOCK, &[]);
            out.extend_from_slice(audio.output(0, BLOCK));
            rack.tick();
        }
        out
    }

    fn rms(buf: &[[f32; 2]]) -> f32 {
        if buf.is_empty() {
            return 0.0;
        }
        let s: f32 = buf.iter().map(|&[l, r]| 0.5 * (l * l + r * r)).sum();
        (s / buf.len() as f32).sqrt()
    }

    fn note_on(key: u8) -> Event {
        Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        }
    }

    #[test]
    fn live_edit_followed_by_swap_group_preserves_prior_live_edits() {
        let (mut rack, mut audio) = build_rack_with_sine("split_brain");
        pump(&mut rack, &mut audio, 3);

        // Apply RT-lane LiveEdits (GroupMix + GroupEnvelope + GroupLfo)
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetGroupGainPanTune {
                group: 0,
                volume_db: -6.0,
                pan: 0.5,
                tune_semitones: 3.0,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetGroupEnvelope {
                group: 0,
                attack_ms: 42.0,
                hold_ms: 10.0,
                decay_ms: 120.0,
                sustain: 0.6,
                release_ms: 200.0,
            },
        );
        pump(&mut rack, &mut audio, 3);

        // Trigger SwapGroup via structural AddModRoute — MUST NOT revert GroupMix or GroupEnvelope!
        rack.apply_editor_op(
            0,
            0,
            EditOp::AddModRoute {
                group: 0,
                source: "Mod Wheel (CC1)".to_owned(),
                target: "Pan".to_owned(),
                depth: 0.5,
            },
        );
        pump(&mut rack, &mut audio, 4);

        let snap = rack.editor_snapshot(0).expect("snap");
        assert!(
            (snap.groups[0].volume_db - (-6.0)).abs() < 0.25,
            "SwapGroup reverted live GroupMix volume_db: got {}",
            snap.groups[0].volume_db
        );
        assert!(
            (snap.groups[0].pan - 0.5).abs() < 0.02,
            "SwapGroup reverted live GroupMix pan: got {}",
            snap.groups[0].pan
        );
        assert!(
            (snap.groups[0].tune_semitones - 3.0).abs() < 0.05,
            "SwapGroup reverted live GroupMix tune: got {}",
            snap.groups[0].tune_semitones
        );
        assert!(
            (snap.groups[0].envelope.attack_ms - 42.0).abs() < 1.0,
            "SwapGroup reverted live GroupEnvelope attack_ms: got {}",
            snap.groups[0].envelope.attack_ms
        );
        assert_eq!(snap.mod_routes.len(), 1);
    }

    #[test]
    fn sends_and_main_fx_inserts_persist_across_readback() {
        let (mut rack, mut audio) = build_rack_with_sine("sends_main_fx");
        pump(&mut rack, &mut audio, 3);

        let kind = rack.editor_snapshot(0).expect("snap").available_effects[0].clone();
        let sends_scope = EditScope::Rack {
            part: 0,
            rack: EditorRack::Sends,
        };
        let main_scope = EditScope::Rack {
            part: 0,
            rack: EditorRack::Main,
        };
        rack.apply_editor_op(
            0,
            0,
            EditOp::InsertEffect {
                scope: sends_scope,
                slot: 0,
                effect_kind: kind.clone(),
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::InsertEffect {
                scope: main_scope,
                slot: 0,
                effect_kind: kind.clone(),
            },
        );
        pump(&mut rack, &mut audio, 4);

        let snap = rack.editor_snapshot(0).expect("snap");
        let send_slot = snap
            .effects
            .iter()
            .find(|e| e.rack == EditorRack::Sends && e.slot == 0)
            .expect("send slot 0 must exist in live readback");
        assert!(!send_slot.empty, "Sends FX slot 0 vanished after swap!");
        assert_eq!(send_slot.kind, kind);

        let main_slot = snap
            .effects
            .iter()
            .find(|e| e.rack == EditorRack::Main && e.slot == 0)
            .expect("main slot 0 must exist in live readback");
        assert!(!main_slot.empty, "Main FX slot 0 vanished after swap!");
        assert_eq!(main_slot.kind, kind);

        // Undo Main FX insert -> slot becomes empty; Redo -> comes back!
        rack.undo_edit(0);
        pump(&mut rack, &mut audio, 4);
        let after_undo = rack.editor_snapshot(0).expect("snap");
        let main_undone = after_undo
            .effects
            .iter()
            .find(|e| e.rack == EditorRack::Main && e.slot == 0);
        assert!(
            main_undone.is_none_or(|e| e.empty),
            "Undo must remove Main FX"
        );
        rack.redo_edit(0);
        pump(&mut rack, &mut audio, 4);
        let after_redo = rack.editor_snapshot(0).expect("snap");
        let main_redone = after_redo
            .effects
            .iter()
            .find(|e| e.rack == EditorRack::Main && e.slot == 0)
            .expect("main slot 0 after redo");
        assert!(!main_redone.empty);
    }

    #[test]
    fn lossless_undo_redo_for_effects_params_bypass_move_and_orphaned_mods() {
        let (mut rack, mut audio) = build_rack_with_sine("fx_lossless");
        pump(&mut rack, &mut audio, 3);

        let avail = rack.editor_snapshot(0).expect("snap").available_effects;
        assert!(avail.len() >= 2, "need at least 2 effect kinds");
        let fx_a = avail[0].clone();
        let fx_b = avail[1].clone();
        let g_scope = EditScope::Rack {
            part: 0,
            rack: EditorRack::Group(0),
        };

        // Insert fx_a at slot 0, tweak param 0 & bypass=true, and attach a FilterCutoff mod route targeting insert 0!
        rack.apply_editor_op(
            0,
            0,
            EditOp::InsertEffect {
                scope: g_scope,
                slot: 0,
                effect_kind: fx_a.clone(),
            },
        );
        pump(&mut rack, &mut audio, 3);
        let param_id = rack
            .editor_snapshot(0)
            .expect("snap")
            .effects
            .iter()
            .find(|e| e.rack == EditorRack::Group(0) && e.slot == 0)
            .and_then(|e| e.params.first())
            .map(|p| p.id)
            .unwrap_or(0);
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetEffectParam {
                scope: g_scope,
                slot: 0,
                param: param_id,
                value: 0.77,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetEffectBypass {
                scope: g_scope,
                slot: 0,
                bypassed: true,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::AddModRoute {
                group: 0,
                source: "Mod Wheel (CC1)".to_owned(),
                target: "Filter Cutoff".to_owned(),
                depth: 0.6,
            },
        );
        pump(&mut rack, &mut audio, 4);
        let before_replace = rack.parts[0]
            .as_ref()
            .unwrap()
            .plan
            .as_ref()
            .unwrap()
            .groups[0]
            .inserts[0]
            .clone()
            .expect("fx_a installed");

        // 1. InsertEffect overwriting occupied slot 0 with fx_b -> Undo must restore exact fx_a (params + bypass)!
        rack.apply_editor_op(
            0,
            0,
            EditOp::InsertEffect {
                scope: g_scope,
                slot: 0,
                effect_kind: fx_b.clone(),
            },
        );
        pump(&mut rack, &mut audio, 3);
        rack.undo_edit(0);
        pump(&mut rack, &mut audio, 3);
        let restored = rack.parts[0]
            .as_ref()
            .unwrap()
            .plan
            .as_ref()
            .unwrap()
            .groups[0]
            .inserts[0]
            .clone()
            .expect("fx_a restored");
        assert_eq!(
            restored, before_replace,
            "InsertEffect Undo lost effect params/bypass!"
        );

        // 2. MoveEffect slot 0 -> slot 2 must remap mod route target insert 0 -> 2, and Undo restores insert 0!
        rack.apply_editor_op(
            0,
            0,
            EditOp::MoveEffect {
                scope: g_scope,
                from: 0,
                to: 2,
            },
        );
        pump(&mut rack, &mut audio, 3);
        {
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            assert_eq!(
                plan.groups[0].mods[0].route.target,
                ir::ParamAddr::FilterCutoff { insert: 2 },
                "MoveEffect must remap mod route target slot"
            );
        }
        rack.undo_edit(0);
        pump(&mut rack, &mut audio, 3);
        {
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            assert_eq!(
                plan.groups[0].mods[0].route.target,
                ir::ParamAddr::FilterCutoff { insert: 0 },
                "MoveEffect Undo must restore original mod route target slot"
            );
        }

        // 3. RemoveEffect slot 0 removes fx_a AND orphaned mod route -> Undo restores BOTH fx_a (with params+bypass) AND mod route!
        rack.apply_editor_op(
            0,
            0,
            EditOp::RemoveEffect {
                scope: g_scope,
                slot: 0,
            },
        );
        pump(&mut rack, &mut audio, 3);
        {
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            assert!(plan.groups[0].inserts[0].is_none());
            assert!(
                plan.groups[0].mods.is_empty(),
                "orphaned mod route should be pruned on RemoveEffect"
            );
        }
        rack.undo_edit(0);
        pump(&mut rack, &mut audio, 3);
        {
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            assert_eq!(plan.groups[0].inserts[0].as_ref(), Some(&before_replace));
            assert_eq!(
                plan.groups[0].mods.len(),
                1,
                "RemoveEffect Undo must restore orphaned mod routes!"
            );
        }
    }

    #[test]
    fn zone_loop_preserves_metadata_snaps_zero_crossing_and_zone_purge_preserves_gain() {
        let (mut rack, mut audio) = build_rack_with_sine("loop_purge");
        pump(&mut rack, &mut audio, 3);

        // Seed custom loop metadata on zone 0
        {
            let p = rack.parts[0].as_mut().unwrap();
            let mut plan = (**p.plan.as_ref().unwrap()).clone();
            plan.zones[0].gain = 0.42;
            plan.zones[0].region.loops = Some(Arc::from([Loop {
                start: 100,
                end: 1000,
                crossfade: 16,
                count: 5,
                alternating: true,
                until_release: true,
                tune_ratio: 1.02,
            }]));
            p.plan = Some(Arc::new(plan));
        }

        // SetZoneLoop with zero_crossing_snap = true and out-of-range end (clamped to sample.frames() = 24000)
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetZoneLoop {
                group: 0,
                zone: 0,
                start: 205,
                end: 99_999,
                crossfade: 32,
                zero_crossing_snap: true,
                mode: LoopMode::PingPong,
            },
        );
        pump(&mut rack, &mut audio, 3);
        let lp_after = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap().zones[0]
            .region
            .loops
            .as_ref()
            .unwrap()[0];
        assert!(
            lp_after.end <= 24_000,
            "loop end must clamp to sample.frames()"
        );
        assert_eq!(lp_after.count, 5, "SetZoneLoop wiped count!");
        assert!(lp_after.alternating, "SetZoneLoop wiped alternating!");
        assert!(lp_after.until_release, "SetZoneLoop wiped until_release!");
        assert!(
            (lp_after.tune_ratio - 1.02).abs() < 1e-6,
            "SetZoneLoop wiped tune_ratio!"
        );

        // Undo SetZoneLoop -> restores exact prior start=100, end=1000, crossfade=16!
        rack.undo_edit(0);
        pump(&mut rack, &mut audio, 3);
        let lp_undone = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap().zones[0]
            .region
            .loops
            .as_ref()
            .unwrap()[0];
        assert_eq!(lp_undone.start, 100);
        assert_eq!(lp_undone.end, 1000);
        assert_eq!(lp_undone.count, 5);

        // SetZonePurged MUST NOT stomp z.gain (0.42)!
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetZonePurged {
                group: 0,
                zone: 0,
                purged: true,
            },
        );
        pump(&mut rack, &mut audio, 3);
        {
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            assert!(
                (plan.zones[0].gain - 0.42).abs() < 1e-6,
                "SetZonePurged stomped z.gain!"
            );
            rack.editor_snapshot(0)
                .expect("snap")
                .peak_wants
                .show([0], Some(0));
            pump(&mut rack, &mut audio, 1);
            let snap = rack.editor_snapshot(0).expect("snap");
            assert!(snap.zones[0].purged);
            assert_eq!(snap.zones[0].sample_name, "loop_purge.wav");
            assert!(
                !snap.zones[0].peaks.is_empty(),
                "EditorZone.peaks must be populated!"
            );
        }
        // Undo SetZonePurged -> unpurged and z.gain still 0.42!
        rack.undo_edit(0);
        pump(&mut rack, &mut audio, 3);
        assert!(!rack.editor_snapshot(0).expect("snap").zones[0].purged);
        assert!(
            (rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap().zones[0].gain - 0.42).abs()
                < 1e-6
        );
    }

    #[test]
    fn recall_restarts_with_part_controls_and_drops_old_level_overrides() {
        let (mut rack, mut audio) = build_rack_with_sine("recall_controls");
        pump(&mut rack, &mut audio, 3);
        let p = rack.parts[0].as_mut().unwrap();
        let mut table = Box::new(kontra_engine::MicrotuningTable::default());
        table.active = true;
        table.cent_offsets[60] = 37.0;
        p.script.tuning = Some(table);
        p.script.direct_macros.insert(128, 0.625);
        let started = crate::rack::recall::started(
            p.plan.as_deref().unwrap().clone(),
            &crate::state::LiveSlots::default(),
            Vec::new(),
            (rack.store.client(), rack.rate),
            #[cfg(feature = "compat")]
            (&[], None),
            #[cfg(not(feature = "compat"))]
            None,
        );
        rack.restarted(0, started, Vec::new());
        let engine = std::iter::from_fn(|| rack.channels.commands.recv())
            .find_map(|cmd| match cmd {
                Command::Install { engine, .. } => Some(engine),
                _ => None,
            })
            .expect("restarted engine");
        assert_eq!(engine.microtuning().cent_offsets[60], 37.0);
        assert_eq!(engine.macro_value(128), 0.625);
        let p = rack.parts[0].as_mut().unwrap();
        p.script.level_overrides = vec![true];
        let generation = p.script.generation;
        rack.recalled(crate::rack::command::Recalling {
            part: 0,
            generation,
            saved: Box::default(),
            engine: Some(engine),
        });
        assert!(rack.part(0).unwrap().script.level_overrides.is_empty());
    }

    #[test]
    fn reinstall_keeps_mixer_levels_tuning_and_macro_through_undo() {
        let (mut rack, mut audio) = build_rack_with_sine("reinstall_mix");
        pump(&mut rack, &mut audio, 3);
        let p = rack.parts[0].as_mut().unwrap();
        let mut table = Box::new(kontra_engine::MicrotuningTable::default());
        table.active = true;
        table.cent_offsets[60] = 37.0;
        p.script.tuning = Some(table);
        p.script.direct_macros.insert(128, 0.625);
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetGroupGainPanTune {
                group: 0,
                volume_db: -6.0,
                pan: 0.25,
                tune_semitones: 7.0,
            },
        );
        rack.set_param(0, ir::Scope::Bus(0), ir::ParamAddr::Volume, 0.375);
        rack.set_bus_mute(0, 1, true);
        rack.apply_editor_op(
            0,
            0,
            EditOp::AddBus {
                name: "Spare".into(),
            },
        );
        for expected in [3, 2] {
            if expected == 2 {
                rack.undo_edit(0);
            }
            let engine = std::iter::from_fn(|| rack.channels.commands.recv())
                .find_map(|cmd| match cmd {
                    Command::Install { engine, .. } => Some(engine),
                    _ => None,
                })
                .expect("replacement engine");
            assert_eq!(engine.plan().buses.len(), expected);
            assert_eq!(engine.plan().buses[0].gain, 0.375);
            assert_eq!(engine.group_levels().next().unwrap().tune, 7.0);
            assert_eq!(engine.microtuning().cent_offsets[60], 37.0);
            assert_eq!(engine.macro_value(128), 0.625);
            let p = rack.part(0).unwrap();
            assert_eq!(p.mixer.muted(), vec![(1, true)]);
            assert_eq!(p.mixer.edits().len(), 2);
        }
        assert_eq!(rack.toggle_ab(0), Some(true));
        assert!(rack.part(0).unwrap().mixer.edits().is_empty());
        assert_eq!(rack.toggle_ab(0), Some(false));
        assert_eq!(rack.part(0).unwrap().mixer.edits().len(), 2);
    }

    fn mixer_kind(name: &str) -> u16 {
        crate::kinds::all()
            .iter()
            .position(|k| k.name == name)
            .unwrap() as u16
    }

    #[test]
    fn reinstall_keeps_mixer_and_editor_slot_changes_in_order() {
        use kontra_protocol::mixer::{MixerRack, SlotEdit};
        let (mut rack, mut audio) = build_rack_with_sine("mixed_slots");
        let scope = EditScope::Bus { part: 0, bus: 1 };
        let bus = MixerRack::Bus(1);
        rack.swap_slot(0, bus, 0, Some(mixer_kind("Filter")));
        rack.swap_slot(0, bus, 0, Some(mixer_kind("Gain")));
        rack.edit_slot(0, bus, 0, SlotEdit::Bypass(true), 0);
        rack.edit_slot(
            0,
            bus,
            0,
            SlotEdit::Param {
                param: 0,
                norm: 0.2,
            },
            0,
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetEffectParam {
                scope,
                slot: 0,
                param: 0,
                value: 0.7,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetEffectBypass {
                scope,
                slot: 0,
                bypassed: false,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::MoveEffect {
                scope,
                from: 0,
                to: 1,
            },
        );
        let mut expected = crate::kinds::unit("Gain", ir::RackAt::Bus(0)).unwrap();
        apply_effect_param_norm(&mut expected, 0, 0.7).unwrap();
        let mut check = |rack: &mut Rack, value: Option<ir::Effect>| {
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddBus {
                    name: "Rebuild".into(),
                },
            );
            pump(rack, &mut audio, 3);
            let slots = &rack.part(0).unwrap().plan.as_ref().unwrap().buses[1].inserts;
            assert_eq!(slots, &[None, value]);
        };
        check(&mut rack, Some(expected));
        rack.apply_editor_op(
            0,
            0,
            EditOp::InsertEffect {
                scope,
                slot: 1,
                effect_kind: "Filter".into(),
            },
        );
        check(&mut rack, crate::kinds::unit("Filter", ir::RackAt::Bus(0)));
        rack.swap_slot(0, bus, 1, Some(mixer_kind("Gain")));
        rack.apply_editor_op(0, 0, EditOp::RemoveEffect { scope, slot: 1 });
        check(&mut rack, None);
    }

    #[test]
    fn reinstall_keeps_mixer_group_override_flag_only_when_previously_set() {
        let (mut rack, mut audio) = build_rack_with_sine("undo_level");
        pump(&mut rack, &mut audio, 3);
        for previous in [false, true] {
            rack.parts[0].as_mut().unwrap().script.level_overrides = vec![previous];
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetGroupGainPanTune {
                    group: 0,
                    volume_db: -6.0,
                    pan: 0.25,
                    tune_semitones: 7.0,
                },
            );
            assert_eq!(rack.part(0).unwrap().script.level_overrides, [true]);
            rack.undo_edit(0);
            assert_eq!(rack.part(0).unwrap().script.level_overrides, [previous]);
        }
    }

    #[test]
    fn reinstall_keeps_mixer_edits_on_their_bus_after_remove_and_undo() {
        let (mut rack, mut audio) = build_rack_with_sine("reinstall_remove");
        pump(&mut rack, &mut audio, 3);
        rack.apply_editor_op(
            0,
            0,
            EditOp::AddBus {
                name: "Spare".into(),
            },
        );
        use kontra_protocol::mixer::MixerRack;
        rack.swap_slot(0, MixerRack::Bus(1), 0, Some(mixer_kind("Filter")));
        rack.swap_slot(0, MixerRack::Bus(2), 0, Some(mixer_kind("Gain")));
        rack.set_param(0, ir::Scope::Bus(1), ir::ParamAddr::Volume, 0.125);
        rack.set_param(0, ir::Scope::Bus(2), ir::ParamAddr::Volume, 0.75);
        rack.set_bus_mute(0, 2, true);
        rack.apply_editor_op(0, 0, EditOp::RemoveBus { bus: 1 });
        pump(&mut rack, &mut audio, 3);
        let p = rack.part(0).unwrap();
        assert_eq!(p.plan.as_ref().unwrap().buses[1].gain, 0.75);
        let has_kind = |p: &Part, bus, name: &str| {
            p.mixer.edits().iter().any(|e| matches!(e, crate::state::MixerEdit::Kind { rack: crate::state::SavedRack::Bus(i), kind, .. } if *i == bus && kind == name))
        };
        assert!(has_kind(p, 0, "Gain"));
        assert!(!has_kind(p, 0, "Filter"));
        assert!(!has_kind(p, 1, "Gain"));
        assert_eq!(p.mixer.muted(), vec![(1, true)]);
        rack.undo_edit(0);
        pump(&mut rack, &mut audio, 3);
        let p = rack.part(0).unwrap();
        assert_eq!(p.plan.as_ref().unwrap().buses[1].gain, 0.125);
        assert_eq!(p.plan.as_ref().unwrap().buses[2].gain, 0.75);
        assert!(has_kind(p, 0, "Filter"));
        assert!(has_kind(p, 1, "Gain"));
        assert_eq!(p.mixer.muted(), vec![(2, true)]);
    }

    #[test]
    fn real_ab_compare_reverts_audio_and_never_wipes_saved_editor_ops() {
        let (mut rack, mut audio) = build_rack_with_sine("ab_real");
        pump(&mut rack, &mut audio, 3);

        // Edit: mute group 0 + cut instrument volume -24 dB + rename group
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetInstrumentMix {
                volume_db: -24.0,
                pan: 0.0,
                tune_semitones: 0.0,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::RenameGroup {
                group: 0,
                name: "Edited Lead".to_owned(),
            },
        );
        pump(&mut rack, &mut audio, 4);
        assert_eq!(
            rack.editor_snapshot(0).unwrap().groups[0].name,
            "Edited Lead"
        );
        assert!((rack.editor_snapshot(0).unwrap().instrument_volume_db - (-24.0)).abs() < 0.3);

        // Toggle A/B to Original -> MUST actually restore baseline ("Lead", 0.0 dB)!
        assert_eq!(rack.toggle_ab(0), Some(true));
        pump(&mut rack, &mut audio, 4);
        let orig_snap = rack.editor_snapshot(0).unwrap();
        assert!(orig_snap.ab_original);
        assert_eq!(
            orig_snap.groups[0].name, "Lead",
            "A/B Original did not restore baseline plan!"
        );
        assert!(
            orig_snap.instrument_volume_db.abs() < 0.3,
            "A/B Original did not restore baseline mix!"
        );

        // Play note in Original -> full loudness!
        rack.play(note_on(60));
        let orig_audio = pump(&mut rack, &mut audio, 6);
        let orig_rms = rms(&orig_audio);
        assert!(
            orig_rms > 0.1,
            "Original baseline must play at full level: {orig_rms}"
        );

        // CRITICAL: Saving DAW state while toggled to Original MUST NEVER erase editor_ops!
        let saved = rack.save();
        assert_eq!(saved.parts.len(), 1);
        assert_eq!(
            saved.parts[0].editor_ops.len(),
            2,
            "Saving state in A/B Original wiped editor_ops!"
        );

        // Toggle back to Edited -> restores "Edited Lead" and -24 dB!
        assert_eq!(rack.toggle_ab(0), Some(false));
        pump(&mut rack, &mut audio, 4);
        let edit_snap = rack.editor_snapshot(0).unwrap();
        assert!(!edit_snap.ab_original);
        assert_eq!(edit_snap.groups[0].name, "Edited Lead");
        assert!((edit_snap.instrument_volume_db - (-24.0)).abs() < 0.3);
    }

    #[test]
    fn scratch_instrument_crud_automap_multiout_savedelta_and_state_roundtrip() {
        let dir = std::env::temp_dir().join(format!(
            "kontra_lane_d_scratch_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let wav_c3 = dir.join("piano_C3_v100_rr1.wav");
        let wav_g3 = dir.join("piano_G3_v100_rr1.wav");
        write_wav_pcm16_mono(&wav_c3, RATE, &sine_samples(12_000, 261.63, 0.5));
        write_wav_pcm16_mono(&wav_g3, RATE, &sine_samples(12_000, 392.00, 0.5));

        let store = Store::new(StoreConfig::DEFAULT).expect("store");
        let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
        rack.set_edit_open(true);
        rack.create_empty_instrument(0, "My Scratch Synth")
            .expect("create empty instrument");
        pump(&mut rack, &mut audio, 3);

        // AddGroup, AddBus, SetBusSolo, SetBusOutput, AddLfo, AddMacro, BindMacro, AddZone, SetZoneCrossfade, SetZoneSlice
        rack.apply_editor_op(
            0,
            0,
            EditOp::AddGroup {
                name: "Layer B".to_owned(),
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::AddBus {
                name: "Drums".to_owned(),
            },
        );
        rack.apply_editor_op(0, 0, EditOp::SetBusSolo { bus: 1, solo: true });
        rack.apply_editor_op(0, 0, EditOp::SetBusOutput { bus: 1, output: 3 });
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetBusSolo {
                bus: 1,
                solo: false,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::AddLfo {
                group: 0,
                wave: 2,
                rate_hz: 4.5,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::AddMacro {
                name: "Tone".to_owned(),
                default_value: 0.5,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::BindMacro {
                macro_index: 0,
                target_id: "editor:instrument.pan".to_owned(),
                min: 0.0,
                max: 1.0,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::AddZone {
                group: 0,
                path: wav_c3.to_string_lossy().into_owned(),
                key_lo: 0,
                key_hi: 127,
                root: 60,
                vel_lo: 1,
                vel_hi: 127,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetZoneCrossfade {
                group: 0,
                zone: 0,
                key_in: 2,
                key_out: 3,
                vel_in: 4,
                vel_out: 5,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetZoneSlice {
                group: 0,
                zone: 0,
                slices: vec![0, 4000, 8000],
                zero_crossing_snap: false,
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::AutoMapZones {
                group: 1,
                paths: vec![
                    wav_c3.to_string_lossy().into_owned(),
                    wav_g3.to_string_lossy().into_owned(),
                ],
            },
        );
        rack.editor_snapshot(0)
            .expect("snap")
            .peak_wants
            .show([0], Some(0));
        pump(&mut rack, &mut audio, 4);

        let snap = rack.editor_snapshot(0).expect("snap");
        assert_eq!(snap.groups.len(), 2);
        assert_eq!(snap.buses.len(), 2);
        assert_eq!(
            snap.buses[1].output, 3,
            "SetBusOutput must wire st.4 (index 3)"
        );
        assert_eq!(snap.zones.len(), 3, "1 AddZone + 2 AutoMapZones = 3 zones");
        assert_eq!(snap.zones[0].sample_name, "piano_C3_v100_rr1.wav");
        assert!(!snap.zones[0].peaks.is_empty(), "peaks must be computed");
        assert_eq!(snap.zones[0].crossfade, (2, 3, 4, 5));
        assert_eq!(snap.zones[0].slices, vec![0, 4000, 8000]);
        assert_eq!(snap.groups[0].lfos.len(), 1);
        assert_eq!(snap.macros.len(), 1);

        // Verify EditorBus.solo reflects real live solo state (not hardcoded false!)
        rack.apply_editor_op(0, 0, EditOp::SetBusSolo { bus: 1, solo: true });
        pump(&mut rack, &mut audio, 2);
        assert!(
            rack.editor_snapshot(0).unwrap().buses[1].solo,
            "EditorBus.solo was hardcoded false!"
        );
        rack.undo_edit(0);
        pump(&mut rack, &mut audio, 2);
        assert!(!rack.editor_snapshot(0).unwrap().buses[1].solo);

        // Verify semantic-ID macro automation drives instrument pan WITHOUT adding an undo step!
        let undo_before = rack.editor_snapshot(0).unwrap().delta_count;
        assert!(rack.apply_semantic_param(0, "macro:0", 1.0));
        pump(&mut rack, &mut audio, 2);
        assert!((rack.editor_snapshot(0).unwrap().instrument_pan - 1.0).abs() < 1e-4);
        assert_eq!(
            rack.editor_snapshot(0).unwrap().delta_count,
            undo_before,
            "DAW host automation must never record an Undo step"
        );

        // Play audio on scratch instrument -> must produce audible sine wave!
        rack.play(note_on(60));
        let rendered = pump(&mut rack, &mut audio, 6);
        assert!(
            rms(&rendered) > 0.02,
            "Scratch instrument with added WAV zone must produce audible audio, got RMS={}",
            rms(&rendered)
        );

        // SaveDelta writes a real TOML file on disk and reloads cleanly!
        let delta_file = dir.join("scratch.kontra.delta");
        let saved_path = rack
            .save_delta(0, Some(&delta_file))
            .expect("save_delta writes file");
        assert!(saved_path.is_file());
        let parsed = read_delta_patch(&saved_path).expect("parse saved delta");
        assert!(!parsed.ops.is_empty());

        // Save DAW project state -> restore into a brand-new Rack -> plays and preserves structure!
        let json = rack.save().write();
        let reloaded_state = Saved::parse(&json).expect("valid saved JSON");
        assert_eq!(
            reloaded_state.parts.len(),
            1,
            "scratch part was dropped by Rack::save()!"
        );

        let store2 = Store::new(StoreConfig::DEFAULT).expect("store2");
        let (mut rack2, mut audio2) = Rack::new(RATE, store2, BLOCK);
        rack2.set_edit_open(true);
        let errs = rack2.restore(&reloaded_state);
        assert!(errs.is_empty(), "restore failed: {errs:?}");
        pump(&mut rack2, &mut audio2, 4);
        let snap2 = rack2.editor_snapshot(0).expect("restored scratch snap");
        assert_eq!(snap2.groups.len(), 2);
        assert_eq!(snap2.buses.len(), 2);
        assert_eq!(snap2.zones.len(), 3);
        assert_eq!(snap2.buses[1].output, 3);

        // Test RemoveZone / RemoveGroup / RemoveBus / RemoveLfo / RemoveModRoute / SetScriptSource / PinOverride / SetMpeCurve Undo -> Redo!
        rack.apply_editor_op(0, 0, EditOp::RemoveZone { group: 0, zone: 0 });
        rack.apply_editor_op(0, 0, EditOp::RemoveLfo { group: 0, lfo: 0 });
        rack.apply_editor_op(0, 0, EditOp::RemoveBus { bus: 1 });
        rack.apply_editor_op(0, 0, EditOp::RemoveGroup { group: 1 });
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetMpeCurve {
                points: [0.0, 0.1, 0.5, 0.9, 1.0],
            },
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetScriptSource {
                slot: 0,
                source: "on init\nend on\n".to_owned(),
            },
        );
        rack.apply_editor_op(0, 0, EditOp::RecompileScript { slot: 0 });
        rack.apply_editor_op(
            0,
            0,
            EditOp::PinOverride {
                scope: EditScope::Part(0),
                param: 0,
                pinned: true,
            },
        );
        pump(&mut rack, &mut audio, 3);
        assert_eq!(rack.editor_snapshot(0).unwrap().groups.len(), 1);
        assert_eq!(rack.editor_snapshot(0).unwrap().buses.len(), 1);
        assert_eq!(rack.editor_snapshot(0).unwrap().override_count, 1);

        // Undo all 8 ops -> exact restoration!
        for _ in 0..8 {
            assert!(rack.undo_edit(0).is_some());
        }
        pump(&mut rack, &mut audio, 4);
        let after_full_undo = rack.editor_snapshot(0).unwrap();
        assert_eq!(after_full_undo.groups.len(), 2);
        assert_eq!(after_full_undo.buses.len(), 2);
        assert_eq!(after_full_undo.zones.len(), 3);
        assert_eq!(after_full_undo.groups[0].lfos.len(), 1);
        assert_eq!(after_full_undo.override_count, 0);

        // Redo all 8 ops -> exact re-application!
        for _ in 0..8 {
            assert!(rack.redo_edit(0).is_some());
        }
        pump(&mut rack, &mut audio, 4);
        let after_full_redo = rack.editor_snapshot(0).unwrap();
        assert_eq!(after_full_redo.groups.len(), 1);
        assert_eq!(after_full_redo.buses.len(), 1);
        assert_eq!(after_full_redo.override_count, 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_16_modulation_sources_and_targets_route_losslessly_with_zero_fallbacks() {
        let (mut rack, mut audio) = build_rack_with_sine("mod_16");
        pump(&mut rack, &mut audio, 2);

        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddLfo {
                    group: 0,
                    wave: 1,
                    rate_hz: 2.0
                }
            )
            .is_some()
        );
        let ui_sources: [(&str, ir::Source); 8] = [
            ("LFO 1", ir::Source::Lfo(0)),
            ("LFO 2", ir::Source::Lfo(1)),
            ("Amp Env", ir::Source::Envelope(0)),
            ("Velocity", ir::Source::Velocity),
            ("Mod Wheel (CC1)", ir::Source::Controller(1)),
            ("Aftertouch", ir::Source::Pressure),
            ("Key Position", ir::Source::Key),
            (
                "MPE Slide (CC74)",
                ir::Source::NoteExpr(ir::NoteExpr::Brightness),
            ),
        ];

        let ui_targets: [(&str, ir::ParamAddr); 8] = [
            ("Volume", ir::ParamAddr::Volume),
            ("Pan", ir::ParamAddr::Pan),
            ("Pitch", ir::ParamAddr::Pitch),
            ("Filter Cutoff", ir::ParamAddr::FilterCutoff { insert: 0 }),
            (
                "Filter Resonance",
                ir::ParamAddr::FilterResonance { insert: 0 },
            ),
            ("Sample Start", ir::ParamAddr::SampleStart),
            (
                "Attack Time",
                ir::ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage: ir::EnvStage::Attack,
                },
            ),
            (
                "LFO Rate",
                ir::ParamAddr::LfoParam {
                    lfo: 0,
                    param: ir::LfoParam::Rate,
                },
            ),
        ];

        for (idx, ((src_label, want_src), (tgt_label, want_tgt))) in
            ui_sources.iter().zip(ui_targets.iter()).enumerate()
        {
            let res = rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: (*src_label).to_owned(),
                    target: (*tgt_label).to_owned(),
                    depth: 0.5,
                },
            );
            assert!(
                res.is_some(),
                "AddModRoute failed for {src_label} -> {tgt_label}"
            );
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            let added = &plan.groups[0].mods[idx];
            assert_eq!(
                added.route.source, *want_src,
                "source {src_label:?} silently fell back or misrouted!"
            );
            assert_eq!(
                added.route.target, *want_tgt,
                "target {tgt_label:?} silently fell back or misrouted!"
            );
            match *want_tgt {
                ir::ParamAddr::Volume => assert!(
                    matches!(added.route.law, ir::RouteLaw::Gain(_)),
                    "Volume route must use RouteLaw::Gain so audio engine evaluates it"
                ),
                ir::ParamAddr::EnvelopeStage { .. } => assert!(
                    matches!(added.route.law, ir::RouteLaw::Time(_)),
                    "Attack Time route must use RouteLaw::Time so audio engine evaluates it"
                ),
                ir::ParamAddr::LfoParam {
                    param: ir::LfoParam::Rate,
                    ..
                } => assert!(
                    matches!(added.route.law, ir::RouteLaw::Range(_)),
                    "LFO Rate route must use RouteLaw::Range so audio engine evaluates it"
                ),
                _ => {}
            }
        }

        // Unrecognized source or target MUST be rejected with NO fallback and NO bogus undo step!
        let count_before = rack.parts[0]
            .as_ref()
            .unwrap()
            .plan
            .as_ref()
            .unwrap()
            .groups[0]
            .mods
            .len();
        let undo_before = rack.editor_snapshot(0).unwrap().delta_count;
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "Nonexistent Source".to_owned(),
                    target: "Volume".to_owned(),
                    depth: 0.5,
                },
            )
            .is_none(),
            "unknown mod source must be rejected instead of falling back to CC1"
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "Velocity".to_owned(),
                    target: "Nonexistent Target".to_owned(),
                    depth: 0.5,
                },
            )
            .is_none(),
            "unknown mod target must be rejected instead of falling back to Volume"
        );
        assert_eq!(
            rack.parts[0]
                .as_ref()
                .unwrap()
                .plan
                .as_ref()
                .unwrap()
                .groups[0]
                .mods
                .len(),
            count_before
        );
        assert_eq!(
            rack.editor_snapshot(0).unwrap().delta_count,
            undo_before,
            "rejected AddModRoute must not push a bogus Undo step"
        );
    }

    #[test]
    fn live_macros_scale_0_to_1_into_domain_units_and_update_live_engine() {
        let (mut rack, mut audio) = build_rack_with_sine("macros_live");
        pump(&mut rack, &mut audio, 2);

        // Insert an available effect on Group 0 Slot 0 and Inserts Slot 0 so FX macro targets exist.
        let fx_kind = rack
            .editor_snapshot(0)
            .expect("snap")
            .available_effects
            .first()
            .cloned()
            .expect("at least one effect kind available");
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::InsertEffect {
                    scope: EditScope::Rack {
                        part: 0,
                        rack: EditorRack::Group(0),
                    },
                    slot: 0,
                    effect_kind: fx_kind.clone(),
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::InsertEffect {
                    scope: EditScope::Rack {
                        part: 0,
                        rack: EditorRack::Inserts,
                    },
                    slot: 0,
                    effect_kind: fx_kind,
                },
            )
            .is_some()
        );

        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddMacro {
                    name: "Master Sweep".to_owned(),
                    default_value: 0.5,
                },
            )
            .is_some()
        );

        // Bind all canonical UI editor:* target IDs across 0.0..=1.0
        for target_id in [
            "editor:instrument.volume_db",
            "editor:instrument.pan",
            "editor:instrument.tune",
            "editor:group.0.volume_db",
            "editor:group.0.tune",
            "editor:group.0.env.attack_ms",
            "editor:group.0.env.release_ms",
            "editor:fx.group.0.0.param.0",
            "editor:fx.group.0.0.param.1",
            "editor:fx.inserts.0.param.0",
        ] {
            assert!(
                rack.apply_editor_op(
                    0,
                    0,
                    EditOp::BindMacro {
                        macro_index: 0,
                        target_id: target_id.to_owned(),
                        min: 0.0,
                        max: 1.0,
                    },
                )
                .is_some(),
                "BindMacro failed for {target_id}"
            );
        }

        // Sweep macro to 0.25 via EditOp::SetMacroValue -> verify domain scaling in Plan & Engine!
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetMacroValue {
                    macro_index: 0,
                    value: 0.25,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 3);
        let snap = rack.editor_snapshot(0).expect("snap");
        assert!((snap.macros[0].value - 0.25).abs() < 1e-4);
        assert!(
            (snap.instrument_volume_db - (-42.0)).abs() < 0.2,
            "0.25 must scale to -42 dB (-60..+12), got {}",
            snap.instrument_volume_db
        );
        assert!(
            (snap.instrument_pan - (-0.5)).abs() < 1e-3,
            "0.25 must scale to -0.5 pan (-1..+1), got {}",
            snap.instrument_pan
        );
        assert!(
            (snap.instrument_tune_semitones - (-12.0)).abs() < 1e-2,
            "0.25 must scale to -12 st (-24..+24), got {}",
            snap.instrument_tune_semitones
        );
        assert!(
            (snap.groups[0].envelope.attack_ms - 312.5).abs() < 1.0,
            "0.25 must scale to 312.5 ms attack, got {}",
            snap.groups[0].envelope.attack_ms
        );

        // Sweep 0.0 -> 1.0 full range
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetMacroValue {
                    macro_index: 0,
                    value: 0.0,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);
        let snap_lo = rack.editor_snapshot(0).expect("snap_lo");
        assert!((snap_lo.instrument_volume_db - (-60.0)).abs() < 0.2);
        assert!((snap_lo.instrument_pan - (-1.0)).abs() < 1e-3);

        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetMacroValue {
                    macro_index: 0,
                    value: 1.0,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);
        let snap_hi = rack.editor_snapshot(0).expect("snap_hi");
        assert!((snap_hi.instrument_volume_db - 12.0).abs() < 0.2);
        assert!((snap_hi.instrument_pan - 1.0).abs() < 1e-3);
        assert!((snap_hi.instrument_tune_semitones - 24.0).abs() < 1e-2);

        // Undo restores prior macro value (0.0 -> -60 dB, -1.0 pan)
        assert!(rack.undo_edit(0).is_some());
        pump(&mut rack, &mut audio, 2);
        let snap_undone = rack.editor_snapshot(0).expect("snap_undone");
        assert!((snap_undone.macros[0].value - 0.0).abs() < 1e-4);
        assert!((snap_undone.instrument_pan - (-1.0)).abs() < 1e-3);
    }

    #[test]
    fn script_authoring_runs_new_slot_uses_inert_gaps_and_defaults_luau_when_no_compat() {
        let store = Store::new(StoreConfig::DEFAULT).expect("store");
        let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
        rack.set_edit_open(true);
        rack.create_empty_instrument(0, "Script Scratch")
            .expect("create empty");
        pump(&mut rack, &mut audio, 2);
        assert_eq!(
            rack.parts[0]
                .as_ref()
                .unwrap()
                .plan
                .as_ref()
                .unwrap()
                .scripts
                .len(),
            0
        );

        // Author a real multi-line Luau script in Slot 2 (leaving gaps at slots 0 and 1!)
        let luau_src = "function onNote(e)\n  playNote(e)\nend\n";
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetScriptLanguage {
                    slot: 2,
                    language: "Luau".to_owned(),
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetScriptSource {
                    slot: 2,
                    source: luau_src.to_owned(),
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(0, 0, EditOp::RecompileScript { slot: 2 })
                .is_some()
        );
        pump(&mut rack, &mut audio, 3);

        // Verify gap slots 0 and 1 are empty inert placeholders (NEVER cloned from slot 2!)
        {
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            assert_eq!(plan.scripts.len(), 3);
            assert!(
                !plan.scripts[0].is_foreign() && plan.scripts[0].callbacks.note.is_none(),
                "gap slot 0 must be inert, not cloned from slot 2"
            );
            assert!(
                !plan.scripts[1].is_foreign() && plan.scripts[1].callbacks.note.is_none(),
                "gap slot 1 must be inert, not cloned from slot 2"
            );
            assert!(
                plan.scripts[2].is_foreign() && plan.scripts[2].callbacks.note.is_some(),
                "slot 2 must hold the compiled Luau script"
            );
        }

        // Send a MIDI note and verify the newly added Slot 2 ACTUALLY RUNS on the live Engine!
        rack.play(note_on(60));
        pump(&mut rack, &mut audio, 3);
        let snap = rack.editor_snapshot(0).expect("snap");
        assert!(
            snap.scripts[2].diagnostics.is_empty(),
            "Luau script must compile cleanly: {:?}",
            snap.scripts[2].diagnostics
        );
        assert!(
            snap.scripts[2].runs > 0,
            "newly added script slot 2 must actually execute in Engine (reinstall_part_plan), got runs={}",
            snap.scripts[2].runs
        );

        // Open-source default language check: slot 3 without explicit SetScriptLanguage uses default
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetScriptSource {
                    slot: 3,
                    source: luau_src.to_owned(),
                },
            )
            .is_some()
        );
        let expected_default = default_script_language();
        assert_eq!(
            rack.editor_snapshot(0).unwrap().scripts[3].language,
            expected_default
        );
        #[cfg(not(feature = "compat"))]
        {
            assert_eq!(expected_default, "Luau");
            assert!(
                rack.apply_editor_op(0, 0, EditOp::RecompileScript { slot: 3 })
                    .is_some()
            );
            pump(&mut rack, &mut audio, 2);
            assert!(
                rack.editor_snapshot(0).unwrap().scripts[3]
                    .diagnostics
                    .is_empty(),
                "open-source build must default to Luau and compile cleanly"
            );
        }
    }

    #[test]
    fn loop_modes_empty_add_zone_savedelta_slices_mpe_audio_and_undo_fidelity() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-opus-fix-b-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let base_file = dir.join("test_patch.kontra");
        std::fs::write(&base_file, b"").expect("touch base");

        let (mut rack, mut audio) = build_rack_with_sine("workbench_p1");
        if let Some(Some(p)) = rack.parts.get_mut(0) {
            p.path = Some(base_file.clone());
            p.modified = false;
        }
        pump(&mut rack, &mut audio, 2);

        // 1. Empty / missing AddZone is rejected with ZERO bogus undo steps and modified=false
        let undo_before = rack.editor_snapshot(0).unwrap().delta_count;
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddZone {
                    group: 0,
                    path: String::new(),
                    key_lo: 36,
                    key_hi: 84,
                    root: 60,
                    vel_lo: 1,
                    vel_hi: 127,
                },
            )
            .is_none()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddZone {
                    group: 0,
                    path: "/nonexistent/kontra_missing_sample.wav".to_owned(),
                    key_lo: 36,
                    key_hi: 84,
                    root: 60,
                    vel_lo: 1,
                    vel_hi: 127,
                },
            )
            .is_none()
        );
        assert_eq!(rack.editor_snapshot(0).unwrap().delta_count, undo_before);
        assert!(!rack.parts[0].as_ref().unwrap().modified);

        // 2. SetZoneLoop supports all 4 LoopMode variants + lossless Undo of one_shot & loops
        for (mode, want_alt, want_os, want_has_loop) in [
            (LoopMode::Forward, false, false, true),
            (LoopMode::PingPong, true, false, true),
            (LoopMode::OneShot, false, true, false),
            (LoopMode::Off, false, false, false),
        ] {
            assert!(
                rack.apply_editor_op(
                    0,
                    0,
                    EditOp::SetZoneLoop {
                        group: 0,
                        zone: 0,
                        start: 100,
                        end: 4000,
                        crossfade: 32,
                        zero_crossing_snap: false,
                        mode,
                    },
                )
                .is_some()
            );
            let z = &rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap().zones[0];
            assert_eq!(z.one_shot, want_os, "mode {mode:?}");
            assert_eq!(z.region.loops.is_some(), want_has_loop, "mode {mode:?}");
            if let Some(lp) = z.region.loops.as_deref().and_then(|l| l.first()) {
                assert_eq!(lp.alternating, want_alt, "mode {mode:?}");
            }
            assert_eq!(rack.editor_snapshot(0).unwrap().zones[0].loop_mode, mode);
        }
        // Undo Off -> restores OneShot!
        assert!(rack.undo_edit(0).is_some());
        assert!(rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap().zones[0].one_shot);
        assert_eq!(
            rack.editor_snapshot(0).unwrap().zones[0].loop_mode,
            LoopMode::OneShot
        );

        // 3. SetZoneSlice propagates into Part.plan.zone_table
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetZoneSlice {
                    group: 0,
                    zone: 0,
                    slices: vec![0, 4000, 8000, 12_000],
                    zero_crossing_snap: false,
                },
            )
            .is_some()
        );
        {
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            let zid = plan.zones[0].id;
            assert_eq!(plan.zone_num_slices(zid), 3);
            let row = plan.zone_table.row_of(zid).expect("zone row");
            assert_eq!(plan.zone_table.slices_at(row), &[0, 4000, 8000, 12_000]);
        }

        // 4. SetMpeCurve propagates into Part.plan group shapers and genuinely alters live audio!
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "Aftertouch".to_owned(),
                    target: "Volume".to_owned(),
                    depth: 1.0,
                },
            )
            .is_some()
        );
        // Play at channel pressure 32/127 (~0.252) with default linear curve
        rack.play(Event::midi1(0xD0, 32, 0));
        rack.play(note_on(60));
        let linear_audio = pump(&mut rack, &mut audio, 4);
        let linear_rms = rms(&linear_audio);
        rack.play(Event::midi1(0x80, 60, 0));
        pump(&mut rack, &mut audio, 4);

        // Boost MPE curve at x=0.25 from 0.25 -> 0.95 via SetMpeCurve
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetMpeCurve {
                    points: [0.0, 0.95, 0.98, 0.99, 1.0],
                },
            )
            .is_some()
        );
        {
            let g = &rack.parts[0]
                .as_ref()
                .unwrap()
                .plan
                .as_ref()
                .unwrap()
                .groups[0];
            assert!(
                g.shapers.iter().any(|s| s.source == ir::Source::Pressure),
                "SetMpeCurve must populate Pressure shaper in Part.plan"
            );
        }
        rack.play(Event::midi1(0xD0, 32, 0));
        rack.play(note_on(60));
        let boosted_audio = pump(&mut rack, &mut audio, 4);
        let boosted_rms = rms(&boosted_audio);
        assert!(
            boosted_rms > linear_rms * 1.8,
            "SetMpeCurve must genuinely alter audio: linear_rms={linear_rms}, boosted_rms={boosted_rms}"
        );
        // Undo SetMpeCurve restores exact prior mpe_curve & raw Pressure source
        assert!(rack.undo_edit(0).is_some());
        assert_eq!(
            rack.editor_snapshot(0).unwrap().mpe_curve,
            [0.0, 0.25, 0.5, 0.75, 1.0]
        );

        // 5. Undo fidelity: RemoveBus restores incoming sends from other buses
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddBus {
                    name: "FX Bus 1".to_owned(),
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddBus {
                    name: "FX Bus 2".to_owned(),
                },
            )
            .is_some()
        );
        {
            let p = rack.parts[0].as_mut().unwrap();
            let mut plan = (**p.plan.as_ref().unwrap()).clone();
            plan.buses[0].sends = vec![
                ir::BusSend {
                    bus: 1,
                    level: 0.7,
                    post_fader: true,
                    pre_fx: false,
                    pan: 0.0,
                },
                ir::BusSend {
                    bus: 2,
                    level: 0.4,
                    post_fader: true,
                    pre_fx: false,
                    pan: 0.0,
                },
            ];
            p.plan = Some(Arc::new(plan));
        }
        assert!(
            rack.apply_editor_op(0, 0, EditOp::RemoveBus { bus: 1 })
                .is_some()
        );
        {
            let sends = &rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap().buses[0].sends;
            assert_eq!(sends.len(), 1);
            assert_eq!(sends[0].bus, 1);
        }
        assert!(rack.undo_edit(0).is_some());
        {
            let sends = &rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap().buses[0].sends;
            assert_eq!(
                sends.len(),
                2,
                "RemoveBus Undo must restore incoming sends!"
            );
            assert_eq!(sends[0].bus, 1);
            assert!((sends[0].level - 0.7).abs() < 1e-6);
            assert_eq!(sends[1].bus, 2);
            assert!((sends[1].level - 0.4).abs() < 1e-6);
        }

        // 6. Undo fidelity: Tempo-synced LFO restores exact ir::Rate::Beats (NOT fixed Hz!)
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddLfo {
                    group: 0,
                    wave: 0,
                    rate_hz: 2.0,
                },
            )
            .is_some()
        );
        {
            let p = rack.parts[0].as_mut().unwrap();
            let mut plan = (**p.plan.as_ref().unwrap()).clone();
            plan.groups[0].lfos[0].rate = ir::Rate::Beats(0.5);
            p.plan = Some(Arc::new(plan));
        }
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetGroupLfo {
                    group: 0,
                    lfo: 0,
                    wave: 1,
                    rate_hz: 7.5,
                    fade_ms: 10.0,
                    phase: 0.25,
                    free_clock: true,
                },
            )
            .is_some()
        );
        assert!(rack.undo_edit(0).is_some());
        assert_eq!(
            rack.parts[0]
                .as_ref()
                .unwrap()
                .plan
                .as_ref()
                .unwrap()
                .groups[0]
                .lfos[0]
                .rate,
            ir::Rate::Beats(0.5),
            "tempo-synced LFO Undo must preserve exact ir::Rate::Beats"
        );

        // 7. SaveDelta clears modified/dirty state, and companion .kontra.delta recalls on fresh load!
        assert!(rack.parts[0].as_ref().unwrap().modified);
        assert!(!rack.editor_snapshot(0).unwrap().delta_saved);
        let saved_path = rack.save_delta(0, None).expect("save companion delta");
        assert!(saved_path.is_file());
        assert!(
            !rack.parts[0].as_ref().unwrap().modified,
            "SaveDelta must clear Part.modified"
        );
        assert!(
            rack.editor_snapshot(0).unwrap().delta_saved,
            "SaveDelta must mark EditorSnapshot.delta_saved = true"
        );

        // Companion recall onto a clean instrument with the same base path replays edits & stays clean!
        let (mut rack2, mut audio2) = build_rack_with_sine("workbench_p1_recall");
        if let Some(Some(p)) = rack2.parts.get_mut(0) {
            p.path = Some(base_file);
            p.modified = false;
        }
        let replayed = rack2.load_companion_delta(0);
        pump(&mut rack2, &mut audio2, 2);
        assert!(replayed > 0, "companion .kontra.delta must replay on load");
        assert!(!rack2.parts[0].as_ref().unwrap().modified);
        assert!(rack2.editor_snapshot(0).unwrap().delta_saved);
        assert_eq!(
            rack2.editor_snapshot(0).unwrap().zones[0].slices,
            vec![0, 4000, 8000, 12_000]
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_group_lfo_curve_drives_real_audio_and_undoes_losslessly() {
        let (mut rack, mut audio) = build_rack_with_sine("mseg_lfo_real_audio");

        // Add an LFO and route it to Volume at full depth (1.0) so LFO bipolar output
        // (-1..=+1 -> transfer input 0..=1) directly shapes rendered audio amplitude.
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddLfo {
                    group: 0,
                    wave: 0, // Sine
                    rate_hz: 1.0,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "LFO 1".to_owned(),
                    target: "Volume".to_owned(),
                    depth: 1.0,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);

        // Snapshot of an analytic Sine LFO must still expose real editable preset knots.
        let snap_before = rack.editor_snapshot(0).unwrap();
        assert_eq!(snap_before.groups[0].lfos[0].wave, 0);
        assert_eq!(snap_before.groups[0].lfos[0].wave_name, "Sine");
        assert_eq!(snap_before.groups[0].lfos[0].curve.len(), 4);

        // Preserve tempo-synced ir::Rate::Beats(0.5) across SetGroupLfoCurve + Undo.
        {
            let p = rack.parts[0].as_mut().unwrap();
            let mut plan = (**p.plan.as_ref().unwrap()).clone();
            plan.groups[0].lfos[0].rate = ir::Rate::Beats(0.5);
            p.plan = Some(Arc::new(plan));
        }

        // Helper: trigger a fresh note and capture the first 4 blocks (~21ms @ 48kHz,
        // well inside the first 10% of a 1 Hz / 0.5-beat cycle).
        let capture_note_rms = |rack: &mut Rack, audio: &mut super::super::RackAudio| -> f32 {
            rack.play(note_on(60));
            let buf = pump(rack, audio, 4);
            rack.play(Event::midi1(0x80, 60, 0));
            pump(rack, audio, 6);
            rms(&buf)
        };

        // Baseline: analytic Sine starts near 0.0 -> unit transfer 0.5 (mid gain).
        let sine_rms = capture_note_rms(&mut rack, &mut audio);
        assert!(
            sine_rms > 0.05,
            "baseline sine-LFO audio must be audible: {sine_rms}"
        );

        // Draw a custom MSEG curve that holds LOW (editor y = 0.0 -> bipolar -1.0 -> gain ~0)
        // for the first half of the cycle, then jumps HIGH (editor y = 1.0 -> bipolar +1.0).
        // Simulate a 2-step coalesced drag (same tx_id = 77) so both collapse into ONE undo step.
        let mid_drag_knots = vec![
            EditorCurveKnot {
                x: 0.0,
                y: 0.25,
                tension: 0.0,
                mode: 3,
            },
            EditorCurveKnot {
                x: 0.5,
                y: 1.0,
                tension: 0.0,
                mode: 3,
            },
            EditorCurveKnot {
                x: 1.0,
                y: 1.0,
                tension: 0.0,
                mode: 3,
            },
        ];
        let quiet_start_knots = vec![
            EditorCurveKnot {
                x: 0.0,
                y: 0.0,
                tension: 0.0,
                mode: 3,
            }, // Hold -1.0
            EditorCurveKnot {
                x: 0.5,
                y: 1.0,
                tension: 0.0,
                mode: 3,
            }, // Hold +1.0
            EditorCurveKnot {
                x: 1.0,
                y: 1.0,
                tension: 0.0,
                mode: 3,
            },
        ];
        assert!(
            rack.apply_editor_op(
                0,
                77,
                EditOp::SetGroupLfoCurve {
                    group: 0,
                    lfo: 0,
                    knots: mid_drag_knots,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                77,
                EditOp::SetGroupLfoCurve {
                    group: 0,
                    lfo: 0,
                    knots: quiet_start_knots.clone(),
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);

        // Verify plan & snapshot reflect Wave::Curve + preserved tempo-synced rate + dirty flag.
        assert!(rack.parts[0].as_ref().unwrap().modified);
        let snap_quiet = rack.editor_snapshot(0).unwrap();
        assert_eq!(snap_quiet.groups[0].lfos[0].wave, WAVE_CODE_CURVE);
        assert_eq!(snap_quiet.groups[0].lfos[0].wave_name, "Curve");
        assert_eq!(snap_quiet.groups[0].lfos[0].curve, quiet_start_knots);
        assert_eq!(snap_quiet.undo_label, "LFO Curve");
        assert_eq!(
            rack.parts[0]
                .as_ref()
                .unwrap()
                .plan
                .as_ref()
                .unwrap()
                .groups[0]
                .lfos[0]
                .rate,
            ir::Rate::Beats(0.5),
            "SetGroupLfoCurve must preserve tempo-synced ir::Rate::Beats"
        );

        let quiet_rms = capture_note_rms(&mut rack, &mut audio);
        assert!(
            quiet_rms < sine_rms * 0.25,
            "MSEG curve holding y=0 at phase 0 must strongly attenuate early audio: quiet={quiet_rms}, sine={sine_rms}"
        );

        // Now draw the inverted MSEG curve: HIGH (editor y = 1.0 -> bipolar +1.0 -> unity gain)
        // for the first half, LOW in the second half.
        let loud_start_knots = vec![
            EditorCurveKnot {
                x: 0.0,
                y: 1.0,
                tension: 0.0,
                mode: 3,
            }, // Hold +1.0
            EditorCurveKnot {
                x: 0.5,
                y: 0.0,
                tension: 0.0,
                mode: 3,
            }, // Hold -1.0
            EditorCurveKnot {
                x: 1.0,
                y: 0.0,
                tension: 0.0,
                mode: 3,
            },
        ];
        assert!(
            rack.apply_editor_op(
                0,
                88,
                EditOp::SetGroupLfoCurve {
                    group: 0,
                    lfo: 0,
                    knots: loud_start_knots.clone(),
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);
        let loud_rms = capture_note_rms(&mut rack, &mut audio);
        assert!(
            loud_rms > sine_rms * 1.3 && loud_rms > quiet_rms * 4.0,
            "MSEG curve holding y=1 at phase 0 must boost early audio above sine and quiet: loud={loud_rms}, sine={sine_rms}, quiet={quiet_rms}"
        );

        // Adjusting rate/phase via SetGroupLfo with wave=8 must NOT clobber the custom Curve!
        assert!(
            rack.apply_editor_op(
                0,
                99,
                EditOp::SetGroupLfo {
                    group: 0,
                    lfo: 0,
                    wave: WAVE_CODE_CURVE,
                    rate_hz: 1.5,
                    fade_ms: 0.0,
                    phase: 0.0,
                    free_clock: false,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);
        assert_eq!(
            rack.editor_snapshot(0).unwrap().groups[0].lfos[0].curve,
            loud_start_knots,
            "SetGroupLfo with WAVE_CODE_CURVE must preserve custom MSEG knots"
        );

        // Undo 3 steps: SetGroupLfo(99) -> SetGroupLfoCurve(88) -> coalesced SetGroupLfoCurve(77).
        assert!(rack.undo_edit(0).is_some()); // undo 99
        assert!(rack.undo_edit(0).is_some()); // undo 88 -> back to quiet_start_knots
        pump(&mut rack, &mut audio, 2);
        assert_eq!(
            rack.editor_snapshot(0).unwrap().groups[0].lfos[0].curve,
            quiet_start_knots
        );
        assert!(rack.undo_edit(0).is_some()); // undo coalesced 77 -> back to original Sine + Beats(0.5)!
        pump(&mut rack, &mut audio, 2);

        let restored_lfo = rack.parts[0]
            .as_ref()
            .unwrap()
            .plan
            .as_ref()
            .unwrap()
            .groups[0]
            .lfos[0];
        assert_eq!(restored_lfo.wave, ir::Wave::Sine);
        assert_eq!(restored_lfo.rate, ir::Rate::Beats(0.5));

        let restored_rms = capture_note_rms(&mut rack, &mut audio);
        assert!(
            (restored_rms - sine_rms).abs() < sine_rms * 0.15,
            "Undo must restore original Sine LFO audio: restored={restored_rms}, original={sine_rms}"
        );

        // Redo restores the quiet-start MSEG curve cleanly!
        assert!(rack.redo_edit(0).is_some());
        pump(&mut rack, &mut audio, 2);
        assert_eq!(
            rack.editor_snapshot(0).unwrap().groups[0].lfos[0].curve,
            quiet_start_knots
        );
    }

    #[test]
    fn fx_gain_reduction_telemetry_tracks_compressor_and_multiband_with_zero_rt_allocs() {
        let (mut rack, mut audio) = build_rack_with_sine("fx_gr_telemetry");
        pump(&mut rack, &mut audio, 2);

        // Insert a Compressor on Inserts slot 0 and a Multiband Comp on Main slot 0.
        let ins_scope = EditScope::Rack {
            part: 0,
            rack: EditorRack::Inserts,
        };
        let main_scope = EditScope::Rack {
            part: 0,
            rack: EditorRack::Main,
        };
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::InsertEffect {
                    scope: ins_scope,
                    slot: 0,
                    effect_kind: "Compressor".to_owned(),
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::InsertEffect {
                    scope: main_scope,
                    slot: 0,
                    effect_kind: "Multiband Comp".to_owned(),
                },
            )
            .is_some()
        );
        // Set aggressive thresholds & fast attack so loud sine immediately compresses both slots.
        // Compressor: param 0 = Threshold (-60..0 dB -> norm 0.4 => -36 dB), param 1 = Ratio (norm 0.8),
        // param 2 = Attack (norm 0.0 -> fast).
        for (param, value) in [(0u16, 0.4_f32), (1, 0.8), (2, 0.0)] {
            assert!(
                rack.apply_editor_op(
                    0,
                    0,
                    EditOp::SetEffectParam {
                        scope: ins_scope,
                        slot: 0,
                        param,
                        value,
                    },
                )
                .is_some()
            );
        }
        // Multiband Comp: param 2 = Low Thr, 3 = Mid Thr, 4 = High Thr -> norm 0.35 (-39 dB),
        // param 5 = Ratio -> norm 0.8, param 6 = Attack -> norm 0.0.
        for (param, value) in [(2u16, 0.35_f32), (3, 0.35), (4, 0.35), (5, 0.8), (6, 0.0)] {
            assert!(
                rack.apply_editor_op(
                    0,
                    0,
                    EditOp::SetEffectParam {
                        scope: main_scope,
                        slot: 0,
                        param,
                        value,
                    },
                )
                .is_some()
            );
        }
        pump(&mut rack, &mut audio, 4);

        // At rest (no active audio): GR must be 0.0 dB and EditFrame capacity fixed.
        let cap_before = rack.parts[0]
            .as_ref()
            .unwrap()
            .editor_state
            .edit_frame
            .as_ref()
            .unwrap()
            .effects
            .capacity();
        let comp_idle = rack
            .effect_meter(0, EditorRack::Inserts, 0)
            .expect("compressor meter at rest");
        assert_eq!(comp_idle.gain_reduction_db, 0.0);
        assert!(!comp_idle.has_bands);

        // Play a loud note and pump blocks so both dynamics units compress on the live audio thread.
        rack.play(note_on(60));
        let mut comp_min_gr = 0.0_f32;
        let mut mb_min_gr = 0.0_f32;
        let mut mb_saw_bands = false;
        let mut mb_band_min = 0.0_f32;
        for _ in 0..8 {
            pump(&mut rack, &mut audio, 2);
            if let Some(m) = rack.effect_meter(0, EditorRack::Inserts, 0) {
                comp_min_gr = comp_min_gr.min(m.gain_reduction_db);
            }
            if let Some(m) = rack.effect_meter(0, EditorRack::Main, 0) {
                mb_min_gr = mb_min_gr.min(m.gain_reduction_db);
                mb_saw_bands |= m.has_bands;
                for b in m.band_gr_db {
                    mb_band_min = mb_band_min.min(b);
                }
            }
        }
        let cap_after = rack.parts[0]
            .as_ref()
            .unwrap()
            .editor_state
            .edit_frame
            .as_ref()
            .unwrap()
            .effects
            .capacity();
        assert_eq!(
            cap_before, cap_after,
            "fill_edit_frame must never grow/reallocate EditFrame.effects on the audio thread"
        );
        assert!(
            comp_min_gr < -0.5,
            "loud note through Compressor must report negative GR dB, got {comp_min_gr}"
        );
        assert!(
            mb_saw_bands && mb_min_gr < -0.5 && mb_band_min < -0.5,
            "loud note through Multiband Comp must report 3-band negative GR dB, got gr={mb_min_gr}, band_min={mb_band_min}, has_bands={mb_saw_bands}"
        );

        // Also check bulk Rack::effect_meters includes both slots.
        let all = rack.effect_meters(0);
        assert!(
            all.iter()
                .any(|m| m.rack == EditorRack::Inserts && m.slot == 0)
        );
        assert!(
            all.iter()
                .any(|m| m.rack == EditorRack::Main && m.slot == 0 && m.has_bands)
        );
    }

    #[test]
    fn smooth_random_lfo_and_ott_multiband_params_roundtrip_through_editor_bridge() {
        let (mut rack, mut audio) = build_rack_with_sine("smooth_rnd_and_ott");
        pump(&mut rack, &mut audio, 2);

        // 1. Add and configure a SmoothRandom LFO (wave code 9) via EditOp -> EditorSnapshot.
        let before_lfos = rack.editor_snapshot(0).expect("snap").groups[0].lfos.len();
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddLfo {
                    group: 0,
                    wave: kontra_engine::edit::WAVE_CODE_SMOOTH_RANDOM,
                    rate_hz: 2.5,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 3);
        let snap = rack.editor_snapshot(0).expect("snap");
        assert_eq!(snap.groups[0].lfos.len(), before_lfos + 1);
        assert_eq!(
            snap.groups[0].lfos[before_lfos].wave,
            kontra_engine::edit::WAVE_CODE_SMOOTH_RANDOM
        );
        assert_eq!(snap.groups[0].lfos[before_lfos].wave_name, "Smooth Rnd");
        assert_eq!(
            rack.parts[0]
                .as_ref()
                .unwrap()
                .plan
                .as_ref()
                .unwrap()
                .groups[0]
                .lfos[before_lfos]
                .wave,
            ir::Wave::SmoothRandom
        );

        // 2. Insert Multiband Comp and dial OTT upward compression params (Up Thr / Up Ratio / Up Max).
        let scope = EditScope::Rack {
            part: 0,
            rack: EditorRack::Main,
        };
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::InsertEffect {
                    scope,
                    slot: 0,
                    effect_kind: "Multiband Comp".to_owned(),
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 3);
        let mb_slot = rack
            .editor_snapshot(0)
            .expect("snap")
            .effects
            .into_iter()
            .find(|e| e.rack == EditorRack::Main && e.slot == 0)
            .expect("multiband slot");
        let up_thr = mb_slot
            .params
            .iter()
            .find(|p| p.name == "Up Thr")
            .expect("Up Thr param")
            .id;
        let up_ratio = mb_slot
            .params
            .iter()
            .find(|p| p.name == "Up Ratio")
            .expect("Up Ratio param")
            .id;
        let up_max = mb_slot
            .params
            .iter()
            .find(|p| p.name == "Up Max")
            .expect("Up Max param")
            .id;

        for (param, value) in [(up_thr, 0.5_f32), (up_ratio, 0.35), (up_max, 0.5)] {
            assert!(
                rack.apply_editor_op(
                    0,
                    0,
                    EditOp::SetEffectParam {
                        scope,
                        slot: 0,
                        param,
                        value,
                    },
                )
                .is_some()
            );
        }
        pump(&mut rack, &mut audio, 3);
        let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
        let mb = plan
            .main
            .first()
            .and_then(|s| s.as_ref())
            .and_then(|e| match &e.kind {
                ir::EffectKind::MultibandComp(mb) => Some(mb),
                _ => None,
            })
            .expect("expected MultibandComp on Main slot 0");
        for b in &mb.bands {
            assert!(
                (b.upward_threshold_db - (-30.0)).abs() < 0.25,
                "Up Thr norm 0.5 must map to -30 dB, got {}",
                b.upward_threshold_db
            );
            assert!(
                b.upward_ratio > 2.5,
                "Up Ratio norm 0.35 must engage upward compression (>2.5), got {}",
                b.upward_ratio
            );
            assert!(
                (b.upward_max_gain_db - 18.0).abs() < 0.25,
                "Up Max norm 0.5 must map to 18 dB, got {}",
                b.upward_max_gain_db
            );
        }
    }

    #[test]
    fn set_group_lfo_preserves_multi_chaos_square_and_curve_waves_through_bridge() {
        let (mut rack, mut audio) = build_rack_with_sine("lfo_wave_preserve");
        pump(&mut rack, &mut audio, 2);

        let custom_multi = ir::Wave::Multi {
            weights: [0.6, -0.4, 0.25, 0.15, 0.05, -0.1],
            width: 0.3,
            normalize: true,
        };
        let custom_chaos = ir::Wave::Chaos {
            attractor: ir::Attractor::Rossler {
                a: 0.15,
                b: 0.2,
                c: 10.0,
            },
            step: 2.91,
            scale: 0.057,
        };
        let custom_square = ir::Wave::Square { width: 0.2 };
        let custom_curve = ir::Wave::Curve(ir::MsegCurve::trance_gate_8());

        let make_lfo = |wave| ir::Lfo {
            wave,
            rate: ir::Rate::Hz(1.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        };

        let generation = rack.part_generation(0).expect("part generation");
        rack.mutate_group_structural(0, generation, 0, |g| {
            g.lfos = vec![
                make_lfo(custom_multi),
                make_lfo(custom_chaos),
                make_lfo(custom_square),
                make_lfo(custom_curve),
            ];
        });
        pump(&mut rack, &mut audio, 3);

        // Editing Rate/Fade/Phase/Retrigger via SetGroupLfo with matching wave code
        // must preserve Multi, Chaos, Square { width: 0.2 }, and Curve(custom) verbatim.
        let cases = [
            (
                0usize,
                WAVE_CODE_MULTI,
                "Multi",
                custom_multi,
                3.5_f32,
                120.0_f32,
                0.25_f32,
                true,
            ),
            (
                1,
                WAVE_CODE_CHAOS,
                "Chaos",
                custom_chaos,
                4.25,
                250.0,
                0.5,
                true,
            ),
            (2, 4, "Square", custom_square, 2.5, 40.0, 0.75, false),
            (
                3,
                WAVE_CODE_CURVE,
                "Curve",
                custom_curve,
                1.75,
                15.0,
                0.1,
                true,
            ),
        ];

        for &(lfo, wave, _, _, rate_hz, fade_ms, phase, free_clock) in &cases {
            assert!(
                rack.apply_editor_op(
                    0,
                    0,
                    EditOp::SetGroupLfo {
                        group: 0,
                        lfo,
                        wave,
                        rate_hz,
                        fade_ms,
                        phase,
                        free_clock,
                    },
                )
                .is_some()
            );
        }
        pump(&mut rack, &mut audio, 3);

        let snap = rack.editor_snapshot(0).expect("editor snapshot");
        let plan_lfos = &rack.parts[0]
            .as_ref()
            .unwrap()
            .plan
            .as_ref()
            .unwrap()
            .groups[0]
            .lfos;
        for &(lfo, wave, name, expected_wave, rate_hz, fade_ms, phase, free_clock) in &cases {
            assert_eq!(
                plan_lfos[lfo].wave, expected_wave,
                "Part.plan LFO {lfo} ({name}) must preserve exact wave after SetGroupLfo"
            );
            assert_eq!(plan_lfos[lfo].rate, ir::Rate::Hz(rate_hz));
            assert_eq!(plan_lfos[lfo].fade_ms, fade_ms);
            assert_eq!(plan_lfos[lfo].phase, phase);
            assert_eq!(
                plan_lfos[lfo].clock,
                if free_clock {
                    ir::Clock::Free
                } else {
                    ir::Clock::Voice
                }
            );

            let snap_lfo = &snap.groups[0].lfos[lfo];
            assert_eq!(
                snap_lfo.wave, wave,
                "live Engine EditFrame LFO {lfo} ({name}) must report matching wave code"
            );
            assert_eq!(snap_lfo.wave_name, name);
            assert!((snap_lfo.rate_hz - rate_hz).abs() < 1e-4);
            assert!((snap_lfo.fade_ms - fade_ms).abs() < 1e-4);
            assert!((snap_lfo.phase - phase).abs() < 1e-4);
            assert_eq!(snap_lfo.free_clock, free_clock);
        }
        assert_eq!(
            snap.groups[0].lfos[2].curve,
            mseg_curve_to_editor_knots(&ir::MsegCurve::square(0.2)),
            "Square LFO with width=0.2 must keep 0.2 duty-cycle preview curve"
        );
        assert_eq!(
            snap.groups[0].lfos[3].curve,
            mseg_curve_to_editor_knots(&ir::MsegCurve::trance_gate_8()),
            "Curve LFO must keep custom MSEG knots"
        );

        // Explicitly switching wave codes cleanly updates the wave, including to Multi (6) & Chaos (7).
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetGroupLfo {
                    group: 0,
                    lfo: 0,
                    wave: 2, // Saw
                    rate_hz: 2.0,
                    fade_ms: 0.0,
                    phase: 0.0,
                    free_clock: false,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetGroupLfo {
                    group: 0,
                    lfo: 0,
                    wave: 6, // Multi
                    rate_hz: 2.0,
                    fade_ms: 0.0,
                    phase: 0.0,
                    free_clock: false,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetGroupLfo {
                    group: 0,
                    lfo: 1,
                    wave: 1, // Triangle
                    rate_hz: 2.0,
                    fade_ms: 0.0,
                    phase: 0.0,
                    free_clock: false,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetGroupLfo {
                    group: 0,
                    lfo: 1,
                    wave: 7, // Chaos
                    rate_hz: 2.0,
                    fade_ms: 0.0,
                    phase: 0.0,
                    free_clock: false,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 3);

        let snap_after = rack.editor_snapshot(0).expect("snap after switch");
        let plan_after = &rack.parts[0]
            .as_ref()
            .unwrap()
            .plan
            .as_ref()
            .unwrap()
            .groups[0]
            .lfos;
        assert!(matches!(plan_after[0].wave, ir::Wave::Multi { .. }));
        assert!(matches!(plan_after[1].wave, ir::Wave::Chaos { .. }));
        assert_eq!(snap_after.groups[0].lfos[0].wave, WAVE_CODE_MULTI);
        assert_eq!(snap_after.groups[0].lfos[0].wave_name, "Multi");
        assert_eq!(snap_after.groups[0].lfos[1].wave, WAVE_CODE_CHAOS);
        assert_eq!(snap_after.groups[0].lfos[1].wave_name, "Chaos");

        // Undo the 4 wave switches restores the original custom Multi & Chaos waves cleanly.
        for _ in 0..4 {
            assert!(rack.undo_edit(0).is_some());
        }
        pump(&mut rack, &mut audio, 3);
        let plan_undone = &rack.parts[0]
            .as_ref()
            .unwrap()
            .plan
            .as_ref()
            .unwrap()
            .groups[0]
            .lfos;
        assert_eq!(plan_undone[0].wave, custom_multi);
        assert_eq!(plan_undone[1].wave, custom_chaos);
        assert_eq!(plan_undone[2].wave, custom_square);
        assert_eq!(plan_undone[3].wave, custom_curve);

        // AddLfo with wave codes 6 (Multi) and 7 (Chaos) also creates real Multi/Chaos LFOs.
        let (mut rack2, mut audio2) = build_rack_with_sine("lfo_add_multi_chaos");
        pump(&mut rack2, &mut audio2, 2);
        assert!(
            rack2
                .apply_editor_op(
                    0,
                    0,
                    EditOp::AddLfo {
                        group: 0,
                        wave: WAVE_CODE_MULTI,
                        rate_hz: 1.5,
                    },
                )
                .is_some()
        );
        assert!(
            rack2
                .apply_editor_op(
                    0,
                    0,
                    EditOp::AddLfo {
                        group: 0,
                        wave: WAVE_CODE_CHAOS,
                        rate_hz: 3.0,
                    },
                )
                .is_some()
        );
        pump(&mut rack2, &mut audio2, 3);
        let snap2 = rack2.editor_snapshot(0).expect("snap2");
        let plan2 = &rack2.parts[0]
            .as_ref()
            .unwrap()
            .plan
            .as_ref()
            .unwrap()
            .groups[0]
            .lfos;
        assert!(matches!(plan2[1].wave, ir::Wave::Multi { .. }));
        assert!(matches!(plan2[2].wave, ir::Wave::Chaos { .. }));
        assert_eq!(snap2.groups[0].lfos[1].wave, WAVE_CODE_MULTI);
        assert_eq!(snap2.groups[0].lfos[1].wave_name, "Multi");
        assert_eq!(snap2.groups[0].lfos[2].wave, WAVE_CODE_CHAOS);
        assert_eq!(snap2.groups[0].lfos[2].wave_name, "Chaos");
    }

    fn insert(kind: ir::EffectKind) -> ir::Effect {
        ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }
    }

    fn bells(shape: ir::Shape, hz: f32, q: f32, gain_db: f32) -> ir::EffectKind {
        let mut bands = [ir::Bell::FLAT; 4];
        bands[1] = ir::Bell {
            shape,
            hz,
            q,
            gain_db,
        };
        ir::EffectKind::Eq(bands)
    }

    #[test]
    fn editor_reports_prepared_group_insert_scope() {
        for (name, voice, sum) in [("Compressor", 1, 0), ("Delay", 0, 1), ("Filter", 0, 1)] {
            let fx = crate::kinds::unit(name, ir::RackAt::Group(0)).expect("effect available");
            let (mut rack, mut audio) = build_rack(name, 440.0, Some(fx));
            pump(&mut rack, &mut audio, 3);
            let snap = rack.editor_snapshot(0).expect("live snapshot");
            let group = &snap.groups[0];
            assert_eq!(
                (group.voice_inserts, group.sum_inserts & 1),
                (voice, sum),
                "{name}"
            );
        }
    }

    #[test]
    fn filter_route_rebuilds_voice_scope_and_undo_restores_shared_filter() {
        let fx = crate::kinds::unit("Filter", ir::RackAt::Group(0)).expect("filter");
        let (mut rack, mut audio) = build_rack("filter_scope", 440.0, Some(fx));
        let check = |rack: &mut Rack, audio: &mut RackAudio, voice, sum| {
            pump(rack, audio, 4);
            let snap = rack.editor_snapshot(0).expect("live snapshot");
            let group = &snap.groups[0];
            assert_eq!((group.voice_inserts, group.sum_inserts & 1), (voice, sum));
        };
        check(&mut rack, &mut audio, 0, 1);
        let add = EditOp::AddModRoute {
            group: 0,
            source: "Velocity".into(),
            target: "Filter Cutoff".into(),
            depth: 0.5,
        };
        assert!(rack.apply_editor_op(0, 0, add).is_some());
        check(&mut rack, &mut audio, 1, 0);
        assert!(rack.undo_edit(0).is_some());
        check(&mut rack, &mut audio, 0, 1);
    }

    fn group_effect(rack: &Rack) -> EditorEffectSlot {
        rack.editor_snapshot(0)
            .expect("snapshot")
            .effects
            .into_iter()
            .find(|e| e.rack == EditorRack::Group(0) && e.slot == 0)
            .expect("the effect of the group")
    }

    const GROUP: EditScope = EditScope::Rack {
        part: 0,
        rack: EditorRack::Group(0),
    };

    #[test]
    fn one_undo_restores_the_frequency_and_the_gain_of_an_eq_drag() {
        let eq = insert(bells(ir::Shape::Peak, 700.0, 1.4, 5.0));
        let (mut rack, mut audio) = build_rack("eq_drag", 440.0, Some(eq));
        pump(&mut rack, &mut audio, 3);
        let before = group_effect(&rack);
        // Three moves of one drag, both values each time.
        for step in 1..=3u8 {
            let to = f32::from(step) / 10.0;
            let op = EditOp::SetEffectParams {
                scope: GROUP,
                slot: 0,
                values: vec![(3, 0.5 + to), (4, 0.6 - to)],
            };
            assert!(rack.apply_editor_op(0, 77, op).is_some());
            pump(&mut rack, &mut audio, 1);
        }
        pump(&mut rack, &mut audio, 2);
        let moved = group_effect(&rack);
        assert!((moved.params[3].norm - 0.8).abs() < 1e-4);
        assert!((moved.params[4].norm - 0.3).abs() < 1e-4);
        assert_eq!(rack.editor_snapshot(0).expect("snapshot").delta_count, 1);

        assert!(rack.undo_edit(0).is_some());
        pump(&mut rack, &mut audio, 3);
        for (was, is) in before.params.iter().zip(&group_effect(&rack).params) {
            assert!(
                (was.phys - is.phys).abs() <= 1e-3 * was.phys.abs().max(1.0),
                "{}: {} then {}",
                was.name,
                was.phys,
                is.phys
            );
        }
        assert!(!rack.editor_snapshot(0).expect("snapshot").can_undo);

        assert!(rack.redo_edit(0).is_some());
        pump(&mut rack, &mut audio, 3);
        assert_eq!(group_effect(&rack).params, moved.params);
    }

    #[test]
    fn undo_restores_values_the_control_cannot_reach() {
        // A gain past the end of the range.
        let loud = insert(bells(ir::Shape::Peak, 700.0, 1.4, 31.0));
        let (mut rack, mut audio) = build_rack("eq_loud", 440.0, Some(loud.clone()));
        pump(&mut rack, &mut audio, 2);
        let op = EditOp::SetEffectParams {
            scope: GROUP,
            slot: 0,
            values: vec![(3, 0.2), (4, 0.5)],
        };
        assert!(rack.apply_editor_op(0, 0, op).is_some());
        assert!(rack.undo_edit(0).is_some());
        let plan = rack.parts[0].as_ref().and_then(|p| p.plan.clone());
        let now = plan.and_then(|p| p.groups[0].inserts[0].clone());
        assert_eq!(now.map(|e| e.kind), Some(loud.kind));
    }

    #[test]
    fn every_parameter_says_its_physical_value_and_its_range() {
        let kinds = crate::kinds::all();
        assert!(!kinds.is_empty());
        for kind in kinds {
            let mut params = [EditParamLive::default(); MAX_EFFECT_PARAMS];
            let count = reflect_effect_params(&kind.effect, &mut params);
            for live in params.iter().take(usize::from(count)) {
                let p = editor_param(live, false);
                if !live.taper.reaches(live.phys) {
                    continue;
                }
                let (lo, hi) = p.taper.range();
                assert!(
                    (p.taper.phys(p.norm) - p.phys).abs() <= 1e-3 * (hi - lo).abs(),
                    "{} {}: {} at {} of {lo}..{hi}",
                    kind.name,
                    p.name,
                    p.phys,
                    p.norm
                );
            }
        }
    }

    #[test]
    fn the_mixer_reads_the_ranges_and_shapes_of_the_engine() {
        for kind in crate::kinds::all() {
            let mut params = [EditParamLive::default(); MAX_EFFECT_PARAMS];
            let count = reflect_effect_params(&kind.effect, &mut params);
            for live in params.iter().take(usize::from(count)) {
                let p = editor_param(live, false);
                let known = EditorTaper::standard(kind.name, p.id);
                assert!(
                    known == EditorTaper::Unit || known == p.taper,
                    "{} {}: {known:?}, the engine has {:?}",
                    kind.name,
                    p.name,
                    p.taper
                );
            }
            let known = EditorShape::standard(kind.name);
            if known != EditorShape::Plain {
                assert_eq!(known, effect_shape(&kind.effect.kind), "{}", kind.name);
            }
        }
    }

    /// What `kind` does to a sine at `hz` on the audio thread, in dB.
    fn heard_db(tag: &str, hz: f32, kind: ir::EffectKind) -> f64 {
        let level = |tag: String, effect| {
            let (mut rack, mut audio) = build_rack(&tag, hz, effect);
            pump(&mut rack, &mut audio, 2);
            rack.play(note_on(60));
            let heard = pump(&mut rack, &mut audio, 12_000 / BLOCK);
            f64::from(rms(&heard[heard.len() / 2..]))
        };
        let (wet, dry) = (
            level(format!("{tag}_wet"), Some(insert(kind))),
            level(format!("{tag}_dry"), None),
        );
        20.0 * (wet / dry).log10()
    }

    #[test]
    fn the_drawn_response_is_the_one_heard() {
        use ir::Shape as S;
        let filter = |pass, stages, damping| {
            ir::EffectKind::Filter(ir::Filter {
                pass,
                hz: 900.0,
                stages,
                damping,
                ..ir::Filter::default()
            })
        };
        let cases = [
            ("bell", bells(S::Peak, 900.0, 2.0, 9.0)),
            ("low_shelf", bells(S::LowShelf, 900.0, 0.8, -8.0)),
            ("high_shelf", bells(S::HighShelf, 900.0, 0.8, 7.0)),
            ("high_pass", bells(S::HighPass, 900.0, 0.9, 0.0)),
            ("low_pass", bells(S::LowPass, 900.0, 0.9, 0.0)),
            ("lp2", filter(ir::Pass::Low, 1, [0.5; 3])),
            ("hp4", filter(ir::Pass::High, 2, [1.8, 0.7, 1.0])),
            ("bp4", filter(ir::Pass::Band, 2, [1.0, 0.7, 1.0])),
            ("notch", filter(ir::Pass::Notch, 1, [1.0; 3])),
        ];
        for (name, kind) in cases {
            let mut params = [EditParamLive::default(); MAX_EFFECT_PARAMS];
            reflect_effect_params(&insert(kind.clone()), &mut params);
            let shape = effect_shape(&kind);
            for hz in [300.0f32, 700.0, 2_500.0] {
                let at = f64::from(hz);
                let drawn = match &shape {
                    EditorShape::Eq(bands) => {
                        bands[1].response_db(params[3].phys, params[5].phys, params[4].phys, at)
                    }
                    EditorShape::Filter(f) => f.response_db(params[0].phys, params[1].phys, at),
                    other => panic!("{name} drawn as {other:?}"),
                };
                let heard = heard_db(&format!("{name}_{hz}"), hz, kind.clone());
                assert!(
                    (drawn - heard).abs() < 0.4,
                    "{name} at {hz} Hz: drawn {drawn:.2} dB, heard {heard:.2} dB"
                );
            }
        }
    }

    /// A mono sample of `frames` at a steady `level`, nothing of it in memory but `pins`.
    fn flat_sample(
        store: &mut Store,
        name: &str,
        frames: u64,
        level: f32,
        pins: &[std::ops::Range<u64>],
    ) -> Arc<kontra_stream::Sample> {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let bytes: Vec<u8> = (0..frames).flat_map(|_| level.to_le_bytes()).collect();
        let key = BlobKey {
            file: name.into(),
            offset: 0,
            fmt,
        };
        store
            .load(&key, Arc::new(MemSource::new(fmt, bytes)), frames, pins)
            .expect("load sample")
    }

    #[test]
    fn peaks_wait_for_the_pages_instead_of_keeping_silence() {
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let client = store.client();
        let frames = 400_000;
        let sample = flat_sample(&mut store, "streamed", frames, 0.6, &[]);
        assert!(
            !sample.is_resident(0, frames),
            "the test needs a sample that is not in memory"
        );
        let cache = crate::edit::PeakCache::new(crate::edit::PeakDetail::ROW);
        assert!(!cache.advance(std::slice::from_ref(&sample), &client));
        assert!(cache.get(&sample).is_none(), "kept what was not read");

        let start = std::time::Instant::now();
        while !cache.advance(std::slice::from_ref(&sample), &client) {
            assert!(start.elapsed().as_secs() < 20, "the pages never came");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let peaks = cache.get(&sample).expect("read");
        assert_eq!(peaks.len(), crate::edit::PeakDetail::ROW.bins);
        assert!(
            peaks.iter().flatten().all(|p| (p - 0.6).abs() < 1e-3),
            "{peaks:?}"
        );
    }

    #[test]
    fn many_samples_keep_their_own_peaks_and_the_shown_ones_stay() {
        use crate::edit::{PeakCache, PeakDetail};
        let most = PeakDetail::ROW.kept;
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let client = store.client();
        let level = |i: usize| (i % 97 + 1) as f32 / 100.0;
        let whole = 0..16;
        let samples: Vec<_> = (0..most + 40)
            .map(|i| {
                let name = format!("flat_{i}");
                flat_sample(
                    &mut store,
                    &name,
                    16,
                    level(i),
                    std::slice::from_ref(&whole),
                )
            })
            .collect();
        let cache = PeakCache::new(PeakDetail::ROW);
        let read = |some: &[Arc<kontra_stream::Sample>]| {
            while some.iter().any(|s| cache.get(s).is_none()) {
                cache.advance(some, &client);
            }
        };
        read(&samples[..700]);
        // Past the old limit of 512 every one is still there, and is the one of its sample.
        for (i, s) in samples.iter().enumerate().take(700) {
            let peaks = cache.get(s).expect("kept");
            assert!(
                (peaks[0][1] - level(i)).abs() < 1e-3,
                "sample {i}: {peaks:?}"
            );
        }
        // Past the new one, those shown longest ago leave.
        for page in samples[700..].chunks(512) {
            read(page);
            cache.advance(&samples[..40], &client);
        }
        assert!(samples[..40].iter().all(|s| cache.get(s).is_some()));
        let kept = samples.iter().filter(|s| cache.get(s).is_some()).count();
        assert_eq!(kept, most);
    }

    #[test]
    fn only_the_shown_zones_are_read() {
        let (mut rack, mut audio) = build_rack_with_sine("lazy_peaks");
        pump(&mut rack, &mut audio, 2);
        let snap = rack.editor_snapshot(0).expect("snapshot");
        assert!(snap.zones[0].peaks.is_empty(), "read before it was shown");
        assert_eq!(snap.zones[0].frames, 24_000);
        let revision = rack.editor_revision(0);
        snap.peak_wants.show([0], Some(0));
        pump(&mut rack, &mut audio, 1);
        assert_ne!(rack.editor_revision(0), revision, "the editor must draw it");
        let snap = rack.editor_snapshot(0).expect("snapshot");
        let peaks = &snap.zones[0].peaks;
        assert!(peaks.iter().any(|&[lo, _]| lo < -0.4), "{peaks:?}");
        assert!(peaks.iter().any(|&[_, hi]| hi > 0.4), "{peaks:?}");
        assert!(peaks.iter().all(|[lo, hi]| lo <= hi));
    }

    /// A long sample with one loud frame far from the start of any bin.
    #[test]
    fn the_open_sample_shows_every_frame() {
        use crate::edit::{PeakCache, PeakDetail};
        let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
        let client = store.client();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let frames = PeakDetail::OPEN.bins as u64 * 600;
        let click = frames / 2 + 599;
        let level = |i: u64| if i == click { -0.9_f32 } else { 0.1 };
        let bytes: Vec<u8> = (0..frames).flat_map(|i| level(i).to_le_bytes()).collect();
        let key = BlobKey {
            file: "click".into(),
            offset: 0,
            fmt,
        };
        let sample = store
            .load(&key, Arc::new(MemSource::new(fmt, bytes)), frames, &[])
            .expect("load sample");
        let cache = PeakCache::new(PeakDetail::OPEN);
        let start = std::time::Instant::now();
        while !cache.advance(std::slice::from_ref(&sample), &client) {
            assert!(start.elapsed().as_secs() < 20, "the pages never came");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let peaks = cache.get(&sample).expect("read");
        assert_eq!(peaks[(click / 600) as usize], [-0.9, 0.1]);
    }

    #[test]
    fn a_new_slice_moves_to_a_zero_crossing_and_the_others_stay() {
        let (mut rack, mut audio) = build_rack_with_sine("slice_snap");
        pump(&mut rack, &mut audio, 2);
        let mut set = |slices: Vec<u32>, zero_crossing_snap| {
            let op = EditOp::SetZoneSlice {
                group: 0,
                zone: 0,
                slices,
                zero_crossing_snap,
            };
            rack.apply_editor_op(0, 0, op).expect("applied");
            let slices = rack.editor_snapshot(0).expect("snapshot").zones[0]
                .slices
                .clone();
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            (slices, Arc::clone(&plan.zones[0].region.sample))
        };
        let (all, sample) = set((4000..4020).collect(), false);
        let value = |at: u32| {
            let mut frame = [[0.0; 2]; 2];
            sample.read_file(u64::from(at), &mut frame).expect("read");
            frame.map(|[l, _]| l)
        };
        let far = |at: &u32| value(*at)[0].abs();
        let loud = all.into_iter().max_by(|a, b| far(a).total_cmp(&far(b)));
        let loud = loud.expect("a slice");
        assert_eq!(set(vec![loud], false).0, [loud]);

        let (slices, _) = set(vec![loud, 12_000 + loud], true);
        assert!(slices.contains(&loud), "it stood there before: {slices:?}");
        let new = slices.into_iter().find(|s| *s != loud).expect("two slices");
        let [before, _] = value(new - 1);
        let [at, after] = value(new);
        assert!(
            before * at <= 0.0 || at * after <= 0.0,
            "{before} {at} {after} at {new}"
        );
    }

    #[test]
    fn add_lfo_exposes_sixteen_lfos_and_rejects_overflow_without_bogus_undo() {
        let (mut rack, mut audio) = build_rack_with_sine("lfo_cap_16");
        pump(&mut rack, &mut audio, 2);

        let initial = rack.editor_snapshot(0).expect("snap").groups[0].lfos.len();
        assert!(initial < MAX_GROUP_LFOS);

        for i in initial..MAX_GROUP_LFOS {
            assert!(
                rack.apply_editor_op(
                    0,
                    0,
                    EditOp::AddLfo {
                        group: 0,
                        wave: (i % 5) as u8,
                        rate_hz: 0.5 + i as f32 * 0.25,
                    },
                )
                .is_some(),
                "AddLfo #{i} must succeed up to MAX_GROUP_LFOS ({MAX_GROUP_LFOS})"
            );
        }
        pump(&mut rack, &mut audio, 3);
        let snap = rack.editor_snapshot(0).expect("snap after 16");
        assert_eq!(snap.groups[0].lfos.len(), MAX_GROUP_LFOS);
        let deltas_at_cap = snap.delta_count;

        // Adding a 17th LFO must be cleanly rejected with zero hidden LFOs and zero bogus Undo.
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddLfo {
                    group: 0,
                    wave: 0,
                    rate_hz: 2.0,
                },
            )
            .is_none(),
            "AddLfo past MAX_GROUP_LFOS must return None"
        );
        pump(&mut rack, &mut audio, 2);
        let snap_after = rack.editor_snapshot(0).expect("snap after cap rejection");
        assert_eq!(snap_after.groups[0].lfos.len(), MAX_GROUP_LFOS);
        assert_eq!(snap_after.delta_count, deltas_at_cap);
    }

    #[test]
    fn fx_slot_param_mod_targets_route_to_effect_param_and_roundtrip() {
        let (mut rack, mut audio) = build_rack_with_sine("fx_mod_targets");
        pump(&mut rack, &mut audio, 2);

        // Insert Overdrive at slot 0 and Compressor at slot 1 on Group 0.
        let scope = EditScope::Group { part: 0, group: 0 };
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::InsertEffect {
                    scope,
                    slot: 0,
                    effect_kind: "Overdrive".to_owned(),
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::InsertEffect {
                    scope,
                    slot: 1,
                    effect_kind: "Compressor".to_owned(),
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);

        let cases = [
            (
                "fx:0:drive",
                ir::ParamAddr::EffectParam {
                    insert: 0,
                    param: ir::EffectParam::OverdriveDrive,
                },
                "fx:0:drive",
            ),
            (
                "fx:1:threshold",
                ir::ParamAddr::EffectParam {
                    insert: 1,
                    param: ir::EffectParam::CompressorThreshold,
                },
                "fx:1:threshold",
            ),
            (
                "fx:1:mix",
                ir::ParamAddr::EffectParam {
                    insert: 1,
                    param: ir::EffectParam::CompressorMix,
                },
                "fx:1:mix",
            ),
            (
                "fx:2:output",
                ir::ParamAddr::EffectParam {
                    insert: 2,
                    param: ir::EffectParam::Output,
                },
                "fx:2:output",
            ),
            (
                "fx:3:low_gain",
                ir::ParamAddr::EffectParam {
                    insert: 3,
                    param: ir::EffectParam::BellGain(0),
                },
                "fx:3:low_gain",
            ),
        ];

        for &(target, expected_addr, expected_formatted) in &cases {
            assert!(
                rack.apply_editor_op(
                    0,
                    0,
                    EditOp::AddModRoute {
                        group: 0,
                        source: "LFO 1".to_owned(),
                        target: target.to_owned(),
                        depth: 0.45,
                    },
                )
                .is_some(),
                "AddModRoute must accept {target}"
            );
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            let last = plan.groups[0].mods.last().expect("added route");
            assert_eq!(last.route.target, expected_addr, "target {target}");
            pump(&mut rack, &mut audio, 2);
            let snap = rack.editor_snapshot(0).expect("snap");
            let snap_last = snap.mod_routes.last().expect("snap route");
            assert_eq!(snap_last.target, expected_formatted);
        }

        // Unknown FX param or out-of-range slot must be rejected cleanly.
        let before = rack.editor_snapshot(0).expect("snap").mod_routes.len();
        for bad in ["fx:0:nonexistent_knob", "fx:9:drive", "fx:bad:drive"] {
            assert!(
                rack.apply_editor_op(
                    0,
                    0,
                    EditOp::AddModRoute {
                        group: 0,
                        source: "LFO 1".to_owned(),
                        target: bad.to_owned(),
                        depth: 0.5,
                    },
                )
                .is_none(),
                "invalid FX mod target {bad} must be rejected"
            );
        }
        assert_eq!(
            rack.editor_snapshot(0).expect("snap").mod_routes.len(),
            before
        );
    }

    #[test]
    fn mod_envelope_crud_audio_routing_undo_redo_and_non_ahdsr_readonly() {
        let (mut rack, mut audio) = build_rack_with_sine("mod_env_crud");
        pump(&mut rack, &mut audio, 2);

        // 1. Adding a mod envelope seeds slot 0 (Amp Env mirror) and creates slot 1 (Envelope 2).
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModEnvelope {
                    group: 0,
                    attack_ms: 15.0,
                    hold_ms: 0.0,
                    decay_ms: 300.0,
                    sustain: 0.2,
                    release_ms: 180.0,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);
        let snap = rack.editor_snapshot(0).expect("snap after add env");
        assert_eq!(snap.groups[0].mod_envelopes.len(), 2);
        assert!(snap.groups[0].mod_envelopes[1].editable_ahdsr);
        assert_eq!(snap.groups[0].mod_envelopes[1].kind_label, "AHDSR");
        assert!((snap.groups[0].mod_envelopes[1].envelope.decay_ms - 300.0).abs() < 1e-3);

        // 2. Editing Envelope 2 updates both Plan and snapshot.
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetModEnvelope {
                    group: 0,
                    envelope: 1,
                    attack_ms: 40.0,
                    hold_ms: 10.0,
                    decay_ms: 500.0,
                    sustain: 0.65,
                    release_ms: 250.0,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);
        let snap = rack.editor_snapshot(0).expect("snap after set env");
        assert!((snap.groups[0].mod_envelopes[1].envelope.attack_ms - 40.0).abs() < 1e-3);
        assert!((snap.groups[0].mod_envelopes[1].envelope.sustain - 0.65).abs() < 1e-3);

        // 3. Add a third envelope (Envelope 3) and routes from Envelope 2 and Envelope 3.
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModEnvelope {
                    group: 0,
                    attack_ms: 5.0,
                    hold_ms: 0.0,
                    decay_ms: 120.0,
                    sustain: 0.0,
                    release_ms: 90.0,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "Envelope 2".to_owned(),
                    target: "Pitch".to_owned(),
                    depth: 0.5,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "Envelope 3".to_owned(),
                    target: "Pan".to_owned(),
                    depth: -0.4,
                },
            )
            .is_some()
        );

        // 4. Removing Envelope 2 drops its Pitch route and shifts Envelope 3's Pan route to Envelope 2.
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::RemoveModEnvelope {
                    group: 0,
                    envelope: 1,
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);
        let snap = rack.editor_snapshot(0).expect("snap after remove env 2");
        assert_eq!(snap.groups[0].mod_envelopes.len(), 2);
        assert_eq!(snap.mod_routes.len(), 1);
        assert_eq!(snap.mod_routes[0].source, "Envelope 2");
        assert_eq!(snap.mod_routes[0].target, "Pan");

        // 5. Undo restores Envelope 2 and BOTH routes at their original indices!
        assert!(rack.undo_edit(0).is_some());
        pump(&mut rack, &mut audio, 2);
        let snap = rack.editor_snapshot(0).expect("snap after undo remove env");
        assert_eq!(snap.groups[0].mod_envelopes.len(), 3);
        assert_eq!(snap.mod_routes.len(), 2);
        assert_eq!(snap.mod_routes[0].source, "Envelope 2");
        assert_eq!(snap.mod_routes[0].target, "Pitch");
        assert_eq!(snap.mod_routes[1].source, "Envelope 3");
        assert_eq!(snap.mod_routes[1].target, "Pan");

        // 6. Removing slot 0 (Amp Env) is rejected cleanly without pushing undo.
        let deltas = snap.delta_count;
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::RemoveModEnvelope {
                    group: 0,
                    envelope: 0,
                },
            )
            .is_none()
        );
        assert_eq!(rack.editor_snapshot(0).expect("snap").delta_count, deltas);

        // 7. Non-AHDSR envelope (DBD) is reported read-only and rejects SetModEnvelope.
        let generation = rack.part_generation(0).expect("generation");
        rack.mutate_group_structural(0, generation, 0, |g| {
            g.envelopes.push(ir::Breakpoints {
                start: 1.0,
                points: vec![
                    ir::Breakpoint {
                        ms: 50.0,
                        level: 0.4,
                        curve: 0.0,
                    },
                    ir::Breakpoint {
                        ms: 200.0,
                        level: 0.0,
                        curve: 0.0,
                    },
                ],
                sustain: None,
                loop_from: None,
                stages: false,
            });
        });
        pump(&mut rack, &mut audio, 2);
        let snap = rack.editor_snapshot(0).expect("snap with DBD");
        let dbd_idx = snap.groups[0].mod_envelopes.len() - 1;
        assert!(!snap.groups[0].mod_envelopes[dbd_idx].editable_ahdsr);
        assert_eq!(snap.groups[0].mod_envelopes[dbd_idx].kind_label, "DBD");
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetModEnvelope {
                    group: 0,
                    envelope: dbd_idx,
                    attack_ms: 1.0,
                    hold_ms: 0.0,
                    decay_ms: 10.0,
                    sustain: 0.5,
                    release_ms: 20.0,
                },
            )
            .is_none()
        );
    }

    #[test]
    fn remove_lfo_remaps_routes_and_restores_losslessly_on_undo() {
        let (mut rack, mut audio) = build_rack_with_sine("remove_lfo_remap");
        pump(&mut rack, &mut audio, 2);

        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "LFO 2".into(),
                    target: "Volume".into(),
                    depth: 0.4
                }
            )
            .is_none()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddLfo {
                    group: 0,
                    wave: 1,
                    rate_hz: 2.0
                }
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "LFO 1".to_owned(),
                    target: "Volume".to_owned(),
                    depth: 0.4,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "LFO 2".to_owned(),
                    target: "Pitch".to_owned(),
                    depth: 0.6,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "Velocity".to_owned(),
                    target: "LFO 2 Rate".to_owned(),
                    depth: 0.3,
                },
            )
            .is_some()
        );

        // Removing LFO 1 drops LFO 1 -> Volume and shifts LFO 2 routes down to LFO 1.
        assert!(
            rack.apply_editor_op(0, 0, EditOp::RemoveLfo { group: 0, lfo: 0 })
                .is_some()
        );
        pump(&mut rack, &mut audio, 2);
        let snap = rack.editor_snapshot(0).expect("snap after remove lfo 1");
        assert_eq!(snap.groups[0].lfos.len(), 1);
        assert_eq!(snap.mod_routes.len(), 2);
        assert_eq!(snap.mod_routes[0].source, "LFO 1");
        assert_eq!(snap.mod_routes[0].target, "Pitch");
        assert_eq!(snap.mod_routes[1].source, "Velocity");
        assert_eq!(snap.mod_routes[1].target, "LFO Rate");

        // Undo restores both LFOs and all 3 routes identically.
        assert!(rack.undo_edit(0).is_some());
        pump(&mut rack, &mut audio, 2);
        let snap = rack.editor_snapshot(0).expect("snap after undo remove lfo");
        assert_eq!(snap.groups[0].lfos.len(), 2);
        assert_eq!(snap.mod_routes.len(), 3);
        assert_eq!(snap.mod_routes[0].source, "LFO 1");
        assert_eq!(snap.mod_routes[1].source, "LFO 2");
        assert_eq!(snap.mod_routes[2].target, "LFO 2 Rate");
        assert!(rack.redo_edit(0).is_some());
        pump(&mut rack, &mut audio, 2);
        let snap_redo = rack.editor_snapshot(0).expect("snap after redo remove lfo");
        assert_eq!(snap_redo.groups[0].lfos.len(), 1);
        assert_eq!(snap_redo.mod_routes.len(), 2);
        assert_eq!(snap_redo.mod_routes[0].source, "LFO 1");
    }

    #[test]
    fn set_mod_route_and_amp_env_seeding_update_engine_and_undo_cleanly() {
        let (mut rack, mut audio) = build_rack_with_sine("set_mod_route_and_amp_env");
        pump(&mut rack, &mut audio, 2);

        // Adding an Amp Env route seeds g.envelopes[0] so the engine actually evaluates it!
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddModRoute {
                    group: 0,
                    source: "Amp Env".to_owned(),
                    target: "Pitch".to_owned(),
                    depth: 0.5,
                },
            )
            .is_some()
        );
        {
            let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
            assert_eq!(plan.groups[0].envelopes.len(), 1);
        }

        // Re-targeting in place via SetModRoute preserves depth and updates target & law.
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::SetModRoute {
                    group: 0,
                    route: 0,
                    source: "Velocity".to_owned(),
                    target: "Volume".to_owned(),
                },
            )
            .is_some()
        );
        pump(&mut rack, &mut audio, 2);
        let snap = rack.editor_snapshot(0).expect("snap after SetModRoute");
        assert_eq!(snap.mod_routes[0].source, "Velocity");
        assert_eq!(snap.mod_routes[0].target, "Volume");
        assert!((snap.mod_routes[0].depth - 0.5).abs() < 1e-6);

        // Undo SetModRoute restores Amp Env -> Pitch; second Undo removes route AND seeded env0.
        assert!(rack.undo_edit(0).is_some());
        pump(&mut rack, &mut audio, 2);
        let snap = rack
            .editor_snapshot(0)
            .expect("snap after undo SetModRoute");
        assert_eq!(snap.mod_routes[0].source, "Amp Env");
        assert_eq!(snap.mod_routes[0].target, "Pitch");

        assert!(rack.undo_edit(0).is_some());
        pump(&mut rack, &mut audio, 2);
        let plan = rack.parts[0].as_ref().unwrap().plan.as_ref().unwrap();
        assert!(plan.groups[0].mods.is_empty());
        assert!(plan.groups[0].envelopes.is_empty());
    }

    #[test]
    fn remove_macro_reindexes_and_restores_on_undo() {
        let (mut rack, mut audio) = build_rack_with_sine("remove_macro");
        pump(&mut rack, &mut audio, 2);

        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddMacro {
                    name: "Cutoff".to_owned(),
                    default_value: 0.4,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(
                0,
                0,
                EditOp::AddMacro {
                    name: "Drive".to_owned(),
                    default_value: 0.7,
                },
            )
            .is_some()
        );
        assert!(
            rack.apply_editor_op(0, 0, EditOp::RemoveMacro { macro_index: 0 })
                .is_some()
        );
        let snap = rack.editor_snapshot(0).expect("snap after remove macro");
        assert_eq!(snap.macros.len(), 1);
        assert_eq!(snap.macros[0].index, 0);
        assert_eq!(snap.macros[0].name, "Drive");

        assert!(rack.undo_edit(0).is_some());
        let snap = rack
            .editor_snapshot(0)
            .expect("snap after undo remove macro");
        assert_eq!(snap.macros.len(), 2);
        assert_eq!(snap.macros[0].name, "Cutoff");
        assert_eq!(snap.macros[1].name, "Drive");
    }

    fn imported_script(source: &str, dialect: ir::Dialect, slot: usize) -> ir::Script {
        ir::Script {
            slot,
            dialect,
            source: source.into(),
            name: format!("Script {slot}"),
            midi_channel: Some(3),
            data: Vec::new(),
            saved: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
        }
    }

    fn compile_slot(rack: &mut Rack, slot: u8, lang: &str, source: &str) {
        for op in [
            EditOp::SetScriptLanguage {
                slot,
                language: lang.into(),
            },
            EditOp::SetScriptSource {
                slot,
                source: source.into(),
            },
            EditOp::RecompileScript { slot },
        ] {
            rack.apply_editor_op(0, 0, op).unwrap();
        }
        let diags = &rack.part(0).unwrap().editor_state.script_diagnostics[usize::from(slot)];
        assert!(diags.is_empty(), "{diags:?}");
    }

    #[cfg(feature = "compat")]
    #[test]
    fn script_in_place_swap_retains_group_capture_until_the_next_tick() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        rack.create_empty_instrument(0, "Groups").unwrap();
        compile_slot(
            &mut rack,
            0,
            "KSP",
            "on note\nignore_event($EVENT_ID)\nend on",
        );
        pump(&mut rack, &mut audio, 8);
        let state = &rack.part(0).unwrap().script;
        let generation = state.generation;
        let previous = std::ptr::from_ref(state.latest.as_deref().unwrap());
        compile_slot(
            &mut rack,
            0,
            "KSP",
            "on note\nignore_event($EVENT_ID)\nend on\n",
        );
        let state = &rack.part(0).unwrap().script;
        assert_eq!(generation, state.generation);
        assert_eq!(
            previous,
            std::ptr::from_ref(state.latest.as_deref().unwrap())
        );
    }

    #[test]
    fn script_same_layout_lua_swap_refreshes_initialized_state() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        rack.create_empty_instrument(0, "Same layout").unwrap();
        for value in [3, 7] {
            let source = format!(
                "local a = Knob('Amount', 0, 0, 10)\nfunction onLoadIntoSlot(n) a.value = {value} end"
            );
            compile_slot(&mut rack, 0, "Luau", &source);
            let expected = [format!("Amount={value}")];
            assert_eq!(rack.saved_scripts(0)[0], expected);
            pump(&mut rack, &mut audio, 8);
            assert_eq!(rack.saved_scripts(0)[0], expected);
        }
    }

    #[test]
    fn script_sibling_reinstall_preserves_custom_lua_state_and_ignores_drafts() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        rack.create_empty_instrument(0, "Custom").unwrap();
        compile_slot(
            &mut rack,
            0,
            "Luau",
            r#"
            local count = 0
            function onSave() return {count = count} end
            function onLoad(data) count = data.count end
            function onNote(e) count = count + 7 postEvent(e) end
        "#,
        );
        pump(&mut rack, &mut audio, 5);
        rack.play(note_on(60));
        pump(&mut rack, &mut audio, 12);
        let before = rack.saved_scripts(0)[0].clone();
        assert!(
            before
                .iter()
                .any(|v| v.starts_with("__state=") && v.contains('7')),
            "{before:?}"
        );
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetScriptSource {
                slot: 0,
                source: "function broken(".into(),
            },
        )
        .unwrap();
        compile_slot(&mut rack, 1, "Luau", "local b = Knob('B', 3, 0, 10)");
        assert_eq!(rack.saved_scripts(0)[0], before);
        pump(&mut rack, &mut audio, 10);
        assert_eq!(rack.saved_scripts(0)[0], before);
        rack.undo_edit(0).unwrap();
        pump(&mut rack, &mut audio, 10);
        assert_eq!(rack.saved_scripts(0)[0], before);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn script_final_lua_values_survive_project_replay_of_previous_ksp() {
        let make = || Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let (mut rack, mut audio) = make();
        rack.create_empty_instrument(0, "Switched").unwrap();
        compile_slot(
            &mut rack,
            0,
            "KSP",
            "on init\ndeclare $old\nmake_persistent($old)\nend on",
        );
        compile_slot(&mut rack, 0, "Luau", "local x = Knob('Amount', 2, 0, 10)");
        pump(&mut rack, &mut audio, 8);
        rack.control(0, 0, None, 6., Default::default());
        pump(&mut rack, &mut audio, 8);
        let saved = crate::state::Saved::parse(&rack.save().write()).unwrap();
        assert_eq!(saved.parts[0].scripts[0], ["Amount=6"]);
        let (mut second, mut audio) = make();
        assert!(second.restore(&saved).is_empty());
        assert_eq!(second.saved_scripts(0)[0], ["Amount=6"]);
        pump(&mut second, &mut audio, 8);
        assert_eq!(second.saved_scripts(0)[0], ["Amount=6"]);

        rack.apply_editor_op(
            0,
            0,
            EditOp::SetScriptSource {
                slot: 0,
                source: "function broken(".into(),
            },
        )
        .unwrap();
        rack.apply_editor_op(0, 0, EditOp::RecompileScript { slot: 0 })
            .unwrap();
        let saved = crate::state::Saved::parse(&rack.save().write()).unwrap();
        let (mut third, mut audio) = make();
        assert!(third.restore(&saved).is_empty());
        pump(&mut third, &mut audio, 8);
        assert_eq!(third.saved_scripts(0)[0], ["Amount=6"]);
        assert!(!third.part(0).unwrap().editor_state.script_diagnostics[0].is_empty());
    }

    #[test]
    fn script_view_and_authored_values_follow_the_live_program() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        rack.create_empty_instrument(0, "Live controls").unwrap();
        compile_slot(
            &mut rack,
            0,
            "Luau",
            r#"
            local amount = Knob("Amount", 2, 0, 10)
            function onNote(e) amount.value = 8 postEvent(e) end
        "#,
        );
        pump(&mut rack, &mut audio, 5);
        let widget = |r: &Rack| {
            r.part(0).unwrap().view.as_ref().unwrap().tree().widgets[0]
                .name
                .clone()
        };
        assert_eq!(widget(&rack), "Amount");
        assert!(rack.part_script_statuses(0)[0].compiled);
        rack.play(note_on(60));
        pump(&mut rack, &mut audio, 12);
        let value = |r: &Rack| {
            assert!(
                r.saved_scripts(0)[0].iter().any(|s| s == "Amount=8"),
                "{:?}",
                r.saved_scripts(0)
            )
        };
        value(&rack);
        compile_slot(&mut rack, 1, "Luau", "function onNote(e) postEvent(e) end");
        assert!(
            rack.save().parts[0].scripts[0]
                .iter()
                .any(|s| s == "Amount=8")
        );
        pump(&mut rack, &mut audio, 12);
        value(&rack);
        compile_slot(&mut rack, 0, "Luau", "local b = Knob('Second', 0, 0, 10)");
        assert_eq!(widget(&rack), "Second");
        rack.control(0, 0, None, 6., Default::default());
        // Leave a real Second=6 reply in the ring. Undo must not decode
        // it as Amount=6 against the incoming bindings.
        rack.parts[0].as_mut().unwrap().script.mark_dirty();
        let sent = rack.captures_sent();
        rack.tick();
        assert_eq!(rack.captures_sent(), sent + 1);
        audio.process(BLOCK, &[]);
        rack.undo_edit(0).unwrap();
        value(&rack);
        assert_eq!(widget(&rack), "Amount");
        pump(&mut rack, &mut audio, 8);
        value(&rack);
        rack.redo_edit(0).unwrap();
        assert_eq!(widget(&rack), "Second");
        rack.toggle_ab(0).unwrap();
        assert!(rack.part(0).unwrap().view.is_none());
        rack.toggle_ab(0).unwrap();
        assert_eq!(widget(&rack), "Second");
    }

    #[cfg(feature = "compat")]
    #[test]
    fn script_new_ksp_inherits_instrument_scope_after_a_player_or_lua() {
        for dialect in [ir::Dialect::Ksp, ir::Dialect::Lua] {
            let (mut rack, mut audio) =
                Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
            let mut pre = imported_script(
                if dialect == ir::Dialect::Lua {
                    "-- helper"
                } else {
                    "on init\nSET_CONDITION(PLAYER)\nend on"
                },
                dialect,
                0,
            );
            pre.player = true;
            let mut base = imported_script(
                "on init\nSET_CONDITION(PRESENT)\nSET_CONDITION(NO_SYS_SCRIPT_PEDAL)\nend on",
                ir::Dialect::Ksp,
                2,
            );
            base.container = None;
            rack.load_ir(
                0,
                ir::Instrument {
                    scripts: vec![pre, base],
                    ..ir::Instrument::DEFAULT
                },
                None,
            )
            .unwrap();
            pump(&mut rack, &mut audio, 3);
            compile_slot(
                &mut rack,
                2,
                "KSP",
                "on init\nUSE_CODE_IF(PRESENT)\nmake_perfview\ndeclare ui_knob $active (0,100,1)\nEND_USE_CODE\nUSE_CODE_IF(PLAYER)\ndeclare $bad := (\nEND_USE_CODE\nend on",
            );
            let p = rack.part(0).unwrap();
            assert_eq!(
                p.plan.as_ref().unwrap().sustain_pedal,
                kontra_engine::SustainPedal::ToScripts
            );
            assert!(
                p.view
                    .as_ref()
                    .unwrap()
                    .tree()
                    .widgets
                    .iter()
                    .any(|w| w.name == "$active")
            );
            compile_slot(
                &mut rack,
                2,
                "KSP",
                "on init\nmake_perfview\ndeclare ui_knob $renamed (0,100,1)\nend on",
            );
            assert!(
                rack.part(0)
                    .unwrap()
                    .view
                    .as_ref()
                    .unwrap()
                    .tree()
                    .widgets
                    .iter()
                    .any(|w| w.name == "$renamed")
            );
            rack.undo_edit(0).unwrap();
            assert!(
                rack.part(0)
                    .unwrap()
                    .view
                    .as_ref()
                    .unwrap()
                    .tree()
                    .widgets
                    .iter()
                    .any(|w| w.name == "$active")
            );
        }
    }

    #[cfg(feature = "compat")]
    #[test]
    fn script_repaired_native_player_rebinds_sibling_controls() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let mut table = imported_script(
            "on init\ndeclare ui_table %Palette[2](2,2,25)\n%Palette[1] := 13\nexpose_controls\nend on",
            ir::Dialect::Ksp,
            0,
        );
        table.player = true;
        let mut page = imported_script("on init\ndeclare (\nend on", ir::Dialect::Ksp, 1);
        page.player = true;
        page.data = vec![
            ("native_ui.entry".into(), b"main".to_vec()),
            (
                "native_ui/main.nui".into(),
                br#"
                local ui = require "native_ui"
                local host = require "kontakt"
                return function()
                    local tbl = host.connect_parameter("Palette")
                    return @ui.Text { text = tostring(tbl:value(1)) }
                end
            "#
                .to_vec(),
            ),
        ];
        rack.load_ir(
            0,
            ir::Instrument {
                scripts: vec![table, page],
                ..ir::Instrument::DEFAULT
            },
            None,
        )
        .unwrap();
        pump(&mut rack, &mut audio, 3);
        assert!(!rack.part(0).unwrap().script.statuses[1].compiled);
        compile_slot(
            &mut rack,
            1,
            "KSP",
            "on init\nmake_perfview\nload_native_ui(\"main\")\nend on",
        );
        pump(&mut rack, &mut audio, 6);
        let part = rack.part(0).unwrap();
        assert!(part.faces[1].as_ref().unwrap().player);
        assert!(
            part.view
                .as_ref()
                .unwrap()
                .tree()
                .widgets
                .iter()
                .any(|w| w.text == "13")
        );
    }

    #[test]
    fn script_repair_retains_the_failed_source_modules_and_sparse_identity() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let mut broken = imported_script("function broken(", ir::Dialect::Lua, 1);
        broken
            .data
            .push(("expected.lua".into(), b"return 7".to_vec()));
        broken.saved.push("Amount=7".into());
        let good = imported_script("function onNote(e) postEvent(e) end", ir::Dialect::Lua, 3);
        rack.load_ir(
            0,
            ir::Instrument {
                scripts: vec![broken, good],
                ..ir::Instrument::DEFAULT
            },
            None,
        )
        .unwrap();
        pump(&mut rack, &mut audio, 3);
        let check_failure = |rack: &Rack| {
            let snap = rack.editor_snapshot(0).unwrap();
            assert_eq!(snap.scripts[1].source, "function broken(");
            assert!(!snap.scripts[1].diagnostics.is_empty());
            assert!(!rack.part_script_statuses(0)[0].compiled);
            assert_eq!(
                rack.part(0).unwrap().plan.as_ref().unwrap().scripts.len(),
                1
            );
        };
        check_failure(&rack);
        // Project files written before failed imports became editable use
        // dense VM indices. Their slot zero must still address the good slot.
        let mut legacy =
            crate::state::SavedPart::new(0, "Legacy.kontra".into(), rack.part(0).unwrap().mix);
        let active = "function onNote(e) e.note = e.note + 2 postEvent(e) end";
        legacy.editor_ops = vec![
            EditOp::SetScriptSource {
                slot: 0,
                source: active.into(),
            },
            EditOp::RecompileScript { slot: 0 },
        ];
        let decoded =
            crate::state::Saved::parse(&crate::state::Saved::new(vec![legacy]).write()).unwrap();
        rack.restored(&decoded.parts[0]);
        pump(&mut rack, &mut audio, 3);
        check_failure(&rack);
        assert_eq!(rack.editor_snapshot(0).unwrap().scripts[0].source, active);

        let first = rack.part(0).unwrap().plan.as_ref().unwrap().scripts[0]
            .executable
            .clone();
        let source = r#"
            local expected = require("expected")
            local amount = Knob("Amount", 0, 0, 10)
            function onLoadIntoSlot(n) enable_rpn_as_cc(amount.value == expected) end
        "#;
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetScriptSource {
                slot: 1,
                source: source.into(),
            },
        )
        .unwrap();
        rack.apply_editor_op(0, 0, EditOp::RecompileScript { slot: 1 })
            .unwrap();
        pump(&mut rack, &mut audio, 6);
        let p = rack.part(0).unwrap();
        let plan = p.plan.as_ref().unwrap();
        assert_eq!(
            plan.scripts.len(),
            2,
            "{:?}",
            p.editor_state.script_diagnostics
        );
        // Preserve legacy callback order. Repairs append after the VM that
        // already handled notes, even when their source slot came first.
        assert!(first.ptr_eq(&plan.scripts[0].executable));
        assert!(
            rack.lua_runtime[0]
                .slot_channel(plan, 1)
                .unwrap()
                .0
                .midi_flags()
                .rpn_as_cc
        );
        assert_eq!(p.script.vars[1].script, 0);
        assert_eq!(p.script.vars[0].script, 1);
        assert_eq!(p.script.statuses[0].slot, 1);
        assert!(p.script.statuses[0].compiled);
        assert!(p.editor_state.script_diagnostics[1].is_empty());
        rack.undo_edit(0).unwrap();
        rack.undo_edit(0).unwrap();
        pump(&mut rack, &mut audio, 3);
        check_failure(&rack);
    }

    #[test]
    fn script_authored_sparse_values_survive_project_save_and_replay() {
        let make = || Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let (mut rack, mut audio) = make();
        rack.create_empty_instrument(0, "Authored").unwrap();
        let source = r#"
            local amount = Knob("Amount", 2, 0, 10)
            function onLoadIntoSlot(n)
                enable_rpn_as_cc(amount.value == 8)
                amount.value = 8
            end
        "#;
        for op in [
            EditOp::SetScriptLanguage {
                slot: 2,
                language: "Luau".into(),
            },
            EditOp::SetScriptSource {
                slot: 2,
                source: source.into(),
            },
            EditOp::RecompileScript { slot: 2 },
        ] {
            rack.apply_editor_op(0, 0, op).unwrap();
        }
        assert_eq!(rack.save().parts[0].scripts[2], ["Amount=8"]);
        pump(&mut rack, &mut audio, 12);
        let saved = crate::state::Saved::parse(&rack.save().write()).unwrap();
        assert_eq!(saved.parts[0].scripts.len(), 3);
        assert!(saved.parts[0].scripts[..2].iter().all(Vec::is_empty));
        assert!(
            saved.parts[0].scripts[2].iter().any(|s| s == "Amount=8"),
            "{:?}",
            saved.parts[0].scripts
        );
        let (mut second, mut second_audio) = make();
        assert!(second.restore(&saved).is_empty());
        pump(&mut second, &mut second_audio, 12);
        let plan = second.part(0).unwrap().plan.as_deref().unwrap();
        assert!(
            second.lua_runtime[0]
                .slot_channel(plan, 2)
                .unwrap()
                .0
                .midi_flags()
                .rpn_as_cc
        );
    }

    #[cfg(feature = "compat")]
    #[test]
    fn script_dialect_switch_does_not_feed_foreign_entries_to_a_lua_widget() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let mut first = imported_script("on init\nend on", ir::Dialect::Ksp, 0);
        first.saved.push("Amount=9".into());
        rack.load_ir(
            0,
            ir::Instrument {
                scripts: vec![first],
                ..ir::Instrument::DEFAULT
            },
            None,
        )
        .unwrap();
        pump(&mut rack, &mut audio, 3);
        compile_slot(&mut rack, 0, "Luau", "local x = Knob('Amount', 2, 0, 10)");
        pump(&mut rack, &mut audio, 8);
        assert_eq!(rack.saved_scripts(0)[0], ["Amount=2"]);
        rack.control(0, 0, None, 6., Default::default());
        pump(&mut rack, &mut audio, 8);
        compile_slot(&mut rack, 0, "Luau", "local x = Knob('Amount', 3, 0, 10)");
        pump(&mut rack, &mut audio, 8);
        assert_eq!(rack.saved_scripts(0)[0], ["Amount=6"]);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn script_condition_recompile_is_transactional_and_uses_committed_sibling_sources() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let first = imported_script("on init\nend on", ir::Dialect::Ksp, 0);
        let second = imported_script(
            "on init\nUSE_CODE_IF(LEVEL)\ndeclare ui_knob $level (0,100,1)\nmake_persistent($level)\nSET_CONDITION(NO_SYS_SCRIPT_PEDAL)\nEND_USE_CODE\nUSE_CODE_IF(BAD)\ndeclare $bad := (\nEND_USE_CODE\nend on",
            ir::Dialect::Ksp,
            5,
        );
        rack.load_ir(
            0,
            ir::Instrument {
                scripts: vec![first, second],
                ..ir::Instrument::DEFAULT
            },
            None,
        )
        .unwrap();
        pump(&mut rack, &mut audio, 3);
        let before = rack.part(0).unwrap().plan.as_ref().unwrap().clone();
        assert_eq!(before.scripts.len(), 2);
        rack.apply_editor_op(
            0,
            0,
            EditOp::SetScriptSource {
                slot: 1,
                source: "invalid draft".into(),
            },
        )
        .unwrap();
        let compile = |rack: &mut Rack, condition: &str| {
            let source = format!("on init\nSET_CONDITION({condition})\nend on");
            rack.apply_editor_op(0, 0, EditOp::SetScriptSource { slot: 0, source })
                .unwrap();
            rack.apply_editor_op(0, 0, EditOp::RecompileScript { slot: 0 })
                .unwrap();
        };
        compile(&mut rack, "LEVEL");
        pump(&mut rack, &mut audio, 3);
        let p = rack.part(0).unwrap();
        let after = p.plan.as_ref().unwrap().clone();
        assert_eq!(after.sustain_pedal, kontra_engine::SustainPedal::ToScripts);
        assert_eq!(p.script.vars[1].vars[0].name.as_ref(), "$level");
        assert_eq!(p.editor_state.script_sources[1], "invalid draft");
        assert!(
            !after.scripts[1]
                .executable
                .ptr_eq(&before.scripts[1].executable)
        );
        compile(&mut rack, "BAD");
        let p = rack.part(0).unwrap();
        assert!(
            p.editor_state.script_diagnostics[0][0]
                .1
                .contains("Dependent slot 6 (editor 2)")
        );
        assert!(Arc::ptr_eq(p.plan.as_ref().unwrap(), &after));
        for _ in 0..3 {
            rack.undo_edit(0).unwrap();
        }
        pump(&mut rack, &mut audio, 3);
        let p = rack.part(0).unwrap();
        let restored = p.plan.as_ref().unwrap();
        assert_eq!(restored.sustain_pedal, before.sustain_pedal);
        assert!(
            restored.scripts[1]
                .executable
                .ptr_eq(&before.scripts[1].executable)
        );
        assert!(p.script.vars[1].vars.is_empty());
        rack.redo_edit(0).unwrap();
        assert_eq!(
            rack.part(0).unwrap().plan.as_ref().unwrap().sustain_pedal,
            kontra_engine::SustainPedal::ToScripts
        );
    }

    #[test]
    fn script_recompile_uses_lua_module_saved_state_and_original_index_after_failure() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let wrong = imported_script("function broken(", ir::Dialect::Lua, 0);
        let mut lua = imported_script(
            r#"
            local want = require("expected")
            assert(want == 7)
            local amount = Knob("Amount", 0, 0, 10)
            function onLoadIntoSlot(n) enable_rpn_as_cc(amount.value == want) end
            function onProgramChange(e) end
        "#,
            ir::Dialect::Lua,
            3,
        );
        lua.saved.push("Amount=7".into());
        lua.data.push(("expected.lua".into(), b"return 7".to_vec()));
        lua.data
            .push(("__dir.lua".into(), br#"return "MySamples""#.to_vec()));
        rack.load_ir(
            0,
            ir::Instrument {
                scripts: vec![wrong, lua],
                ..ir::Instrument::DEFAULT
            },
            None,
        )
        .unwrap();
        pump(&mut rack, &mut audio, 3);
        let check = |rack: &Rack| {
            let p = rack.part(0).unwrap();
            let plan = p.plan.as_deref().unwrap();
            assert_eq!(plan.scripts.len(), 1, "{:?}", p.script.statuses);
            let successful = &plan.scripts[0];
            assert_eq!(successful.midi_channel, Some(3));
            assert_eq!(
                successful.callbacks.midi_in,
                Some(kontra_lua::Callbacks::MIDI_IN)
            );
            let (channel, dir) = rack.lua_runtime[0].slot_channel(plan, 0).unwrap();
            assert_eq!(dir, "MySamples");
            assert!(channel.midi_flags().rpn_as_cc, "saved widget not restored");
            assert!(p.editor_state.script_diagnostics[0].is_empty());
            successful.executable.clone()
        };
        let original = check(&rack);
        let state = &mut rack.parts[0].as_mut().unwrap().script;
        state.asked = true;
        state.latest = Some(crate::persist::Capture::new(
            0,
            state.generation,
            &state.vars,
        ));
        state.spare = Some(crate::persist::Capture::new(
            0,
            state.generation,
            &state.vars,
        ));
        state.ui_epoch_seen = u64::MAX;
        state.persist_epoch_seen = u64::MAX;
        assert!(
            rack.apply_editor_op(0, 0, EditOp::RecompileScript { slot: 0 })
                .is_some()
        );
        let state = &rack.part(0).unwrap().script;
        assert!(!state.asked);
        assert!(state.latest.is_none() && state.spare.is_none());
        assert_eq!((state.ui_epoch_seen, state.persist_epoch_seen), (0, 0));
        assert!(state.capture_needed);
        pump(&mut rack, &mut audio, 3);
        let replacement = check(&rack);
        assert!(!original.ptr_eq(&replacement));
        assert!(rack.undo_edit(0).is_some());
        pump(&mut rack, &mut audio, 3);
        assert!(original.ptr_eq(&check(&rack)));
    }

    #[cfg(feature = "compat")]
    #[test]
    fn script_recompile_keeps_ksp_previous_conditions_data_and_links() {
        let (mut rack, mut audio) =
            Rack::new(RATE, Store::new(StoreConfig::DEFAULT).unwrap(), BLOCK);
        let first = imported_script(
            "on init\nSET_CONDITION(HAS_LEVEL)\nend on",
            ir::Dialect::Ksp,
            0,
        );
        let mut second = imported_script(
            "on init
            USE_CODE_IF(HAS_LEVEL)
            declare ui_knob $level (0, 100, 1)
            make_persistent($level)
            END_USE_CODE
            declare %steps[2]
            end on",
            ir::Dialect::Ksp,
            1,
        );
        second.saved.push("$level 42".into());
        second
            .data
            .push(("steps".into(), b"%steps\n19\n23\n".to_vec()));
        second.links.push(ir::CcLink {
            cc: 11,
            control: ir::Linked::Knob(0),
            from: 0.,
            to: 1.,
        });
        rack.load_ir(
            0,
            ir::Instrument {
                scripts: vec![first, second],
                library_path: Some("TestLibrary".into()),
                ..ir::Instrument::DEFAULT
            },
            None,
        )
        .unwrap();
        pump(&mut rack, &mut audio, 3);
        let check = |rack: &Rack| {
            let p = rack.part(0).unwrap();
            let plan = p.plan.as_deref().unwrap();
            assert_eq!(plan.scripts.len(), 2, "{:?}", p.script.statuses);
            let s = &plan.scripts[1];
            assert_eq!(s.links[0].cc, 11);
            assert_eq!(s.midi_channel, Some(3));
            assert_eq!(s.data[0].1, [19, 23]);
            assert!(s.restore.iter().any(|(_, n)| *n == 42));
            assert!(s.library_folder.is_some());
            assert!(s.files.is_some());
            assert!(p.editor_state.script_diagnostics[1].is_empty());
            s.executable.clone()
        };
        let original = check(&rack);
        assert!(
            rack.apply_editor_op(0, 0, EditOp::RecompileScript { slot: 1 })
                .is_some()
        );
        pump(&mut rack, &mut audio, 3);
        assert!(!original.ptr_eq(&check(&rack)));
        let p = rack.part(0).unwrap();
        let ksp = p.editor_state.script_sources[1].clone();
        let vars = p.script.vars[1].clone();
        let symbols = p.script.symbols[1].clone();
        let files = p.plan.as_ref().unwrap().scripts[1].files.clone().unwrap();
        let compile = |rack: &mut Rack, language: &str, source: &str| {
            for op in [
                EditOp::SetScriptLanguage {
                    slot: 1,
                    language: language.into(),
                },
                EditOp::SetScriptSource {
                    slot: 1,
                    source: source.into(),
                },
                EditOp::RecompileScript { slot: 1 },
            ] {
                assert!(rack.apply_editor_op(0, 0, op).is_some());
            }
        };
        compile(&mut rack, "Luau", "local volume = Knob('volume', 0, 0, 1)");
        pump(&mut rack, &mut audio, 3);
        let luau = rack.part(0).unwrap();
        assert!(luau.plan.as_ref().unwrap().scripts[1].is_foreign());
        assert_eq!(luau.script.vars[1].widgets[0].0.as_ref(), "volume");
        assert!(luau.script.symbols[1].is_empty());
        compile(&mut rack, "KSP", &ksp);
        pump(&mut rack, &mut audio, 3);
        check(&rack);
        let restored = rack.part(0).unwrap();
        assert!(Arc::ptr_eq(
            &files,
            restored.plan.as_ref().unwrap().scripts[1]
                .files
                .as_ref()
                .unwrap()
        ));
        assert_eq!(restored.script.vars[1], vars);
        assert_eq!(restored.script.symbols[1], symbols);
        assert!(rack.undo_edit(0).is_some());
        let previous = rack.part(0).unwrap();
        assert!(previous.plan.as_ref().unwrap().scripts[1].is_foreign());
        assert_eq!(previous.script.vars[1].widgets[0].0.as_ref(), "volume");
        assert!(previous.script.symbols[1].is_empty());
    }

    #[test]
    fn script_executable_shared_across_initial_load_recompile_and_undo() {
        let (mut rack, mut audio) = build_rack_with_sine("exec_share_undo");
        pump(&mut rack, &mut audio, 2);

        let compile =
            |rack: &mut Rack, audio: &mut RackAudio, slot: u8, language: &str, source: &str| {
                for op in [
                    EditOp::SetScriptLanguage {
                        slot,
                        language: language.into(),
                    },
                    EditOp::SetScriptSource {
                        slot,
                        source: source.into(),
                    },
                    EditOp::RecompileScript { slot },
                ] {
                    assert!(rack.apply_editor_op(0, 0, op).is_some());
                }
                pump(rack, audio, 3);
            };
        let current = |rack: &Rack| {
            let part = rack.parts[0].as_ref().unwrap();
            assert!(part.editor_state.script_diagnostics[0].is_empty());
            part.plan.as_ref().unwrap().scripts[0].executable.clone()
        };
        let channel_at = |rack: &Rack, slot| {
            let plan = rack.parts[0].as_ref().unwrap().plan.as_deref().unwrap();
            rack.lua_runtime[0]
                .slot_channel(plan, slot)
                .map(|(channel, _)| Arc::clone(channel))
        };
        let pass = "function onLoadIntoSlot(n) enable_rpn_as_cc(n == 1) end
                    function onNote(e) postEvent(e) end";
        compile(&mut rack, &mut audio, 2, "Luau", pass);
        let gap = channel_at(&rack, 2).unwrap();
        assert!(rack.undo_edit(0).is_some());
        pump(&mut rack, &mut audio, 3);
        assert!(!gap.is_connected());
        assert!(
            rack.parts[0]
                .as_ref()
                .unwrap()
                .plan
                .as_ref()
                .unwrap()
                .scripts
                .is_empty()
        );
        compile(&mut rack, &mut audio, 2, "Luau", pass);
        let later = channel_at(&rack, 2).unwrap();
        assert!(later.midi_flags().rpn_as_cc);
        later.set_midi_flags(kontra_lua::MidiFlags::default());
        compile(&mut rack, &mut audio, 0, "Luau", pass);
        assert!(
            later.midi_flags().rpn_as_cc,
            "rebuilt sibling must see the slot"
        );
        let first = current(&rack);
        assert!(first.is_foreign());
        let original = channel_at(&rack, 0).unwrap();
        assert!(original.is_connected());
        assert_eq!(original.sample_rate(), rack.rate);
        let names = rack.part(0).unwrap().editor_state.script_names.clone();
        assert_eq!(names.len(), 3);
        assert_eq!(rack.toggle_ab_live(0), Some(true));
        pump(&mut rack, &mut audio, 3);
        assert!(!original.is_connected() && !later.is_connected());
        assert!(rack.part(0).unwrap().editor_state.script_names.is_empty());
        later.set_midi_flags(kontra_lua::MidiFlags::default());
        assert_eq!(rack.toggle_ab_live(0), Some(false));
        pump(&mut rack, &mut audio, 3);
        assert!(original.is_connected() && later.is_connected());
        assert_eq!(rack.part(0).unwrap().editor_state.script_names, names);
        assert!(
            later.midi_flags().rpn_as_cc,
            "A/B must notify all restored slots"
        );
        assert!(current(&rack).ptr_eq(&first));
        let alternatives = [
            (
                "Luau",
                "function onInit() x = 12 end function onNote(e) playNote(e.note + x) end",
            ),
            ("Luau", "function onNote(e) playNote(e.note + 12) end"),
            #[cfg(feature = "compat")]
            ("KSP", "on init\nend on\n"),
        ];
        for (language, source) in alternatives {
            compile(&mut rack, &mut audio, 0, language, source);
            let next = current(&rack);
            assert_eq!(next.is_foreign(), language == "Luau");
            assert!(!next.ptr_eq(&first));
            assert!(!original.is_connected());
            assert!(later.is_connected());
            assert!(Arc::ptr_eq(&channel_at(&rack, 2).unwrap(), &later));
            assert!(rack.undo_edit(0).is_some());
            pump(&mut rack, &mut audio, 3);
            assert!(current(&rack).ptr_eq(&first));
            assert!(original.is_connected());
            assert!(Arc::ptr_eq(&channel_at(&rack, 0).unwrap(), &original));
        }
    }
}
