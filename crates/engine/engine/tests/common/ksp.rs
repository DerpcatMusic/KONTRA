//! Shared KSP compilation and script-host helpers for `kontra-engine` tests.
#![allow(
    dead_code,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing
)]

use std::sync::Arc;

use kontra_engine::{
    Callbacks, Controls, Engine, EnginePar, EnginePars, Executable, Group, LookPars, ParLaw,
    ParRead, ParWrite, Plan, ScriptPlan, Zone, ir,
};
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE};
use kontra_stream::{Store, StoreConfig};
use kontra_vm::{Action, HostApi, HostCall, HostValue, Text};

use super::{RATE, tone_zone};

/// Compiles KSP source into a full [`ScriptPlan`], delegating `$ENGINE_PAR_*` symbol
/// mapping to `map_sym`.
pub fn compile_plan_with(
    src: &str,
    mut map_sym: impl FnMut(&str) -> Option<EnginePar>,
) -> ScriptPlan {
    let script = kontra_ksp::compile(src, &[]).expect("compile KSP");
    let entry = |kind| script.callback(kind, None);

    let mut cells = vec![None; script.variables.len()];
    let mut kinds: Vec<u8> = vec![0; script.variables.len()];
    let mut arrays = Vec::new();
    let mut names: Vec<Box<str>> = Vec::with_capacity(script.variables.len());
    for v in &script.variables {
        names.push(v.name.trim_start_matches(['$', '%', '@', '!']).into());
        match v.cells {
            Cells::Int { base, len } if len > 1 => {
                arrays.push((base, false, v.name.trim_start_matches('%').into()));
            }
            Cells::Text { base, len } if len > 1 => {
                arrays.push((base, true, v.name.trim_start_matches('!').into()));
            }
            _ => {}
        }
    }
    for c in &script.controls {
        let base = match script.variables.get(c.variable as usize).map(|v| v.cells) {
            Some(Cells::Int { base, .. } | Cells::Real { base, .. }) => Some(base),
            _ => None,
        };
        if let Some(slot) = cells.get_mut(c.variable as usize) {
            *slot = base;
        }
        if let Some(k) = kinds.get_mut(c.variable as usize) {
            *k = 1;
        }
    }

    let sym_id = |name: &str| {
        script
            .symbols
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name))
            .map(|i| SYMBOL_BASE + i as i32)
    };
    let sym_or = |name: &str, fallback: i32| sym_id(name).unwrap_or(fallback);

    let value_par = sym_id("$CONTROL_PAR_VALUE").unwrap_or(0);
    let num_items_par = sym_id("$CONTROL_PAR_NUM_ITEMS").unwrap_or(0);
    let mut named = Vec::new();
    if let Some(id) = sym_id("$CONTROL_PAR_IDENTIFIER") {
        named.push((id, 0u8));
    }
    let mut laws = Vec::new();
    if let Some(id) = sym_id("$CONTROL_PAR_NONE") {
        laws.push(ParLaw {
            par: id,
            kind: 0,
            unset: 0,
            write: ParWrite::Keep,
            read: ParRead::Unset,
        });
    }
    let look = LookPars {
        meter: sym_or("$CONTROL_PAR_METER_TYPE", -1001),
        meter_group: sym_or("$CONTROL_PAR_METER_GROUP", -1002),
        meter_generic: sym_or("$CONTROL_PAR_METER_GENERIC", -1003),
        wf_zone: sym_or("$CONTROL_PAR_WF_ZONE", -1004),
        wf_flags: sym_or("$CONTROL_PAR_WF_FLAGS", -1005),
        ..LookPars::default()
    };

    let by_id: Box<[Option<EnginePar>]> = script.symbols.iter().map(|s| map_sym(s)).collect();

    ScriptPlan {
        executable: Executable::bytecode(script.program.clone()),
        callbacks: Callbacks {
            init: entry(CallbackKind::Init),
            note: entry(CallbackKind::Note),
            release: entry(CallbackKind::Release),
            controller: entry(CallbackKind::Controller),
            rpn: entry(CallbackKind::Rpn),
            nrpn: entry(CallbackKind::Nrpn),
            poly_at: entry(CallbackKind::PolyAt),
            note_controller: entry(CallbackKind::NoteController),
            midi_in: entry(CallbackKind::MidiIn),
            persistence_changed: entry(CallbackKind::PersistenceChanged),
            listener: entry(CallbackKind::Listener),
            pgs_changed: entry(CallbackKind::PgsChanged),
            ui_controls: entry(CallbackKind::UiControls),
            ui_update: entry(CallbackKind::UiUpdate),
            async_complete: entry(CallbackKind::AsyncComplete),
            ui_control: (0u32..)
                .zip(&script.controls)
                .map(|(n, c)| {
                    (
                        FIRST_UI_ID + c.variable as i32,
                        script.callback(CallbackKind::UiControl, Some(n)),
                    )
                })
                .collect(),
            widget: None,
        },
        coroutines: 64,
        hears_own_releases: true,
        held_release_ends_children: true,
        controls: Controls {
            first: FIRST_UI_ID,
            value_par,
            num_items_par,
            cells,
            kinds,
            laws,
            names,
            named,
            look,
            ..Controls::default()
        },
        module_pars: EnginePars {
            first: SYMBOL_BASE,
            by_id,
            readouts: vec![None; script.symbols.len()].into(),
            owners: vec![None; script.symbols.len()].into(),
            accepts: vec![None; script.symbols.len()].into(),
        },
        view: None,
        links: vec![],
        reverb_laws: ir::ReverbControls::from_fn(|_| ir::Law::Linear { lo: 0.0, hi: 1.0 }),
        reverb_networks: vec![],
        lfo_units: vec![],
        warp_modes: vec![],
        mod_kinds: vec![],
        knobs: vec![],
        files: None,
        arrays,
        data: vec![],
        text_data: vec![],
        source_folder: Some(Text::from_str_cut("/lib/patch").0),
        library_folder: Some(Text::from_str_cut("/lib/matari").0),
        rc_folder: None,
        factory_folder: Some(Text::from_str_cut("/factory").0),
        restore: vec![],
        restore_texts: vec![],
        midi_channel: None,
    }
}

/// Default KSP test compiler mapping standard Kontakt 8 `$ENGINE_PAR_*` symbols.
pub fn compile_plan(src: &str) -> ScriptPlan {
    compile_plan_with(src, |sym| {
        use ir::{SourcePar as SP, StartCriteriaPar as SC};
        match sym.to_ascii_uppercase().as_str() {
            "$ENGINE_PAR_VOLUME" => Some(EnginePar::Volume),
            "$ENGINE_PAR_PAN" => Some(EnginePar::Pan),
            "$ENGINE_PAR_INTMOD_FREQUENCY" => Some(EnginePar::Knob(0)),
            "$ENGINE_PAR_SOURCE_MODE" => Some(EnginePar::Source(SP::Mode)),
            "$ENGINE_PAR_HQI_MODE" => Some(EnginePar::Source(SP::HqiMode)),
            "$ENGINE_PAR_FORMANT" => Some(EnginePar::Source(SP::Formant)),
            "$ENGINE_PAR_FORMANT_SHIFT" => Some(EnginePar::Source(SP::FormantShift)),
            "$ENGINE_PAR_GRAIN_LENGTH" => Some(EnginePar::Source(SP::GrainLength)),
            "$ENGINE_PAR_SLICE_ATTACK" => Some(EnginePar::Source(SP::SliceAttack)),
            "$ENGINE_PAR_SLICE_RELEASE" => Some(EnginePar::Source(SP::SliceRelease)),
            "$ENGINE_PAR_SMOOTH" => Some(EnginePar::Source(SP::Smooth)),
            "$ENGINE_PAR_TMPRO_KEEP_FORMANTS" => Some(EnginePar::Source(SP::TmProKeepFormants)),
            "$ENGINE_PAR_TM_LEGATO" => Some(EnginePar::Source(SP::TmLegato)),
            "$ENGINE_PAR_TRANSIENT_SIZE" => Some(EnginePar::Source(SP::TransientSize)),
            "$ENGINE_PAR_S1200_FILTER_MODE" => Some(EnginePar::Source(SP::S1200FilterMode)),
            "$ENGINE_PAR_ENVELOPE_ORDER" => Some(EnginePar::Source(SP::EnvelopeOrder)),
            "$ENGINE_PAR_MIDI_CHANNEL" => Some(EnginePar::MidiChannel),
            "$ENGINE_PAR_ENVF_ADAPTION" => Some(EnginePar::FollowerAdaption),
            "$ENGINE_PAR_POST_FX_SLOT" => Some(EnginePar::PostFxSlot),
            "$ENGINE_PAR_VOICE_GROUP" => Some(EnginePar::VoiceGroup),
            "$ENGINE_PAR_START_CRITERIA_MODE" => Some(EnginePar::StartCriteria(SC::Mode)),
            "$ENGINE_PAR_START_CRITERIA_NEXT_CRIT" => Some(EnginePar::StartCriteria(SC::NextCrit)),
            "$ENGINE_PAR_START_CRITERIA_KEY_MIN" => Some(EnginePar::StartCriteria(SC::KeyMin)),
            "$ENGINE_PAR_START_CRITERIA_KEY_MAX" => Some(EnginePar::StartCriteria(SC::KeyMax)),
            "$ENGINE_PAR_START_CRITERIA_CONTROLLER" => {
                Some(EnginePar::StartCriteria(SC::Controller))
            }
            "$ENGINE_PAR_START_CRITERIA_CC_MIN" => Some(EnginePar::StartCriteria(SC::CcMin)),
            "$ENGINE_PAR_START_CRITERIA_CC_MAX" => Some(EnginePar::StartCriteria(SC::CcMax)),
            "$ENGINE_PAR_START_CRITERIA_CYCLE_CLASS" => {
                Some(EnginePar::StartCriteria(SC::CycleClass))
            }
            "$ENGINE_PAR_START_CRITERIA_SEQ_ONLY" => Some(EnginePar::StartCriteria(SC::SeqOnly)),
            "$ENGINE_PAR_START_CRITERIA_SLICE_IDX" => Some(EnginePar::StartCriteria(SC::SliceIdx)),
            "$ENGINE_PAR_START_CRITERIA_ZONE_IDX" => Some(EnginePar::StartCriteria(SC::ZoneIdx)),
            "$ENGINE_PAR_AUX_LEVEL_0" => Some(EnginePar::AuxLevel(0)),
            "$ENGINE_PAR_AUX_LEVEL_1" => Some(EnginePar::AuxLevel(1)),
            "$ENGINE_PAR_AUX_LEVEL_2" => Some(EnginePar::AuxLevel(2)),
            "$ENGINE_PAR_AUX_LEVEL_3" => Some(EnginePar::AuxLevel(3)),
            "$ENGINE_PAR_SPEED_UNIT" => Some(EnginePar::SpeedUnit),
            "$ENGINE_PAR_EXTMOD_INTENSITY" => Some(EnginePar::RouteIntensity),
            "$ENGINE_PAR_GROUP_DYNAMICS" => Some(EnginePar::GroupDynamics),
            _ => None,
        }
    })
}

/// KSP compiler variant where `$ENGINE_PAR_START_CRITERIA_*` maps to `GroupHeld { set: Drop }`
/// and unknown `$ENGINE_PAR_*` symbols map to `EnginePar::Opaque(held_key)`.
pub fn compile_plan_held_drop(src: &str) -> ScriptPlan {
    let mut sp = compile_plan_with(src, |sym| {
        let up = sym.to_ascii_uppercase();
        match up.as_str() {
            "$ENGINE_PAR_VOLUME" => Some(EnginePar::Volume),
            "$ENGINE_PAR_PAN" => Some(EnginePar::Pan),
            "$ENGINE_PAR_INTMOD_FREQUENCY" => Some(EnginePar::Knob(0)),
            _ if up.starts_with("$ENGINE_PAR_START_CRITERIA_") => Some(EnginePar::GroupHeld {
                key: ir::held_key(&up),
                set: ir::HeldSet::Drop,
            }),
            _ if up.starts_with("$ENGINE_PAR_") => Some(EnginePar::Opaque(ir::held_key(&up))),
            _ => None,
        }
    });
    sp.knobs = vec![(
        ir::KnobTarget::LfoRate,
        ir::Law::Exp {
            lo: 0.01,
            hi: 213.1,
        },
    )];
    sp
}

/// KSP compiler variant with explicit `(symbol_name, ir::Drives)` knob bindings.
pub fn compile_plan_drives(src: &str, pars: &[(&str, ir::Drives)]) -> ScriptPlan {
    let mut knobs: Vec<(ir::KnobTarget, ir::Law)> = Vec::new();
    let mut sp = compile_plan_with(src, |sym| {
        let (_, drives) = pars.iter().find(|(n, _)| sym.eq_ignore_ascii_case(n))?;
        match drives {
            ir::Drives::Engine(ep) => Some(*ep),
            ir::Drives::Knob(target, law) => {
                let idx = u16::try_from(knobs.len()).ok()?;
                knobs.push((*target, law.clone()));
                Some(EnginePar::Knob(idx))
            }
        }
    });
    sp.knobs = knobs;
    sp
}

/// Builds an engine with `groups` sine-tone groups and `scripts` compiled via [`compile_plan`].
pub fn build_multi_slot_engine(scripts: &[&str], groups: usize) -> (Store, Engine) {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zones: Vec<Zone> = (0..groups)
        .map(|g| tone_zone(&mut store, g as u16, 440.0 + g as f32 * 220.0, 0.5))
        .collect();
    let mut plan = Plan::new(zones, 16);
    if groups > 0 {
        plan.groups = (0..groups)
            .map(|i| {
                let mut g = Group::standard();
                g.name = format!("Group {i}");
                g
            })
            .collect();
    }
    plan.scripts = scripts.iter().map(|s| compile_plan(s)).collect();
    let engine = Engine::new(Arc::new(plan), store.client(), RATE);
    (store, engine)
}

/// Invokes a VM [`HostCall`] directly on an [`Engine`].
pub fn call(e: &mut Engine, action: Action, ints: &[i64]) -> HostValue {
    call_with_texts(e, action, &[], ints)
}

/// Invokes a VM [`HostCall`] with explicit text and integer arguments.
pub fn call_with_texts(e: &mut Engine, action: Action, texts: &[Text], ints: &[i64]) -> HostValue {
    call_with_text_out(e, action, ints, texts).0
}

/// Invokes a VM [`HostCall`] returning both the [`HostValue`] and output [`Text`].
pub fn call_with_text_out(
    e: &mut Engine,
    action: Action,
    ints: &[i64],
    texts: &[Text],
) -> (HostValue, Text) {
    let mut out = Text::EMPTY;
    let value = e.call(HostCall {
        action,
        context: 0,
        ints,
        texts,
        cells: &mut [],
        text_cells: &mut [],
        text_out: &mut out,
    });
    (value, out)
}
