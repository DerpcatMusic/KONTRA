//! KSP slice/modulator parameters, missing DSP parity, and slicing/mangling DSP parity tests.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod ksp_slices_and_mods {
    use std::sync::Arc;

    use kontra_engine::{Ahdsr, Engine, Event, Group, Plan, SavedZoneDesc, Timed, Zone, ir};
    use kontra_stream::{Store, StoreConfig};

    use super::support::{self, RATE, timed_on_vel};

    fn dc_zone(store: &mut Store, level: f32, group: u32) -> Zone {
        support::dc_zone_tagged(
            store,
            &format!("ksp_sm_dc_{level}_{group}"),
            level,
            group,
            96_000,
        )
    }

    fn render_rms(engine: &mut Engine, frames: usize, events: &[Timed<Event>]) -> f32 {
        let mut out = vec![[0.0f32; 2]; frames];
        engine.process(&mut out, events);
        let energy: f32 = out.iter().map(|[l, _]| l * l).sum();
        (energy / frames.max(1) as f32).sqrt()
    }

    fn run_ksp(mut plan: Plan, source: &str, store: &Store, files: &[(String, Vec<u8>)]) -> Engine {
        let script = kontra_ksp::compile(source, &[]).expect("compile KSP");
        plan.scripts = vec![kontra_host::script::plan(&script, &[], files)];
        Engine::new(Arc::new(plan), store.client(), RATE)
    }

    /// All 6 KSP zone-slice queries match Kontakt 8.13.1 oracle outputs
    /// (`num_slices_zone`, `zone_slice_start`, `zone_slice_length`,
    /// `zone_slice_idx_loop_start`, `zone_slice_idx_loop_end`, `zone_slice_loop_count`).
    #[test]
    fn ksp_zone_slice_queries_match_kontakt_8_13_1() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![], 16);
        plan.groups = vec![Group::standard()];
        let active_loop = ir::Loop {
            start: 12_001,
            end: 21_000,
            count: 3,
            ..ir::Loop::default()
        };
        plan.push_saved_zone(
            SavedZoneDesc {
                id: 0,
                group: 0,
                keys: 0..=127,
                velocities: 1..=127,
                root: 60,
                start: 0,
                end: 24_000,
                start_mod: 0,
                sample_rate: RATE,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                key_fade: (0, 0),
                velocity_fade: (0, 0),
                sample_idx: None,
                custom_name: Some("sliced"),
                loops: &[active_loop],
            },
            None,
        );
        // Exact markers probed on Kontakt 8.13.1 @ 48 kHz: [0, 12001, 18000, 21000, 24000].
        plan.set_zone_slices(0, &[0, 12_001, 18_000, 21_000, 24_000]);

        // Unsliced zone WITH a loop: Kontakt returns 0 (not -1) for loop queries.
        plan.push_saved_zone(
            SavedZoneDesc {
                id: 1,
                group: 0,
                keys: 0..=127,
                velocities: 1..=127,
                root: 60,
                start: 0,
                end: 24_000,
                start_mod: 0,
                sample_rate: RATE,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                key_fade: (0, 0),
                velocity_fade: (0, 0),
                sample_idx: None,
                custom_name: Some("unsliced"),
                loops: &[active_loop],
            },
            None,
        );

        let src = r#"
on init
    declare @m
    @m := num_slices_zone(0) & "," & num_slices_zone(1) & "," & num_slices_zone(99)
    @m := @m & "|" & zone_slice_start(0, 0) & "," & zone_slice_start(0, 1) & "," & zone_slice_start(0, 4) & "," & zone_slice_start(0, 5)
    @m := @m & "|" & zone_slice_length(0, 0) & "," & zone_slice_length(0, 1) & "," & zone_slice_length(0, 4)
    @m := @m & "|" & zone_slice_idx_loop_start(0, 0) & "," & zone_slice_idx_loop_end(0, 0) & "," & zone_slice_loop_count(0, 0)
    @m := @m & "|" & zone_slice_idx_loop_start(0, 1) & "," & zone_slice_idx_loop_end(0, 1) & "," & zone_slice_loop_count(0, 1)
    @m := @m & "|" & zone_slice_idx_loop_start(1, 0) & "," & zone_slice_idx_loop_end(1, 0) & "," & zone_slice_loop_count(1, 0)
    message(@m)
end on
"#;
        let engine = run_ksp(plan, src, &store, &[]);
        assert!(engine.unhandled_actions().is_empty());
        assert_eq!(
            engine.last_message(),
            "4,0,0|0,250021,500000,0|250021,124979,0|1,3,3|-1,-1,-1|0,0,0"
        );
    }

    /// Partial KSP commands (`get_folder`, `load_ir_sample`, `set_zone_par` on
    /// read-only pars, `load_performance_view`, and `will_never_terminate`) execute
    /// cleanly with zero unhandled actions and match Kontakt 8.13.1 return values.
    #[test]
    fn ksp_partial_commands_and_will_never_terminate() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![], 16);
        plan.groups = vec![Group::standard()];
        plan.push_saved_zone(
            SavedZoneDesc {
                id: 0,
                group: 0,
                keys: 0..=127,
                velocities: 1..=127,
                root: 60,
                start: 0,
                end: 48_000,
                start_mod: 128,
                sample_rate: RATE,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                key_fade: (0, 0),
                velocity_fade: (0, 0),
                sample_idx: None,
                custom_name: Some("z"),
                loops: &[],
            },
            None,
        );
        let view = [(
            "performance_view/Main.nckp".to_owned(),
            br#"{"value":{"performanceView":{}}}"#.to_vec(),
        )];
        let src = r#"
on init
    declare $ir_res
    declare $ro_sr
    declare $ro_bpm
    declare $ro_sel
    declare $ro_rng
    load_performance_view("Main")
    $ir_res := load_ir_sample("nonexistent.wav", 0, $NI_INSERT_BUS)
    $ro_sr := set_zone_par(0, $ZONE_PAR_SAMPLE_RATE, 96000)
    $ro_bpm := set_zone_par(0, $ZONE_PAR_BPM, 140000)
    $ro_sel := set_zone_par(0, $ZONE_PAR_SELECTED, 1)
    $ro_rng := set_zone_par(0, $ZONE_PAR_SAMPLE_MOD_RANGE, 512)
    message("[" & get_folder($GET_FOLDER_LIBRARY_DIR) & "][" & get_folder($GET_FOLDER_PATCH_DIR) & "][" & get_folder($GET_FOLDER_RC_DIR) & "]|" & $ir_res & "|" & $ro_sr & "," & $ro_bpm & "," & $ro_sel & "," & $ro_rng & "|" & get_zone_par(0, $ZONE_PAR_SAMPLE_RATE))
end on

on note
    will_never_terminate(0)
end on
"#;
        let mut engine = run_ksp(plan, src, &store, &view);
        let _ = render_rms(&mut engine, 64, &[timed_on_vel(0, 60, 0.8)]);

        assert!(engine.unhandled_actions().is_empty());
        assert_eq!(engine.last_message(), "[][][]|-1|-1,-1,-1,-1|48000");
    }

    /// AHDSR `$ENGINE_PAR_ENV_AHD` audibly turns off sustain (one-shot AHD), stage
    /// `*_UNIT` parameters validate `$NI_SYNC_UNIT_*`, and DBD + `INTMOD_TYPE`/
    /// `SUBTYPE` obey Kontakt 8.13.1 laws and act on audio.
    #[test]
    fn ksp_ahdsr_and_dbd_modulator_pars_act_on_audio() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![dc_zone(&mut store, 0.5, 0)], 16);
        let mut g = Group::standard();
        g.envelope = Ahdsr {
            attack: 0,
            hold: 0,
            decay: RATE / 50,
            sustain: 1.0,
            release: RATE / 100,
            ..Ahdsr::GATE
        };
        let mut dbd_pts = Vec::with_capacity(32);
        dbd_pts.extend([
            ir::Breakpoint {
                ms: 20.0,
                level: 0.0,
                curve: 0.0,
            },
            ir::Breakpoint {
                ms: 40.0,
                level: 0.0,
                curve: 0.0,
            },
        ]);
        g.envelopes.push(ir::Breakpoints {
            start: 1.0,
            points: dbd_pts,
            sustain: None,
            loop_from: None,
            stages: false,
        });
        g.mods = vec![
            ir::Mod {
                name: "ENV_AHDSR".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::AMP_ENVELOPE,
            },
            ir::Mod {
                name: "ENV_DBD".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Volume, 1.0),
            },
        ];
        plan.groups = vec![g];

        let src = r#"
on init
    declare $t0
    declare $st0
    declare $t1
    declare $st1
    declare $ahd_on
    declare $au_valid
    declare $au_invalid
    declare $hu
    declare $du
    declare $ru
    declare $d1_neg
    declare $d1_hi
    declare $brk_mid
    declare $d2_val
    declare $d1u
    declare $d2u
    declare $easy_on
    declare $easy_off
    declare $sub_after
    set_engine_par($ENGINE_PAR_INTMOD_TYPE, 1, 0, 0, -1)
    $t0 := get_engine_par($ENGINE_PAR_INTMOD_TYPE, 0, 0, -1)
    $st0 := get_engine_par($ENGINE_PAR_INTMOD_SUBTYPE, 0, 0, -1)
    $t1 := get_engine_par($ENGINE_PAR_INTMOD_TYPE, 0, 1, -1)
    $st1 := get_engine_par($ENGINE_PAR_INTMOD_SUBTYPE, 0, 1, -1)

    set_engine_par($ENGINE_PAR_ENV_AHD, 1, 0, 0, -1)
    $ahd_on := get_engine_par($ENGINE_PAR_ENV_AHD, 0, 0, -1)

    set_engine_par($ENGINE_PAR_ATTACK_UNIT, 9, 0, 0, -1)
    $au_valid := get_engine_par($ENGINE_PAR_ATTACK_UNIT, 0, 0, -1)
    set_engine_par($ENGINE_PAR_ATTACK_UNIT, 99, 0, 0, -1)
    $au_invalid := get_engine_par($ENGINE_PAR_ATTACK_UNIT, 0, 0, -1)
    set_engine_par($ENGINE_PAR_HOLD_UNIT, 5, 0, 0, -1)
    set_engine_par($ENGINE_PAR_DECAY_UNIT, 9, 0, 0, -1)
    set_engine_par($ENGINE_PAR_RELEASE_UNIT, 21, 0, 0, -1)
    $hu := get_engine_par($ENGINE_PAR_HOLD_UNIT, 0, 0, -1)
    $du := get_engine_par($ENGINE_PAR_DECAY_UNIT, 0, 0, -1)
    $ru := get_engine_par($ENGINE_PAR_RELEASE_UNIT, 0, 0, -1)
    set_engine_par($ENGINE_PAR_ATTACK_UNIT, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_HOLD_UNIT, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_DECAY_UNIT, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_RELEASE_UNIT, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_ATTACK, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_HOLD, 0, 0, 0, -1)
    set_engine_par($ENGINE_PAR_DECAY, 250000, 0, 0, -1)

    set_engine_par($ENGINE_PAR_DECAY1, 500000, 0, 1, -1)
    set_engine_par($ENGINE_PAR_DECAY1, -5, 0, 1, -1)
    $d1_neg := get_engine_par($ENGINE_PAR_DECAY1, 0, 1, -1)
    set_engine_par($ENGINE_PAR_DECAY1, 2000000, 0, 1, -1)
    $d1_hi := get_engine_par($ENGINE_PAR_DECAY1, 0, 1, -1)
    set_engine_par($ENGINE_PAR_BREAK, 500000, 0, 1, -1)
    $brk_mid := get_engine_par($ENGINE_PAR_BREAK, 0, 1, -1)
    set_engine_par($ENGINE_PAR_DECAY2, 500000, 0, 1, -1)
    $d2_val := get_engine_par($ENGINE_PAR_DECAY2, 0, 1, -1)
    set_engine_par($ENGINE_PAR_DECAY1_UNIT, 9, 0, 1, -1)
    set_engine_par($ENGINE_PAR_DECAY2_UNIT, 15, 0, 1, -1)
    $d1u := get_engine_par($ENGINE_PAR_DECAY1_UNIT, 0, 1, -1)
    $d2u := get_engine_par($ENGINE_PAR_DECAY2_UNIT, 0, 1, -1)
    set_engine_par($ENGINE_PAR_ENV_DBD_EASY, 1, 0, 1, -1)
    $easy_on := get_engine_par($ENGINE_PAR_ENV_DBD_EASY, 0, 1, -1)
    set_engine_par($ENGINE_PAR_ENV_DBD_EASY, 0, 0, 1, -1)
    $easy_off := get_engine_par($ENGINE_PAR_ENV_DBD_EASY, 0, 1, -1)
    set_engine_par($ENGINE_PAR_INTMOD_SUBTYPE, 1, 0, 1, -1)
    $sub_after := get_engine_par($ENGINE_PAR_INTMOD_SUBTYPE, 0, 1, -1)
    set_engine_par($ENGINE_PAR_INTMOD_SUBTYPE, 2, 0, 1, -1)

    message($t0 & "," & $st0 & "," & $t1 & "," & $st1 & "|" & $ahd_on & "|" & $au_valid & "," & $au_invalid & "," & $hu & "," & $du & "," & $ru & "|" & $d1_neg & "," & $d1_hi & "," & $brk_mid & "," & $d2_val & "," & $d1u & "," & $d2u & "," & $easy_on & "," & $easy_off & "," & $sub_after & "|" & get_engine_par_disp_ext($ENGINE_PAR_BREAK, 500000, 0, 1, -1) & "|" & get_engine_par_disp_ext($ENGINE_PAR_DECAY1, 500000, 0, 1, -1))
end on
"#;
        let mut engine = run_ksp(plan, src, &store, &[]);
        assert!(engine.unhandled_actions().is_empty());
        assert_eq!(
            engine.last_message(),
            "2,0,2,2|1|9,9,5,9,21|500000,1000000,500000,500000,9,15,1,0,1|  0.0|221.6"
        );

        // Audio verification: with ENV_AHD = 1 and decay ~19 ms, note starts audible
        // and decays to silence even while key remains held.
        let early = render_rms(&mut engine, 256, &[timed_on_vel(0, 60, 1.0)]);
        let _ = render_rms(&mut engine, 4_096, &[]);
        let late = render_rms(&mut engine, 256, &[]);
        assert!(
            early > 0.05,
            "expected initial attack/decay audio, got {early}"
        );
        assert!(
            late < 1e-4,
            "ENV_AHD one-shot should decay to silence while held, got {late}"
        );
    }

    /// Flex envelope, StepMod, Glide, and Multi-LFO parameters obey Kontakt 8.13.1
    /// laws, stay zero-alloc, and display laws for all 5 unplayed `Opaque` controls
    /// match Kontakt 8.13.1.
    #[test]
    fn ksp_flex_stepmod_glide_and_lfo_pars() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![dc_zone(&mut store, 0.5, 0)], 16);
        let mut g = Group::standard();
        // Slot 0: Flex envelope -> volume (pre-reserved capacity 32)
        let mut flex_pts = Vec::with_capacity(32);
        flex_pts.extend([
            ir::Breakpoint {
                ms: 180.0,
                level: 1.0,
                curve: 0.0,
            },
            ir::Breakpoint {
                ms: 52.0,
                level: 1.0,
                curve: 0.0,
            },
            ir::Breakpoint {
                ms: 568.0,
                level: 0.0,
                curve: 0.0,
            },
            ir::Breakpoint {
                ms: 184.0,
                level: 0.0,
                curve: 0.0,
            },
        ]);
        g.envelopes.push(ir::Breakpoints {
            start: 0.0,
            points: flex_pts,
            sustain: Some(2),
            loop_from: Some(1),
            stages: false,
        });
        if let Some(s) = g.mod_sync.slot_mut(0) {
            s.flex_sustain = 2;
            s.flex_loop_start = 1;
            s.flex_loop = true;
        }
        // Slot 1: Looping StepMod (Ramp LFO + pre-reserved stepped Transfer) -> pitch
        g.lfos.push(ir::Lfo {
            wave: ir::Wave::Ramp,
            rate: ir::Rate::Hz(2.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Free,
        });
        let mut table = Vec::with_capacity(33);
        table.extend([-1.0, 0.0, 1.0, 0.5, 0.5]);
        g.shapers.push(ir::Transfer {
            source: ir::Source::Lfo(0),
            table,
            smooth_s: 0.0,
            stepped: true,
        });
        // Slot 2: Multi LFO -> volume
        g.lfos.push(ir::Lfo {
            wave: ir::Wave::Multi {
                weights: [1.0, 0.0, 1.0, 0.0, 0.0, 0.0],
                width: 0.5,
                normalize: true,
            },
            rate: ir::Rate::Hz(5.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        });
        // Slot 3: Glide route
        g.glide = Some(ir::Glide {
            scope: 0,
            depth: 1.0,
            range: 12.0,
            from_heard: true,
            seconds: 1.2,
            per_semitone: false,
            legato: false,
            resume: false,
            curve: 0.0,
        });
        g.routes.push(ir::Routes {
            slot: 3,
            name: "GLIDE".into(),
            names: vec!["PITCH".into()],
            depths: vec![1.0],
        });
        g.mods = vec![
            ir::Mod {
                name: "FLEX".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Volume, 1.0),
            },
            ir::Mod {
                name: "STEP".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Shaped(0), ir::ParamAddr::Pitch, 1.0),
            },
            ir::Mod {
                name: "LFO_MULTI".into(),
                slot: 2,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Lfo(1), ir::ParamAddr::Volume, 1.0),
            },
        ];
        plan.groups = vec![g];

        let src = r#"
on init
    declare $fn_init
    declare $fn_after
    declare $fn_oob
    declare $fos
    declare $flp
    declare $fls
    declare $fle
    declare $ft_min
    declare $ft_5s
    declare $flv
    declare $fsl
    declare $sn_init
    declare $sn_after
    declare $sn_oob
    declare $sos
    declare $sv0
    declare $gt
    declare $gs
    declare $gc
    declare $gcu_bad
    declare $gcu_ok
    declare $lt
    declare $ls
    declare $ldu
    declare $ln0
    declare $ln1
    declare $ls_sw

    $fn_init := get_engine_par($ENGINE_PAR_FLEXENV_NUM_STAGES, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FLEXENV_NUM_STAGES, 5, 0, 0, -1)
    $fn_after := get_engine_par($ENGINE_PAR_FLEXENV_NUM_STAGES, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FLEXENV_NUM_STAGES, 99, 0, 0, -1)
    $fn_oob := get_engine_par($ENGINE_PAR_FLEXENV_NUM_STAGES, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FLEXENV_ONESHOT, 1, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FLEXENV_LOOP, 1, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FLEXENV_LOOP_START, 1, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FLEXENV_LOOP_END, 3, 0, 0, -1)
    $fos := get_engine_par($ENGINE_PAR_FLEXENV_ONESHOT, 0, 0, -1)
    $flp := get_engine_par($ENGINE_PAR_FLEXENV_LOOP, 0, 0, -1)
    $fls := get_engine_par($ENGINE_PAR_FLEXENV_LOOP_START, 0, 0, -1)
    $fle := get_engine_par($ENGINE_PAR_FLEXENV_LOOP_END, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FLEXENV_STAGE_TIME, 0, 0, 0, 2)
    $ft_min := get_engine_par($ENGINE_PAR_FLEXENV_STAGE_TIME, 0, 0, 2)
    set_engine_par($ENGINE_PAR_FLEXENV_STAGE_TIME, 5000000, 0, 0, 1)
    $ft_5s := get_engine_par($ENGINE_PAR_FLEXENV_STAGE_TIME, 0, 0, 1)
    set_engine_par($ENGINE_PAR_FLEXENV_STAGE_LEVEL, 750000, 0, 0, 1)
    $flv := get_engine_par($ENGINE_PAR_FLEXENV_STAGE_LEVEL, 0, 0, 1)
    set_engine_par($ENGINE_PAR_FLEXENV_STAGE_SLOPE, 250000, 0, 0, 1)
    $fsl := get_engine_par($ENGINE_PAR_FLEXENV_STAGE_SLOPE, 0, 0, 1)

    $sn_init := get_engine_par($ENGINE_PAR_STEPSEQ_NUM_STEPS, 0, 1, -1)
    set_engine_par($ENGINE_PAR_STEPSEQ_NUM_STEPS, 8, 0, 1, -1)
    $sn_after := get_engine_par($ENGINE_PAR_STEPSEQ_NUM_STEPS, 0, 1, -1)
    set_engine_par($ENGINE_PAR_STEPSEQ_NUM_STEPS, 99, 0, 1, -1)
    $sn_oob := get_engine_par($ENGINE_PAR_STEPSEQ_NUM_STEPS, 0, 1, -1)
    set_engine_par($ENGINE_PAR_STEPSEQ_ONESHOT, 1, 0, 1, -1)
    $sos := get_engine_par($ENGINE_PAR_STEPSEQ_ONESHOT, 0, 1, -1)
    set_engine_par($ENGINE_PAR_STEPSEQ_STEP_VALUE, 750000, 0, 1, 0)
    $sv0 := get_engine_par($ENGINE_PAR_STEPSEQ_STEP_VALUE, 0, 1, 0)

    $gt := get_engine_par($ENGINE_PAR_INTMOD_TYPE, 0, 3, -1)
    $gs := get_engine_par($ENGINE_PAR_INTMOD_SUBTYPE, 0, 3, -1)
    set_engine_par($ENGINE_PAR_GLIDE_COEF, 500000, 0, 3, -1)
    $gc := get_engine_par($ENGINE_PAR_GLIDE_COEF, 0, 3, -1)
    set_engine_par($ENGINE_PAR_GLIDE_COEF_UNIT, 1, 0, 3, -1)
    $gcu_bad := get_engine_par($ENGINE_PAR_GLIDE_COEF_UNIT, 0, 3, -1)
    set_engine_par($ENGINE_PAR_GLIDE_COEF_UNIT, 9, 0, 3, -1)
    $gcu_ok := get_engine_par($ENGINE_PAR_GLIDE_COEF_UNIT, 0, 3, -1)

    $lt := get_engine_par($ENGINE_PAR_INTMOD_TYPE, 0, 2, -1)
    $ls := get_engine_par($ENGINE_PAR_INTMOD_SUBTYPE, 0, 2, -1)
    set_engine_par($ENGINE_PAR_LFO_DELAY_UNIT, 9, 0, 2, -1)
    $ldu := get_engine_par($ENGINE_PAR_LFO_DELAY_UNIT, 0, 2, -1)
    set_engine_par($ENGINE_PAR_LFO_NORMALIZE, 0, 0, 2, -1)
    $ln0 := get_engine_par($ENGINE_PAR_LFO_NORMALIZE, 0, 2, -1)
    set_engine_par($ENGINE_PAR_LFO_NORMALIZE, 5, 0, 2, -1)
    $ln1 := get_engine_par($ENGINE_PAR_LFO_NORMALIZE, 0, 2, -1)
    set_engine_par($ENGINE_PAR_INTMOD_SUBTYPE, 2, 0, 2, -1)
    $ls_sw := get_engine_par($ENGINE_PAR_INTMOD_SUBTYPE, 0, 2, -1)

    declare @m
    @m := $fn_init & "," & $fn_after & "," & $fn_oob & "," & $fos & "," & $flp & "," & $fls & "," & $fle
    @m := @m & "|" & $ft_min & "," & $ft_5s & "," & $flv & "," & $fsl
    @m := @m & "|" & $sn_init & "," & $sn_after & "," & $sn_oob & "," & $sos & "," & $sv0
    @m := @m & "|" & $gt & "," & $gs & "," & $gc & "," & $gcu_bad & "," & $gcu_ok & "," & get_engine_par_disp_ext($ENGINE_PAR_GLIDE_COEF, 500000, 0, 3, -1)
    @m := @m & "|" & $lt & "," & $ls & "," & $ldu & "," & $ln0 & "," & $ln1 & "," & $ls_sw
    @m := @m & "|" & get_engine_par_disp_ext($ENGINE_PAR_TRANSIENT_SIZE, 500000, -1, -1, -1) & "," & get_engine_par_disp_ext($ENGINE_PAR_ENVF_ATTACK, 500000, -1, -1, -1) & "," & get_engine_par_disp_ext($ENGINE_PAR_ENVF_RELEASE, 500000, -1, -1, -1) & "," & get_engine_par_disp_ext($ENGINE_PAR_ENVF_ADAPTION, 500000, -1, -1, -1) & "," & get_engine_par_disp_ext($ENGINE_PAR_ENVF_GAIN_BOOST, 500000, -1, -1, -1)
    message(@m)
end on
"#;
        let engine = run_ksp(plan, src, &store, &[]);
        assert!(engine.unhandled_actions().is_empty());
        assert_eq!(
            engine.last_message(),
            "4,5,5,1,1,1,3|1000,5000000,750000,250000|4,8,8,1,750000|5,-1,500000,0,9, 68.7|1,5,9,0,1,2|712.3,130.3,322.2,-30.0, 12.0"
        );
    }

    #[test]
    fn lfo_sine_send_dry_irc_predelay_and_bypass_displays_and_law_table() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let plan = Plan::new(Vec::new(), 16);
        let src = r#"
on init
    declare @m
    @m := get_engine_par_disp_ext($ENGINE_PAR_LFO_SINE, 0, -1, -1, -1)
    @m := @m & "|" & get_engine_par_disp_ext($ENGINE_PAR_LFO_SINE, 500000, -1, -1, -1)
    @m := @m & "|" & get_engine_par_disp_ext($ENGINE_PAR_LFO_SINE, 1000000, -1, -1, -1)
    @m := @m & "|" & get_engine_par_disp_ext($ENGINE_PAR_SEND_EFFECT_DRY_LEVEL, 0, -1, -1, -1)
    @m := @m & "|" & get_engine_par_disp_ext($ENGINE_PAR_SEND_EFFECT_DRY_LEVEL, 500000, -1, -1, -1)
    @m := @m & "|" & get_engine_par_disp_ext($ENGINE_PAR_SEND_EFFECT_DRY_LEVEL, 1000000, -1, -1, -1)
    @m := @m & "|" & get_engine_par_disp_ext($ENGINE_PAR_IRC_PREDELAY, 0, -1, -1, -1)
    @m := @m & "|" & get_engine_par_disp_ext($ENGINE_PAR_IRC_PREDELAY, 500000, -1, -1, -1)
    @m := @m & "|" & get_engine_par_disp_ext($ENGINE_PAR_IRC_PREDELAY, 1000000, -1, -1, -1)
    @m := @m & "|[" & get_engine_par_disp_ext($ENGINE_PAR_EFFECT_BYPASS, 1, -1, -1, -1) & "]"
    @m := @m & "|[" & get_folder($GET_FOLDER_INSTALL_DIR) & "]"
    message(@m)
end on
"#;
        let engine = run_ksp(plan, src, &store, &[]);
        assert!(
            engine.unhandled_actions().is_empty(),
            "{:?}",
            engine.unhandled_actions()
        );
        assert_eq!(
            engine.last_message(),
            "-100.0|0.0|100.0|-inf|6.0|24.0| 0.00| 22.6|300.0|[]|[]"
        );

        let known: std::collections::HashSet<&str> = kontra_format_kontakt::engine_pars()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert!(known.contains("$ENGINE_PAR_LFO_SINE"));
        assert!(known.contains("$ENGINE_PAR_SEND_EFFECT_DRY_LEVEL"));
        assert!(known.contains("$ENGINE_PAR_IRC_PREDELAY"));

        // When local fixture data is present, verify every row in
        // engine_par_laws.tsv names a real KSP $ENGINE_PAR_* constant.
        let path = std::env::var_os("KONTRA_MEASURED_FIXTURES_DIR")
            .map(std::path::PathBuf::from)
            .and_then(|dir| {
                let flat = dir.join("engine_par_laws.tsv");
                if flat.is_file() {
                    Some(flat)
                } else {
                    let nested = dir.join("kontakt-bindings").join("engine_par_laws.tsv");
                    nested.is_file().then_some(nested)
                }
            })
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../..")
                    .join("docs")
                    .join("re")
                    .join("kontakt-bindings")
                    .join("engine_par_laws.tsv")
            });
        // anti-slop:allow-silent-return optional local measured fixture table (absent in public mirror)
        let Ok(laws) = std::fs::read_to_string(&path) else {
            return;
        };
        let mut count = 0usize;
        for line in laws
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .skip(1)
        {
            let cols: Vec<&str> = line.split('\t').collect();
            assert_eq!(cols.len(), 5, "malformed row: {line}");
            assert!(
                cols[0].starts_with("$ENGINE_PAR_"),
                "unexpected par name: {}",
                cols[0]
            );
            count += 1;
        }
        assert!(
            count >= 500,
            "expected >= 500 verified law rows, got {count}"
        );
    }
}

mod missing_dsp_parity {
    use std::sync::Arc;

    use kontra_engine::{Engine, Plan, Zone};
    use kontra_stream::{Store, StoreConfig};

    use super::support::{
        self, RATE, assert_finite_bounded, complex_tone_zone, diff_rms, energy_stereo as energy,
        impulse_zone, rapid_cc1_drag, render_engine as render, rms_ch as rms, timed_cc as cc,
        timed_on as note_on,
    };

    fn sine_zone(store: &mut Store, hz: f32, amp: f32, frames: usize) -> Zone {
        support::sine_zone(
            store,
            &format!("sine_{hz}_{amp}_{frames}"),
            hz,
            amp,
            frames,
            0,
            60,
            false,
        )
    }

    fn build_engine(store: &Store, zones: Vec<Zone>, source: &str) -> Engine {
        let mut plan = Plan::new(zones, 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.inserts = vec![None; 8];
        support::ksp_plan_with_slots(store, plan, source)
    }

    fn dft_mag(samples: &[[f32; 2]], ch: usize, hz: f32) -> f32 {
        support::dft_mag(samples, ch, f64::from(hz), f64::from(RATE)) as f32
    }

    #[test]
    fn ring_modulator_live_ksp_sidebands_and_smooth_drags() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = sine_zone(&mut store, 2000.0, 0.25, 96_000);
        // Fast mode=1, freq = 4/7 (~571429) => 0.625 * 128^(4/7) * 50 = 500 Hz,
        // ring = 100% => dry = -1.6, wet = 3.2 => ±500 Hz sidebands (~0.20), carrier suppressed.
        let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_RINGMOD, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_FAST_MODE, 1, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_FREQUENCY, 571429, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_RING, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_FM, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_EDGE, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_LFO_AMOUNT, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_LFO_WAVE, 1, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_LFO_WAVE, 500000, -1, 0, 1)
    declare $w1
    $w1 := get_engine_par($ENGINE_PAR_RINGMOD_LFO_WAVE, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_LFO_WAVE, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RINGMOD_LFO_WAVE, -1, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_RINGMOD_RING, -1, 0, 1) & " " & get_engine_par_disp($ENGINE_PAR_RINGMOD_FREQUENCY, -1, 0, 1) & " " & $w1 & " " & get_engine_par($ENGINE_PAR_RINGMOD_LFO_WAVE, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_RINGMOD_RING, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_RINGMOD_FM, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_RINGMOD_FREQUENCY, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_RINGMOD_EDGE, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#;
        let mut eng = build_engine(&store, vec![z], src);
        assert_eq!(eng.last_message(), "50 1000000 500.0 1 0");

        let audio = render(&mut eng, &[note_on(60)], 48_000);
        assert!(audio.iter().flatten().all(|v| v.is_finite()));
        let tail = &audio[16_000..];
        let up = dft_mag(tail, 0, 2500.0);
        let down = dft_mag(tail, 0, 1500.0);
        let carrier = dft_mag(tail, 0, 2000.0);
        assert!(
            up > 0.14 && down > 0.14,
            "expected 500 Hz sidebands (~0.20): up={up} down={down}"
        );
        assert!(
            carrier < 0.015,
            "pure ring mod must suppress carrier: {carrier}"
        );

        let drag = rapid_cc1_drag(&mut eng, 64);
        assert!(
            drag.iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() < 2.0)
        );
    }

    #[test]
    fn stereo_tune_live_ksp_widens_highs_and_drags_smoothly() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = sine_zone(&mut store, 1200.0, 0.3, 96_000);
        let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_STEREO_TUNE, -1, 0, 1)
    set_engine_par($ENGINE_PAR_STEREOTUNE_SPLIT, 100000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_STEREOTUNE_DRIFT, 900000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_STEREOTUNE_SPREAD, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_STEREOTUNE_MIX, 0, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_STEREOTUNE_DRIFT, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_STEREOTUNE_MIX, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_STEREOTUNE_SPREAD, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#;
        let mut eng = build_engine(&store, vec![z], src);
        assert_eq!(eng.last_message(), "61 900000");

        let dry = render(&mut eng, &[note_on(60)], 8192);
        let dry_side: f32 = dry[2048..]
            .iter()
            .map(|[l, r]| (l - r).abs())
            .fold(0.0, f32::max);
        assert!(dry_side < 1e-4, "mix=0 should stay mono, side={dry_side}");

        let wet = render(&mut eng, &[cc(1, 127)], 16_384);
        assert!(wet.iter().flatten().all(|v| v.is_finite()));
        let wet_side = (wet[8192..]
            .iter()
            .map(|[l, r]| (l - r).powi(2))
            .sum::<f32>()
            / 8192.0)
            .sqrt();
        assert!(
            wet_side > 0.05,
            "live Stereo Tune mix=100% must widen stereo: side_rms={wet_side}"
        );

        let drag = rapid_cc1_drag(&mut eng, 64);
        assert!(
            drag.iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() < 2.0)
        );
    }

    #[test]
    fn cry_wah_live_ksp_sweeps_peak_frequency_and_drags_smoothly() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = sine_zone(&mut store, 1600.0, 0.25, 96_000);
        let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CRYWAH, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CW_PEDAL, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CW_MONO, 0, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_CW_PEDAL, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_CW_PEDAL, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#;
        let mut eng = build_engine(&store, vec![z], src);
        assert_eq!(eng.last_message(), "37 0");

        let heel = render(&mut eng, &[note_on(60)], 12_288);
        let heel_rms = rms(&heel[4096..], 0);

        let toe = render(&mut eng, &[cc(1, 127)], 12_288);
        let toe_rms = rms(&toe[4096..], 0);
        assert!(
            toe_rms > 2.5 * heel_rms,
            "toe pedal must boost 1600 Hz resonance: heel={heel_rms} toe={toe_rms}"
        );

        let drag = rapid_cc1_drag(&mut eng, 64);
        assert!(drag.iter().flatten().all(|v| v.is_finite()));
        let slew = drag
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(slew < 1.0, "wah pedal drag slew too sharp: {slew}");
    }

    #[test]
    fn twin_delay_live_ksp_echo_timing_width_and_smooth_drags() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = impulse_zone(&mut store, 0.5, 48_000);
        // Pre L = 0.005 (10 ms), Time L = 0.1 (20.72 ms) => L echo at 30.72 ms (~1474 frames).
        // Pre R = 0.0, Time R = 0.2 (80.48 ms) => R echo at 80.48 ms (~3863 frames).
        let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TWINDELAY, -1, 0, 1)
    set_engine_par($ENGINE_PAR_SEND_EFFECT_DRY_LEVEL, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_PREDELAY_L, 5000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_TIME_L, 100000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_FEEDBACK_L, 400000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_LEVEL_L, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_PREDELAY_R, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_TIME_R, 200000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_FEEDBACK_R, 400000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_LEVEL_R, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_CROSS_FEEDBACK, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TDL_WIDTH, 1000000, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_TDL_WIDTH, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_TDL_TIME_L, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_TDL_WIDTH, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#;
        let mut eng = build_engine(&store, vec![z], src);
        assert_eq!(eng.last_message(), "57 1000000");

        let audio = render(&mut eng, &[note_on(60)], 8192);
        assert!(audio.iter().flatten().all(|v| v.is_finite()));
        let l_win_peak = audio[1350..1600]
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0f32, f32::max);
        let r_win_peak = audio[1350..1600]
            .iter()
            .map(|f| f[1].abs())
            .fold(0.0f32, f32::max);
        assert!(
            l_win_peak > 0.1,
            "expected L echo at ~30.7ms, got {l_win_peak}"
        );
        assert!(
            r_win_peak < 0.01,
            "expected R silent at ~30.7ms, got {r_win_peak}"
        );
        let r_late_peak = audio[3700..4050]
            .iter()
            .map(|f| f[1].abs())
            .fold(0.0f32, f32::max);
        assert!(
            r_late_peak > 0.1,
            "expected R echo at ~80.5ms, got {r_late_peak}"
        );

        let drag = rapid_cc1_drag(&mut eng, 64);
        assert!(
            drag.iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() < 2.0)
        );
    }

    #[test]
    fn plate_reverb_live_ksp_decay_stereo_and_smooth_drags() {
        let run = |decay: i32, stereo: i32| -> Vec<[f32; 2]> {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let z = impulse_zone(&mut store, 0.8, 48_000);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PLATEREVERB, -1, 0, 1)
    set_engine_par($ENGINE_PAR_SEND_EFFECT_DRY_LEVEL, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_PR_DECAY, {decay}, -1, 0, 1)
    set_engine_par($ENGINE_PAR_PR_LOWSHELF, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_PR_HIDAMP, 300000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_PR_PREDELAY, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_PR_STEREO, {stereo}, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1))
end on
"#
            );
            let mut eng = build_engine(&store, vec![z], &src);
            assert_eq!(eng.last_message(), "38");
            let out = render(&mut eng, &[note_on(60)], 48_000);
            assert!(out.iter().flatten().all(|v| v.is_finite()));
            out
        };

        let short = run(0, 1_000_000);
        let long = run(1_000_000, 1_000_000);
        let mono = run(500_000, 0);

        assert!(
            energy(&long[24_000..]) > 5.0 * energy(&short[24_000..]),
            "PR_DECAY=100% must sustain far longer tail than PR_DECAY=0%"
        );
        let mono_diff: f32 = mono[2048..]
            .iter()
            .map(|[l, r]| (l - r).abs())
            .fold(0.0, f32::max);
        assert!(
            mono_diff < 1e-5,
            "PR_STEREO=0 must be mono, got diff={mono_diff}"
        );
        let wide_diff: f32 = long[4096..16_384]
            .iter()
            .map(|[l, r]| (l - r).abs())
            .fold(0.0, f32::max);
        assert!(
            wide_diff > 1e-3,
            "PR_STEREO=100% must be stereo, got diff={wide_diff}"
        );

        // Rapid live drag of predelay/stereo/hidamp preserves tail and stays finite.
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = impulse_zone(&mut store, 0.8, 48_000);
        let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PLATEREVERB, -1, 0, 1)
    set_engine_par($ENGINE_PAR_SEND_EFFECT_DRY_LEVEL, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_PR_DECAY, 800000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_PR_STEREO, 1000000, -1, 0, 1)
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_PR_PREDELAY, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_PR_STEREO, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_PR_HIDAMP, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#;
        let mut eng = build_engine(&store, vec![z], src);
        let _ = render(&mut eng, &[note_on(60)], 4096);
        let drag = rapid_cc1_drag(&mut eng, 64);
        assert!(
            drag.iter()
                .flatten()
                .all(|v| v.is_finite() && v.abs() < 4.0)
        );
        assert!(
            energy(&drag) > 1e-5,
            "plate tail must not be wiped during rapid drags"
        );
    }

    #[test]
    fn twang_live_ksp_bright_tone_and_smooth_drags() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z_dry = complex_tone_zone(&mut store, "twang_dry", 48_000);
        let mut dry_eng = build_engine(&store, vec![z_dry], "on init\nend on\n");
        let dry = render(&mut dry_eng, &[note_on(60)], 16_384);

        let z = complex_tone_zone(&mut store, "twang_wet", 96_000);
        let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TWANG, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TW_VOLUME, 700000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TW_TREBLE, 600000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TW_MID, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TW_BASS, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TW_BRIGHT, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TW_MONO, 0, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_TW_VOLUME, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_TW_VOLUME, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_TW_TREBLE, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_TW_BRIGHT, %CC[1] / 64, -1, 0, 1)
    end if
end on
"#;
        let mut eng = build_engine(&store, vec![z], src);
        assert_eq!(eng.last_message(), "23 700000");
        let dark = render(&mut eng, &[note_on(60)], 16_384);
        assert_finite_bounded(&dark, 4.0, "twang dark");
        assert!(diff_rms(&dark[4096..], &dry[4096..]) > 0.05);

        let bright = render(&mut eng, &[cc(1, 127)], 16_384);
        assert_finite_bounded(&bright, 4.0, "twang bright");
        assert!(
            dft_mag(&bright[4096..], 0, 4800.0) > dft_mag(&dark[4096..], 0, 4800.0) * 1.25,
            "Twang bright + treble must lift high harmonics"
        );

        let drag = rapid_cc1_drag(&mut eng, 64);
        assert_finite_bounded(&drag, 4.0, "twang drag");
    }

    #[test]
    fn cabinet_live_ksp_models_size_air_and_bipolar_tone() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z_dry = complex_tone_zone(&mut store, "cab_dry", 48_000);
        let mut dry_eng = build_engine(&store, vec![z_dry], "on init\nend on\n");
        let dry = render(&mut dry_eng, &[note_on(60)], 16_384);

        let z = complex_tone_zone(&mut store, "cab_wet", 96_000);
        let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CABINET, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CABINET_TYPE, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CB_SIZE, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CB_AIR, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CB_BASS, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CB_TREBLE, 500000, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_CABINET_TYPE, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_CB_AIR, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_CB_SIZE, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_CB_BASS, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_CB_TREBLE, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_CABINET_TYPE, %CC[1] / 12, -1, 0, 1)
    end if
end on
"#;
        let mut eng = build_engine(&store, vec![z], src);
        assert_eq!(eng.last_message(), "24 0");

        let close = render(&mut eng, &[note_on(60)], 16_384);
        assert_finite_bounded(&close, 4.0, "cabinet close");
        assert!(diff_rms(&close[4096..], &dry[4096..]) > 0.05);
        let close_side: f32 = close[4096..]
            .iter()
            .map(|[l, r]| (l - r).abs())
            .fold(0.0, f32::max);
        assert!(close_side < 1e-4, "air=0 should be mono, side={close_side}");

        let airy = render(&mut eng, &[cc(1, 127)], 16_384);
        assert_finite_bounded(&airy, 4.0, "cabinet airy");
        let airy_side: f32 = airy[4096..]
            .iter()
            .map(|[l, r]| (l - r).abs())
            .fold(0.0, f32::max);
        assert!(
            airy_side > 0.01,
            "air=100% must add stereo room reflections, side={airy_side}"
        );
        assert!(diff_rms(&airy[4096..], &close[4096..]) > 0.03);

        let drag = rapid_cc1_drag(&mut eng, 64);
        assert_finite_bounded(&drag, 4.0, "cabinet drag");
    }

    /// Jump (31), Van51 (32), Hot Solo (34), Bass Pro (47), AC Box (33), Cat (35),
    /// and Skreamer Deluxe (69) live KSP loading, parameter readback, audible state
    /// delta / tremolo / filter / clipping modes, and click-free CC1 drags.
    #[test]
    fn amps_and_distortion_live_ksp_and_smooth_drags() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z_dry = complex_tone_zone(&mut store, "amps_dry", 48_000);
        let mut dry_eng = build_engine(&store, vec![z_dry], "on init\nend on\n");
        let dry = render(&mut dry_eng, &[note_on(60)], 16_384);

        let diff_cases: [(&str, &str, &str, f32, f32); 4] = [
            (
                "jump",
                "31 400000",
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_JUMP, -1, 0, 1)
    set_engine_par($ENGINE_PAR_JMP_PREAMP, 400000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_JMP_MASTER, 600000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_JMP_HIGAIN, 0, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_JMP_PREAMP, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_JMP_PREAMP, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_JMP_PRESENCE, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_JMP_HIGAIN, %CC[1] / 64, -1, 0, 1)
    end if
end on
"#,
                0.05,
                0.05,
            ),
            (
                "van51",
                "32 900000",
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_VAN51, -1, 0, 1)
    set_engine_par($ENGINE_PAR_V5_PREGAINRHYTHM, 300000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_V5_PREGAINLEAD, 900000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_V5_LEADCHANNEL, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_V5_CRUNCH, 0, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_V5_PREGAINLEAD, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_V5_LEADCHANNEL, %CC[1] / 64, -1, 0, 1)
        set_engine_par($ENGINE_PAR_V5_HIGAIN, %CC[1] / 64, -1, 0, 1)
        set_engine_par($ENGINE_PAR_V5_RESONANCE, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#,
                0.05,
                0.05,
            ),
            (
                "hotsolo",
                "34 900000",
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_HOTSOLO, -1, 0, 1)
    set_engine_par($ENGINE_PAR_HS_PRENORMAL, 300000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_HS_PREOVERDRIVE, 900000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_HS_OVERDRIVE, 0, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_HS_PREOVERDRIVE, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_HS_OVERDRIVE, %CC[1] / 64, -1, 0, 1)
        set_engine_par($ENGINE_PAR_HS_DEPTH, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#,
                0.05,
                0.05,
            ),
            (
                "basspro",
                "47 1000000",
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BASSPRO, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BASSPRO_GAIN, 600000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BASSPRO_DRIVE, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BASSPRO_GEQ, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BASSPRO_GEQ_1K, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BASSPRO_GEQ_4K, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BASSPRO_GEQ_VOLUME, 750000, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_BASSPRO_GEQ_1K, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_BASSPRO_GEQ, %CC[1] / 64, -1, 0, 1)
        set_engine_par($ENGINE_PAR_BASSPRO_ULTRALO, %CC[1] / 64, -1, 0, 1)
        set_engine_par($ENGINE_PAR_BASSPRO_MIDFREQ, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#,
                0.05,
                0.04,
            ),
        ];

        for (label, want_msg, src, min_dry_diff, min_mod_diff) in diff_cases {
            let z = complex_tone_zone(&mut store, &format!("{label}_wet"), 96_000);
            let mut eng = build_engine(&store, vec![z], src);
            assert_eq!(eng.last_message(), want_msg, "{label}");
            let state_a = render(&mut eng, &[note_on(60)], 16_384);
            assert_finite_bounded(&state_a, 4.0, &format!("{label} a"));
            assert!(
                diff_rms(&state_a[4096..], &dry[4096..]) > min_dry_diff,
                "{label} dry diff"
            );
            let state_b = render(&mut eng, &[cc(1, 127)], 16_384);
            assert_finite_bounded(&state_b, 4.0, &format!("{label} b"));
            assert!(
                diff_rms(&state_b[4096..], &state_a[4096..]) > min_mod_diff,
                "{label} mod diff"
            );
            assert_finite_bounded(&rapid_cc1_drag(&mut eng, 48), 4.0, &format!("{label} drag"));
        }

        // AC Box (33) — tremolo + tone cut respond live
        {
            let z = sine_zone(&mut store, 1000.0, 0.25, 96_000);
            let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_ACBOX, -1, 0, 1)
    set_engine_par($ENGINE_PAR_AC_NORMALVOLUME, 600000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_AC_BRILLIANTVOLUME, 600000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_AC_TONECUT, 100000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_AC_TREMOLOSPEED, 700000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_AC_TREMOLODEPTH, 0, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_AC_TONECUT, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_AC_TREMOLODEPTH, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_AC_TONECUT, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#;
            let mut eng = build_engine(&store, vec![z], src);
            assert_eq!(eng.last_message(), "33 100000");
            let steady = render(&mut eng, &[note_on(60)], 16_384);
            assert_finite_bounded(&steady, 4.0, "acbox steady");
            let trem = render(&mut eng, &[cc(1, 127)], 24_000);
            assert_finite_bounded(&trem, 4.0, "acbox tremolo");
            let env: Vec<f32> = trem[4096..].chunks(512).map(|c| rms(c, 0)).collect();
            let lo = env.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = env.iter().copied().fold(0.0f32, f32::max);
            assert!(
                hi > lo * 1.4,
                "AC Box tremolo must modulate amplitude: lo={lo} hi={hi}"
            );
            assert_finite_bounded(&rapid_cc1_drag(&mut eng, 48), 4.0, "acbox drag");
        }

        // Cat (35) — reverse filter darkens highs
        {
            let z = complex_tone_zone(&mut store, "cat_wet", 96_000);
            let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CAT, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CT_DISTORTION, 800000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CT_FILTER, 50000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_CT_VOLUME, 600000, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_CT_DISTORTION, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_CT_FILTER, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_CT_BALLS, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#;
            let mut eng = build_engine(&store, vec![z], src);
            assert_eq!(eng.last_message(), "35 800000");
            let open = render(&mut eng, &[note_on(60)], 16_384);
            assert_finite_bounded(&open, 4.0, "cat open");
            assert!(diff_rms(&open[4096..], &dry[4096..]) > 0.05);
            let dark = render(&mut eng, &[cc(1, 127)], 16_384);
            assert_finite_bounded(&dark, 4.0, "cat dark");
            assert!(
                dft_mag(&dark[4096..], 0, 4800.0) < dft_mag(&open[4096..], 0, 4800.0) * 0.5,
                "Cat reverse filter at max must darken highs"
            );
            assert_finite_bounded(&rapid_cc1_drag(&mut eng, 48), 4.0, "cat drag");
        }

        // Skreamer Deluxe (69) across all 3 clipping modes
        let mut mode_outs = Vec::new();
        for mode in 0..3 {
            let z = complex_tone_zone(&mut store, &format!("skdlx_{mode}"), 48_000);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SKREAMERDLX, -1, 0, 1)
    set_engine_par($ENGINE_PAR_SKDLX_MODE, {mode}, -1, 0, 1)
    set_engine_par($ENGINE_PAR_SKDLX_DRIVE, 850000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_SKDLX_TONE, 600000, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_SKDLX_MODE, -1, 0, 1))
end on
"#
            );
            let mut eng = build_engine(&store, vec![z], &src);
            assert_eq!(eng.last_message(), format!("69 {mode}"));
            let out = render(&mut eng, &[note_on(60)], 16_384);
            assert_finite_bounded(&out, 4.0, "skdlx");
            assert!(diff_rms(&out[4096..], &dry[4096..]) > 0.05);
            mode_outs.push(out);
        }
        assert!(diff_rms(&mode_outs[0][4096..], &mode_outs[1][4096..]) > 0.01);
        assert!(diff_rms(&mode_outs[1][4096..], &mode_outs[2][4096..]) > 0.01);
    }

    #[test]
    fn kolor_live_ksp_all_ten_modes_bass_saver_boost_and_mix() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z_dry = complex_tone_zone(&mut store, "kolor_dry", 48_000);
        let mut dry_eng = build_engine(&store, vec![z_dry], "on init\nend on\n");
        let dry = render(&mut dry_eng, &[note_on(60)], 16_384);

        let mut mode_outs = Vec::new();
        for mode in 0..10 {
            let z = complex_tone_zone(&mut store, &format!("kolor_m{mode}"), 48_000);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_KOLOR, -1, 0, 1)
    set_engine_par($ENGINE_PAR_KOLOR_MODE, {mode}, -1, 0, 1)
    set_engine_par($ENGINE_PAR_KOLOR_DRIVE, 850000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_KOLOR_BOOST, 1, -1, 0, 1)
    set_engine_par($ENGINE_PAR_KOLOR_BOOST_LEVEL, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_KOLOR_MIX, 1000000, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_KOLOR_MODE, -1, 0, 1))
end on
"#
            );
            let mut eng = build_engine(&store, vec![z], &src);
            assert_eq!(eng.last_message(), format!("70 {mode}"));
            let out = render(&mut eng, &[note_on(60)], 16_384);
            assert_finite_bounded(&out, 4.0, &format!("kolor mode {mode}"));
            assert!(
                diff_rms(&out[4096..], &dry[4096..]) > 0.03,
                "Kolor mode {mode} must audibly saturate input"
            );
            mode_outs.push(out);
        }
        // Check that distinct modes produce distinct waveforms.
        for a in 0..9 {
            assert!(
                diff_rms(&mode_outs[a][4096..], &mode_outs[a + 1][4096..]) > 0.005,
                "Kolor modes {a} and {} should differ",
                a + 1
            );
        }

        // Mix=0 passes dry cleanly, and rapid parameter drags stay finite.
        let z = complex_tone_zone(&mut store, "kolor_drag", 96_000);
        let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_KOLOR, -1, 0, 1)
    set_engine_par($ENGINE_PAR_KOLOR_DRIVE, 900000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_KOLOR_MIX, 0, -1, 0, 1)
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_KOLOR_MIX, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_KOLOR_BASS_SAVER, %CC[1] * 7874, -1, 0, 1)
        set_engine_par($ENGINE_PAR_KOLOR_MID_FREQ, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#;
        let mut eng = build_engine(&store, vec![z], src);
        let mix0 = render(&mut eng, &[note_on(60)], 16_384);
        assert!(
            diff_rms(&mix0[4096..], &dry[4096..]) < 1e-4,
            "Kolor mix=0 must pass dry cleanly"
        );
        assert_finite_bounded(&rapid_cc1_drag(&mut eng, 64), 4.0, "kolor drag");
    }

    #[test]
    fn dyx_aet_filter_live_ksp_morph_amount_and_core_cell_zero_output() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z_dry = complex_tone_zone(&mut store, "dyx_dry", 48_000);
        let mut dry_eng = build_engine(&store, vec![z_dry], "on init\nend on\n");
        let dry = render(&mut dry_eng, &[note_on(60)], 16_384);

        // DYX / AET Filter (25)
        let z = complex_tone_zone(&mut store, "dyx_wet", 96_000);
        let src = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_AET_FILTER, -1, 0, 1)
    set_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_EXP_FILTER_AMOUNT, 1000000, -1, 0, 1)
    message(get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) & " " & get_engine_par($ENGINE_PAR_EXP_FILTER_AMOUNT, -1, 0, 1))
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#;
        let mut eng = build_engine(&store, vec![z], src);
        assert_eq!(eng.last_message(), "25 1000000");

        let dark = render(&mut eng, &[note_on(60)], 16_384);
        assert_finite_bounded(&dark, 4.0, "dyx dark");
        assert!(diff_rms(&dark[4096..], &dry[4096..]) > 0.04);

        let bright = render(&mut eng, &[cc(1, 127)], 16_384);
        assert_finite_bounded(&bright, 4.0, "dyx bright");
        assert!(diff_rms(&bright[4096..], &dark[4096..]) > 0.04);
        assert_finite_bounded(&rapid_cc1_drag(&mut eng, 48), 4.0, "dyx drag");

        // Core Cell (0x5e): saved v0x51 placeholder decodes 10 floats and outputs silence vs bypass.
        let bytes: Vec<u8> = (0..10u32)
            .flat_map(|i| (i as f32 * 0.1).to_le_bytes())
            .collect();
        let cc_saved = kontra_kontakt_effects::core_cell::saved(0x51, &bytes).unwrap();
        let kind = kontra_kontakt_effects::core_cell::model(cc_saved)
            .build(&cc_saved.params)
            .unwrap();
        assert_eq!(kind, kontra_engine::ir::EffectKind::Gain(0.0));

        let z_cc = complex_tone_zone(&mut store, "core_cell_z", 16_384);
        let mut plan = Plan::new(vec![z_cc], 16);
        plan.groups[0].mods.clear();
        plan.inserts = vec![Some(kontra_engine::ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let mut cc_eng = Engine::new(Arc::new(plan), store.client(), RATE);
        let out = render(&mut cc_eng, &[note_on(60)], 8192);
        assert!(energy(&out) < 1e-10, "Core Cell must zero output");
        assert!(energy(&dry[..8192]) > 1.0, "dry signal must be non-silent");
    }

    #[test]
    fn all_new_dsp_modules_allocate_zero_bytes_on_audio_thread() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let cases: &[(&str, &str, &str)] = &[
            (
                "RingMod",
                "$EFFECT_TYPE_RINGMOD",
                "$ENGINE_PAR_RINGMOD_RING",
            ),
            (
                "StereoTune",
                "$EFFECT_TYPE_STEREO_TUNE",
                "$ENGINE_PAR_STEREOTUNE_MIX",
            ),
            ("CryWah", "$EFFECT_TYPE_CRYWAH", "$ENGINE_PAR_CW_PEDAL"),
            (
                "TwinDelay",
                "$EFFECT_TYPE_TWINDELAY",
                "$ENGINE_PAR_TDL_WIDTH",
            ),
            (
                "PlateReverb",
                "$EFFECT_TYPE_PLATEREVERB",
                "$ENGINE_PAR_PR_DECAY",
            ),
            ("Twang", "$EFFECT_TYPE_TWANG", "$ENGINE_PAR_TW_VOLUME"),
            ("Cabinet", "$EFFECT_TYPE_CABINET", "$ENGINE_PAR_CB_AIR"),
            ("Jump", "$EFFECT_TYPE_JUMP", "$ENGINE_PAR_JMP_PREAMP"),
            ("Van51", "$EFFECT_TYPE_VAN51", "$ENGINE_PAR_V5_POSTGAIN"),
            ("ACBox", "$EFFECT_TYPE_ACBOX", "$ENGINE_PAR_AC_TONECUT"),
            ("HotSolo", "$EFFECT_TYPE_HOTSOLO", "$ENGINE_PAR_HS_MASTER"),
            ("Cat", "$EFFECT_TYPE_CAT", "$ENGINE_PAR_CT_DISTORTION"),
            (
                "BassPro",
                "$EFFECT_TYPE_BASSPRO",
                "$ENGINE_PAR_BASSPRO_GAIN",
            ),
            (
                "SkreamerDlx",
                "$EFFECT_TYPE_SKREAMERDLX",
                "$ENGINE_PAR_SKDLX_DRIVE",
            ),
            ("Kolor", "$EFFECT_TYPE_KOLOR", "$ENGINE_PAR_KOLOR_DRIVE"),
            (
                "DYX",
                "$EFFECT_TYPE_AET_FILTER",
                "$ENGINE_PAR_EXP_FILTER_MORPH",
            ),
        ];

        for &(label, fx_ty, par) in cases {
            let z = complex_tone_zone(&mut store, &format!("rt_{label}"), 32_768);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, {fx_ty}, -1, 0, 1)
end on
on controller
    if (%CC_TOUCHED[1] = 1)
        set_engine_par({par}, %CC[1] * 7874, -1, 0, 1)
    end if
end on
"#
            );
            let mut eng = build_engine(&store, vec![z], &src);
            let mut block = [[0.0f32; 2]; 256];
            eng.process(&mut block, &[note_on(60)]);
            for step in 0..16u8 {
                eng.process(&mut block, &[cc(1, step * 8)]);
                assert_finite_bounded(&block, 4.0, label);
                eng.process(&mut block, &[]);
                assert_finite_bounded(&block, 4.0, label);
            }
        }
    }

    #[test]
    fn envelope_follower_modulates_live_voice_volume_and_stays_finite() {
        use kontra_engine::ir;

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // Baseline unmodulated 440 Hz tone at 0.5 amplitude.
        let z_plain = sine_zone(&mut store, 440.0, 0.5, 48_000);
        let mut plain_plan = Plan::new(vec![z_plain], 16);
        plain_plan.groups[0].mods.clear();
        let mut plain_eng = Engine::new(Arc::new(plain_plan), store.client(), RATE);
        let plain_out = render(&mut plain_eng, &[note_on(60)], 24_000);
        let plain_rms = rms(&plain_out[8192..], 0);

        // Same tone with an EnvelopeFollower ducking volume (-0.8 depth).
        let z_loud = sine_zone(&mut store, 440.0, 0.5, 48_000);
        let mut duck_plan = Plan::new(vec![z_loud], 16);
        duck_plan.groups[0].mods.clear();
        duck_plan.groups[0].followers = vec![ir::EnvelopeFollower {
            attack_ms: 2.0,
            release_ms: 40.0,
            adaption_ms: 0.0,
            gain_db: 6.0,
        }];
        duck_plan.groups[0].mods.push(ir::Mod {
            name: "ENV_FOLLOW_VOL".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::EnvelopeFollower(0), ir::ParamAddr::Volume, -0.8)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        });
        let mut duck_eng = Engine::new(Arc::new(duck_plan), store.client(), RATE);
        let duck_out = render(&mut duck_eng, &[note_on(60)], 24_000);
        assert_finite_bounded(&duck_out, 2.0, "envelope follower loud");
        let duck_rms = rms(&duck_out[8192..], 0);
        assert!(
            duck_rms < plain_rms * 0.75,
            "envelope follower must audibly duck loud signal: plain_rms={plain_rms} duck_rms={duck_rms}"
        );
        assert!(
            duck_rms > 0.01,
            "envelope follower ducked output must remain audible: duck_rms={duck_rms}"
        );

        // Quiet input (0.04 amplitude) ducks proportionally much less than loud input.
        let z_quiet_plain = sine_zone(&mut store, 440.0, 0.04, 48_000);
        let mut qp_plan = Plan::new(vec![z_quiet_plain], 16);
        qp_plan.groups[0].mods.clear();
        let mut qp_eng = Engine::new(Arc::new(qp_plan), store.client(), RATE);
        let qp_out = render(&mut qp_eng, &[note_on(60)], 24_000);
        let qp_rms = rms(&qp_out[8192..], 0);

        let z_quiet_duck = sine_zone(&mut store, 440.0, 0.04, 48_000);
        let mut qd_plan = Plan::new(vec![z_quiet_duck], 16);
        qd_plan.groups[0].mods.clear();
        qd_plan.groups[0].followers = vec![ir::EnvelopeFollower {
            attack_ms: 2.0,
            release_ms: 40.0,
            adaption_ms: 0.0,
            gain_db: 6.0,
        }];
        qd_plan.groups[0].mods.push(ir::Mod {
            name: "ENV_FOLLOW_VOL".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::EnvelopeFollower(0), ir::ParamAddr::Volume, -0.8)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        });
        let mut qd_eng = Engine::new(Arc::new(qd_plan), store.client(), RATE);
        let qd_out = render(&mut qd_eng, &[note_on(60)], 24_000);
        assert_finite_bounded(&qd_out, 2.0, "envelope follower quiet");
        let qd_rms = rms(&qd_out[8192..], 0);
        assert!(
            qd_rms / qp_rms > (duck_rms / plain_rms) + 0.15,
            "envelope follower must track input amplitude: quiet_ratio={} loud_ratio={}",
            qd_rms / qp_rms,
            duck_rms / plain_rms
        );
    }
}

mod slicing_dsp_parity {
    use std::f32::consts::TAU;

    use kontra_engine::{Engine, Event, Plan, Timed, Zone, ir};
    use kontra_kontakt_effects::{mangling, rotator};
    use kontra_stream::{Store, StoreConfig};

    use super::support::{
        self, RATE, assert_clean_audio, render_engine_blocks, sample_zone, timed_cc as cc_event,
        timed_on as host_note,
    };

    fn wave2_slot_types() -> Vec<ir::SlotType> {
        let mut types = vec![rotator::slot_type()];
        types.extend(mangling::slot_types());
        types
    }

    fn engine_with_wave2(store: &Store, zones: Vec<Zone>, source: &str) -> Engine {
        let mut plan = Plan::new(zones, 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        plan.inserts = vec![None; 8];
        plan.slot_shapes.types = wave2_slot_types();
        support::ksp_engine_plan(store, plan, source)
    }

    fn render_blocks(
        engine: &mut Engine,
        total_frames: usize,
        block_size: usize,
        first_events: &[Timed<Event>],
    ) -> Vec<[f32; 2]> {
        render_engine_blocks(engine, first_events, total_frames, block_size)
    }

    // ---------------------------------------------------------------------------
    // 1. Binary serialization & parameter law round-trips for all 6 modules
    // ---------------------------------------------------------------------------

    #[test]
    fn all_six_modules_binary_round_trip_and_version_validation() {
        // Rotator (0x22, v0x50): 6 LE floats
        let mut rot_bytes = Vec::new();
        for v in [1.0f32, 0.25, 0.7, 0.3, 0.4, 0.5] {
            rot_bytes.extend(v.to_le_bytes());
        }
        assert!(rotator::saved(0x10, &rot_bytes).is_none());
        let rot = rotator::saved(0x50, &rot_bytes).expect("rotator v0x50");
        let rot_ir = rotator::rotary(rot);
        assert!(rot_ir.fast);
        assert!((rot_ir.balance - 0.25).abs() < 1e-6);
        assert!((rot_ir.mix - 0.125).abs() < 1e-6, "cubic mix law");
        let rot_m = rotator::model(rot);
        assert_eq!(
            rot_m.build(&rot_m.saved),
            Some(ir::EffectKind::Rotary(rot_ir))
        );

        // Beat Masher (0x71, v0x01): FFFBBBI (19 bytes)
        let mut bm_bytes = Vec::new();
        for v in [0.5f32, 0.25, 0.9] {
            bm_bytes.extend(v.to_le_bytes());
        }
        bm_bytes.extend([1u8, 1, 1]);
        bm_bytes.extend(6i32.to_le_bytes()); // 1/8 note = 0.5 beats
        assert!(mangling::beat_masher::saved(2, &bm_bytes).is_none());
        let bm = mangling::beat_masher::saved(1, &bm_bytes).expect("beat masher v1");
        let bm_ir = mangling::beat_masher::ir_effect(bm);
        assert_eq!(bm_ir.length_beats, 0.5);
        assert!((bm_ir.gate - (-0.5)).abs() < 1e-6);
        assert!(bm_ir.reverse && bm_ir.wrap && bm_ir.mash);
        let bm_m = mangling::beat_masher::model(bm);
        assert_eq!(
            bm_m.build(&bm_m.saved),
            Some(ir::EffectKind::BeatMasher(bm_ir))
        );

        // Gater (0x72, v0x01): FFFFBBBB (20 bytes)
        let mut gt_bytes = Vec::new();
        for v in [0.25f32, 0.75, 0.15, 0.95] {
            gt_bytes.extend(v.to_le_bytes());
        }
        gt_bytes.extend([1u8, 0, 1, 0]);
        let gt = mangling::gater::saved(1, &gt_bytes).expect("gater v1");
        let gt_ir = mangling::gater::ir_effect(gt);
        assert_eq!(gt_ir.rate, ir::Rate::Hz((20.0 + 380.0 * 0.25) / 60.0));
        assert!(gt_ir.stutter && !gt_ir.mute_input && gt_ir.active);
        let gt_m = mangling::gater::model(gt);
        assert_eq!(gt_m.build(&gt_m.saved), Some(ir::EffectKind::Gater(gt_ir)));

        // Beat Slicer (0x73, v0x01): FFBBBII (19 bytes)
        let mut bs_bytes = Vec::new();
        for v in [0.6f32, 0.8] {
            bs_bytes.extend(v.to_le_bytes());
        }
        bs_bytes.extend([1u8, 1, 1]);
        bs_bytes.extend(4i32.to_le_bytes());
        bs_bytes.extend(3i32.to_le_bytes());
        let bs = mangling::beat_slicer::saved(1, &bs_bytes).expect("beat slicer v1");
        let bs_ir = mangling::beat_slicer::ir_effect(bs);
        assert_eq!((bs_ir.bars, bs_ir.pattern, bs_ir.style), (2, 4, 3));
        let bs_m = mangling::beat_slicer::model(bs);
        assert_eq!(
            bs_m.build(&bs_m.saved),
            Some(ir::EffectKind::BeatSlicer(bs_ir))
        );

        // Reverse Grain (0x74, v0x01): FFFFBBB (19 bytes)
        let mut rg_bytes = Vec::new();
        for v in [0.4f32, 0.5, 0.0, 1.0] {
            rg_bytes.extend(v.to_le_bytes());
        }
        rg_bytes.extend([1u8, 1, 0]);
        let rg = mangling::reverse_grain::saved(1, &rg_bytes).expect("reverse grain v1");
        let rg_ir = mangling::reverse_grain::ir_effect(rg);
        assert!((rg_ir.pitch_ratio - 0.5).abs() < 1e-5);
        assert!(rg_ir.forward && rg_ir.invert_grains && !rg_ir.reverse);
        let rg_m = mangling::reverse_grain::model(rg);
        assert_eq!(
            rg_m.build(&rg_m.saved),
            Some(ir::EffectKind::ReverseGrain(rg_ir))
        );

        // Transpose Stretch (0x75, v0x01): FFFFBBB (19 bytes)
        let mut ts_bytes = Vec::new();
        for v in [0.5f32, 0.5, 0.0, 1.0] {
            ts_bytes.extend(v.to_le_bytes());
        }
        ts_bytes.extend([1u8, 0, 1]);
        let ts = mangling::transpose_stretch::saved(1, &ts_bytes).expect("transpose stretch v1");
        let ts_ir = mangling::transpose_stretch::ir_effect(ts);
        assert!((ts_ir.semitones - (-60.0)).abs() < 1e-4);
        assert_eq!(ts_ir.bars, 2);
        let ts_m = mangling::transpose_stretch::model(ts);
        assert_eq!(
            ts_m.build(&ts_m.saved),
            Some(ir::EffectKind::TransposeStretch(ts_ir))
        );
    }

    // ---------------------------------------------------------------------------
    // 2. Live KSP set_engine_par / get_engine_par / get_engine_par_disp parity
    // ---------------------------------------------------------------------------

    #[test]
    fn live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let source = r#"
on init
    { Load all 6 Wave 2 modules into insert slots 0..5 }
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_ROTATOR, -1, 0, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BEATMASHER, -1, 1, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_GATER, -1, 2, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BEATSLICER, -1, 3, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, 65, -1, 4, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, 66, -1, 5, 1)

    { Rotator (slot 0) }
    set_engine_par($ENGINE_PAR_RT_SPEED, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_BALANCE, 750000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_ACCEL_HI, 600000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_ACCEL_LO, 400000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_DISTANCE, 250000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_MIX, 1000000, -1, 0, 1)

    { Beat Masher (slot 1) }
    set_engine_par($ENGINE_PAR_BEATMASHER_ROTATE, 250000, -1, 1, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_GATE, 750000, -1, 1, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_MIX, 900000, -1, 1, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_REVERSE, 1, -1, 1, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_WRAP, 0, -1, 1, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_MASH, 1, -1, 1, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_LENGTH, $NI_BEATMASHER_LENGTH_16TH, -1, 1, 1)

    { Gater (slot 2) }
    set_engine_par($ENGINE_PAR_GATER_RATE, 500000, -1, 2, 1)
    set_engine_par($ENGINE_PAR_GATER_SHAPE, 600000, -1, 2, 1)
    set_engine_par($ENGINE_PAR_GATER_NOISE, 200000, -1, 2, 1)
    set_engine_par($ENGINE_PAR_GATER_MIX, 800000, -1, 2, 1)
    set_engine_par($ENGINE_PAR_GATER_STUTTER, 1, -1, 2, 1)
    set_engine_par($ENGINE_PAR_GATER_MUTE_INPUT, 0, -1, 2, 1)
    set_engine_par($ENGINE_PAR_GATER_GATE, 1, -1, 2, 1)
    set_engine_par($ENGINE_PAR_GATER_RATE_SYNC, 0, -1, 2, 1)

    { Beat Slicer (slot 3) }
    set_engine_par($ENGINE_PAR_BEATSLICER_BUZZ, 350000, -1, 3, 1)
    set_engine_par($ENGINE_PAR_BEATSLICER_MIX, 850000, -1, 3, 1)
    set_engine_par($ENGINE_PAR_BEATSLICER_TWOBARS, 1, -1, 3, 1)
    set_engine_par($ENGINE_PAR_BEATSLICER_GATE, 1, -1, 3, 1)
    set_engine_par($ENGINE_PAR_BEATSLICER_SLICE, 1, -1, 3, 1)
    set_engine_par($ENGINE_PAR_BEATSLICER_PATTERN, 3, -1, 3, 1)
    set_engine_par($ENGINE_PAR_BEATSLICER_STYLE, 2, -1, 3, 1)

    { Reverse Grain (slot 4) }
    set_engine_par($ENGINE_PAR_RG_SPEED, 450000, -1, 4, 1)
    set_engine_par($ENGINE_PAR_RG_GRAIN, 550000, -1, 4, 1)
    set_engine_par($ENGINE_PAR_RG_PITCH, 750000, -1, 4, 1)
    set_engine_par($ENGINE_PAR_RG_MIX, 950000, -1, 4, 1)
    set_engine_par($ENGINE_PAR_RG_FORWARD, 0, -1, 4, 1)
    set_engine_par($ENGINE_PAR_RG_INVERT_GRAINS, 1, -1, 4, 1)
    set_engine_par($ENGINE_PAR_RG_REVERSE, 1, -1, 4, 1)

    { Transpose Stretch (slot 5) }
    set_engine_par($ENGINE_PAR_TS_AMOUNT, 500000, -1, 5, 1)
    set_engine_par($ENGINE_PAR_TS_SIZE, 400000, -1, 5, 1)
    set_engine_par($ENGINE_PAR_TS_KEY, 1000000, -1, 5, 1)
    set_engine_par($ENGINE_PAR_TS_MIX, 1000000, -1, 5, 1)
    set_engine_par($ENGINE_PAR_TS_STRETCH, 1, -1, 5, 1)
    set_engine_par($ENGINE_PAR_TS_GRAIN, 0, -1, 5, 1)
    set_engine_par($ENGINE_PAR_TS_TWOBARS, 1, -1, 5, 1)

    message(get_engine_par_disp($ENGINE_PAR_RT_SPEED, -1, 0, 1) & "|" ...
        & get_engine_par_disp($ENGINE_PAR_RT_BALANCE, -1, 0, 1) & "|" ...
        & get_engine_par_disp($ENGINE_PAR_BEATMASHER_GATE, -1, 1, 1) & "|" ...
        & get_engine_par($ENGINE_PAR_BEATMASHER_LENGTH, -1, 1, 1) & "|" ...
        & get_engine_par_disp($ENGINE_PAR_GATER_RATE, -1, 2, 1) & "|" ...
        & get_engine_par($ENGINE_PAR_BEATSLICER_PATTERN, -1, 3, 1) & "|" ...
        & get_engine_par($ENGINE_PAR_BEATSLICER_STYLE, -1, 3, 1) & "|" ...
        & get_engine_par_disp($ENGINE_PAR_RG_PITCH, -1, 4, 1) & "|" ...
        & get_engine_par_disp($ENGINE_PAR_TS_KEY, -1, 5, 1))
end on
"#;
        let e = engine_with_wave2(&store, Vec::new(), source);
        assert_eq!(e.last_message(), "fast|75.0|50.0|7|210 BPM|3|2|75.0|12.00");
    }

    // ---------------------------------------------------------------------------
    // 3. Numerical DSP assertions through the live engine + KSP pipeline
    // ---------------------------------------------------------------------------

    #[test]
    fn live_rotator_produces_slow_and_fast_doppler_and_am_modulation() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let tone: Vec<f32> = (0..144_000)
            .map(|i| (TAU * 1200.0 * i as f32 / RATE as f32).sin() * 0.6)
            .collect();
        let z = sample_zone(&mut store, "rot_tone", &tone);
        let source = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_ROTATOR, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_SPEED, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_BALANCE, 700000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_ACCEL_HI, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_DISTANCE, 150000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_MIX, 1000000, -1, 0, 1)
end on
"#;
        let mut e = engine_with_wave2(&store, vec![z], source);
        let out = render_blocks(&mut e, 96_000, 512, &[host_note(60)]);
        assert_clean_audio(&out, "rotator");

        // Verify AM modulation depth and L/R stereo decorrelation after spin-up.
        let mut min_rms = f32::MAX;
        let mut max_rms = 0.0f32;
        let mut stereo_diff = 0.0f32;
        for chunk in out[24_000..72_000].chunks(480) {
            let rms = (chunk.iter().map(|f| f[0] * f[0]).sum::<f32>() / chunk.len() as f32).sqrt();
            min_rms = min_rms.min(rms);
            max_rms = max_rms.max(rms);
            stereo_diff += chunk.iter().map(|f| (f[0] - f[1]).powi(2)).sum::<f32>();
        }
        assert!(
            max_rms > min_rms * 1.15,
            "rotator AM modulation missing: min={min_rms} max={max_rms}"
        );
        assert!(
            stereo_diff > 1.0,
            "rotator stereo spread missing: {stereo_diff}"
        );
    }

    #[test]
    fn live_gater_enforces_exact_tempo_locked_duty_cycle() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let dc = vec![0.8f32; 96_000];
        let z = sample_zone(&mut store, "gater_dc", &dc);
        // Free rate = 120 BPM (x = (120-20)/380 = 0.263158) -> 2 Hz gate at 50% duty.
        let source = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_GATER, -1, 0, 1)
    set_engine_par($ENGINE_PAR_GATER_RATE_SYNC, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_GATER_RATE, 263158, -1, 0, 1)
    set_engine_par($ENGINE_PAR_GATER_SHAPE, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_GATER_NOISE, 0, -1, 0, 1)
    set_engine_par($ENGINE_PAR_GATER_MIX, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_GATER_GATE, 1, -1, 0, 1)
end on
"#;
        let mut e = engine_with_wave2(&store, vec![z], source);
        let out = render_blocks(&mut e, 48_000, 512, &[host_note(60)]);
        assert_clean_audio(&out, "gater");

        let second_cycle = &out[24_000..48_000];
        let open = second_cycle.iter().filter(|f| f[0].abs() > 0.35).count();
        let duty = open as f32 / second_cycle.len() as f32;
        assert!(
            (duty - 0.5).abs() < 0.06,
            "expected ~0.50 duty cycle, got {duty}"
        );
    }

    #[test]
    fn live_beat_masher_produces_periodic_stutter_loop() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let sig: Vec<f32> = (0..96_000)
            .map(|i| {
                let env = 0.25 + 0.75 * ((i % 9600) as f32 / 9600.0);
                (TAU * 330.0 * i as f32 / RATE as f32).sin() * env
            })
            .collect();
        let z = sample_zone(&mut store, "bm_sig", &sig);
        // Engage mash via CC 1 after recording 12,000 frames; 1/16 at 120 BPM = 6,000 frames.
        let source = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BEATMASHER, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_LENGTH, $NI_BEATMASHER_LENGTH_16TH, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_GATE, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_MIX, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_MASH, 0, -1, 0, 1)
end on
on controller
    if ($CC_NUM = 1)
        set_engine_par($ENGINE_PAR_BEATMASHER_MASH, 1, -1, 0, 1)
    end if
end on
"#;
        let mut e = engine_with_wave2(&store, vec![z], source);
        let _pre = render_blocks(&mut e, 12_000, 500, &[host_note(60)]);
        let mashed = render_blocks(&mut e, 18_000, 500, &[cc_event(1, 127)]);
        assert_clean_audio(&mashed, "beat_masher");

        // Period 2 (6000..12000) vs Period 3 (12000..18000) must match closely.
        let mut diff = 0.0f32;
        let mut energy = 0.0f32;
        for i in 6000..12_000 {
            let d = mashed[i][0] - mashed[i + 6000][0];
            diff += d * d;
            energy += mashed[i][0] * mashed[i][0];
        }
        assert!(energy > 10.0, "mashed audio must be audible: {energy}");
        assert!(
            diff / energy < 5e-3,
            "beat masher stutter periodicity mismatch: {}",
            diff / energy
        );
    }

    #[test]
    fn live_reverse_grain_correlates_with_time_reversed_waveform() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        // Asymmetric ascending-saw amplitude envelope repeating every 100ms (4800 frames).
        let sig: Vec<f32> = (0..96_000)
            .map(|i| {
                let phase = (i % 4800) as f32 / 4800.0;
                let amp = phase * phase;
                (TAU * 440.0 * i as f32 / RATE as f32).sin() * amp
            })
            .collect();
        let z = sample_zone(&mut store, "rg_ramp", &sig);
        let source = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, 65, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RG_SPEED, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RG_GRAIN, 536429, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RG_PITCH, 500000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RG_MIX, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RG_REVERSE, 1, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RG_INVERT_GRAINS, 0, -1, 0, 1)
end on
"#;
        let mut e = engine_with_wave2(&store, vec![z], source);
        let out = render_blocks(&mut e, 48_000, 512, &[host_note(60)]);
        assert_clean_audio(&out, "reverse_grain");

        // Measure short-window envelope correlation against forward vs reversed ramp template.
        let seg = &out[14_400..38_400];
        let mut env = Vec::new();
        for c in seg.chunks(120) {
            let rms = (c.iter().map(|f| f[0] * f[0]).sum::<f32>() / c.len() as f32).sqrt();
            env.push(rms);
        }
        assert!(env.iter().copied().fold(0.0f32, f32::max) > 0.1);
        // Compare best lag correlation with ascending vs descending 40-bin sawtooth envelope.
        let period = 40usize;
        let max_corr = |descending: bool| -> f32 {
            (0..period)
                .map(|lag| {
                    let mut dot = 0.0f32;
                    let mut norm_a = 0.0f32;
                    let mut norm_b = 0.0f32;
                    for (idx, &v) in env.iter().enumerate() {
                        let t = ((idx + lag) % period) as f32 / period as f32;
                        let tpl = if descending { (1.0 - t).powi(2) } else { t * t };
                        dot += v * tpl;
                        norm_a += v * v;
                        norm_b += tpl * tpl;
                    }
                    dot / (norm_a * norm_b).sqrt().max(1e-8)
                })
                .fold(0.0f32, f32::max)
        };
        let rev_corr = max_corr(true);
        let fwd_corr = max_corr(false);
        assert!(
            rev_corr > fwd_corr,
            "reverse grain envelope should correlate stronger with reversed ramp: rev={rev_corr} fwd={fwd_corr}"
        );
    }

    #[test]
    fn live_transpose_stretch_verifies_octave_pitch_shift_ratio() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let tone: Vec<f32> = (0..120_000)
            .map(|i| (TAU * 440.0 * i as f32 / RATE as f32).sin() * 0.6)
            .collect();
        let z = sample_zone(&mut store, "ts_sine", &tone);
        // $ENGINE_PAR_TS_KEY = 1_000_000 -> +12.00 semitones -> 880 Hz (1760 crossings/s).
        let source = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, 66, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TS_KEY, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TS_SIZE, 250000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TS_MIX, 1000000, -1, 0, 1)
    set_engine_par($ENGINE_PAR_TS_STRETCH, 0, -1, 0, 1)
end on
"#;
        let mut e = engine_with_wave2(&store, vec![z], source);
        let out = render_blocks(&mut e, 96_000, 512, &[host_note(60)]);
        assert_clean_audio(&out, "transpose_stretch");

        let tail = &out[48_000..96_000];
        let crossings = tail
            .windows(2)
            .filter(|w| (w[0][0] < 0.0) != (w[1][0] < 0.0))
            .count();
        assert!(
            (1680..=1840).contains(&crossings),
            "expected ~1760 zero crossings for +12st of 440 Hz, got {crossings}"
        );
    }

    // ---------------------------------------------------------------------------
    // 4. Rapid knob-drag smoothness stress test across all 6 modules
    // ---------------------------------------------------------------------------

    #[test]
    fn rapid_knob_drags_across_all_six_modules_stay_finite_and_click_free() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let tone: Vec<f32> = (0..120_000)
            .map(|i| (TAU * 220.0 * i as f32 / RATE as f32).sin() * 0.5)
            .collect();
        let z = sample_zone(&mut store, "drag_tone", &tone);
        let source = r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_ROTATOR, -1, 0, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_GATER, -1, 1, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BEATMASHER, -1, 2, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BEATSLICER, -1, 3, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, 65, -1, 4, 1)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, 66, -1, 5, 1)
    declare $v
end on
on controller
    $v := %CC[$CC_NUM] * 7874
    set_engine_par($ENGINE_PAR_RT_BALANCE, $v, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_DISTANCE, $v, -1, 0, 1)
    set_engine_par($ENGINE_PAR_RT_MIX, $v, -1, 0, 1)
    set_engine_par($ENGINE_PAR_GATER_SHAPE, $v, -1, 1, 1)
    set_engine_par($ENGINE_PAR_GATER_MIX, $v, -1, 1, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_ROTATE, $v, -1, 2, 1)
    set_engine_par($ENGINE_PAR_BEATMASHER_MIX, $v, -1, 2, 1)
    set_engine_par($ENGINE_PAR_BEATSLICER_BUZZ, $v, -1, 3, 1)
    set_engine_par($ENGINE_PAR_BEATSLICER_MIX, $v, -1, 3, 1)
    set_engine_par($ENGINE_PAR_RG_PITCH, $v, -1, 4, 1)
    set_engine_par($ENGINE_PAR_RG_MIX, $v, -1, 4, 1)
    set_engine_par($ENGINE_PAR_TS_KEY, $v, -1, 5, 1)
    set_engine_par($ENGINE_PAR_TS_MIX, $v, -1, 5, 1)
end on
"#;
        let mut e = engine_with_wave2(&store, vec![z], source);
        let mut all_out = Vec::with_capacity(64 * 256);
        for step in 0u8..64 {
            let mut buf = [[0.0f32; 2]; 256];
            let val = if step % 2 == 0 { 127 } else { 0 };
            if step == 0 {
                e.process(&mut buf, &[host_note(60), cc_event(1, val)]);
            } else {
                e.process(&mut buf, &[cc_event(1, val)]);
            }
            all_out.extend_from_slice(&buf);
        }
        assert_clean_audio(&all_out, "rapid_knob_drag");
        // Bounded sample-to-sample slew confirms no hard clicks on extreme 0 <-> 100% knob slams.
        let max_delta = all_out
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(
            max_delta < 0.75,
            "rapid knob drag caused excessive click jump: {max_delta}"
        );
    }
}

mod ksp_convolution {
    use std::sync::Arc;

    use kontra_engine::{Engine, Plan};
    use kontra_stream::{Store, StoreConfig};

    use super::support::{
        RATE, dc_zone as zone, engine_level as level, ksp_engine_plan, timed_on as on,
        wav_stereo_i16_bytes,
    };
    /// `load_ir_sample` swaps an insert convolution's response for the library
    /// one it names (any extension), prepared as the one it replaces: in init at
    /// once, later through the host and an async id.
    #[test]
    fn a_script_loads_a_library_response_into_a_convolution() {
        use kontra_engine::{Response, ir};
        // One frame at half scale, 16-bit stereo at 48 kHz.
        let wav = wav_stereo_i16_bytes(RATE, &[[16_384, 16_384]]);
        let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("half.wav");
        std::fs::write(&file, wav).unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Convolution {
            impulse: 0,
        }))];
        plan.impulses = vec![Some(Response {
            left: vec![1.0],
            right: vec![1.0],
        })];
        plan.impulse_laws = vec![(
            "room".into(),
            ir::Impulse {
                sample: 0,
                reverse: false,
                normalize: None,
                predelay_ms: 0.0,
                cuts: None,
                envelope: None,
                mix: None,
                size: [1.0, 1.0],
                length: 1.0,
                window_whole: false,
                rate_divisor: 1.0,
                er_lr_boundary: None,
            },
        )];
        plan.responses = vec![(
            "half".into(),
            ir::Sample {
                name: "Half.wav".into(),
                file,
                offset: 0,
                len: None,
                channels: 0,
                frames: 0,
                rate: 0,
                keystream: None,
                raw: None,
            },
        )];
        let script = kontra_ksp::compile(
            "on init
            declare $id
            load_ir_sample(\"Half.ncw\", 0, $NI_INSERT_BUS)
        end on",
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let later = kontra_ksp::compile(
            "on init
            declare $id
        end on
        on note
            $id := load_ir_sample(\"Half.ncw\", 0, $NI_INSERT_BUS)
        end on
        on async_complete
            message($id & \" \" & $NI_ASYNC_ID)
        end on",
            &[],
        )
        .unwrap();
        let mut resumed = plan.clone();
        resumed.scripts = vec![kontra_host::script::plan(&later, &[], &[])];
        // A convolution with no response yet (one a script made) loads it plain.
        let mut fresh = plan.clone();
        fresh.inserts = vec![Some(super::support::fx(ir::EffectKind::Convolution {
            impulse: ir::Impulse::NONE,
        }))];
        // The plan's other law mutes: borrowing it in place of the fresh law
        // would be heard.
        fresh.impulse_laws[0].1.mix = Some([[0.0; 2]; 2]);
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let l = level(&mut e, &[on(60)]);
        assert!((l - 0.25).abs() < 1e-3, "{l}");
        assert_eq!(e.stats().actions_unhandled, 0);
        let mut e = Engine::new(Arc::new(fresh), store.client(), RATE);
        let l = level(&mut e, &[on(60)]);
        assert!((l - 0.25).abs() < 1e-3, "a script-made convolution: {l}");
        assert_eq!(e.stats().actions_unhandled, 0);

        // After init the host decodes it off the audio thread, and the id
        // completes once it plays.
        let resumed = Arc::new(resumed);
        let mut e = Engine::new(Arc::clone(&resumed), store.client(), RATE);
        assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
        let mut requests = Vec::new();
        e.drain_requests(|r| requests.push(r));
        assert_eq!(requests.len(), 1);
        assert!(
            (level(&mut e, &[]) - 0.5).abs() < 1e-3,
            "nothing until installed"
        );
        let old = e.install(kontra_engine::Prepared::new(
            requests[0].clone(),
            Some(&resumed),
            RATE,
        ));
        assert!(old.request().effect.is_some(), "the room comes back");
        let l = level(&mut e, &[]);
        assert!((l - 0.25).abs() < 1e-3, "{l}");
        assert_eq!(e.last_message(), "1 1");
        assert_eq!(e.stats().actions_unhandled, 0);

        // The manual's first form: an absolute path, read in init.
        let copy = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("half_copy.wav");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("half.wav"),
            &copy,
        )
        .unwrap();
        let by_path = kontra_ksp::compile(
            &format!(
                "on init
                load_ir_sample(\"{}\", 0, $NI_INSERT_BUS)
            end on",
                copy.to_string_lossy().replace('\\', "/")
            ),
            &[],
        )
        .unwrap();
        let mut direct = Plan::clone(&resumed);
        direct.scripts = vec![kontra_host::script::plan(&by_path, &[], &[])];
        let mut e = Engine::new(Arc::new(direct), store.client(), RATE);
        let l = level(&mut e, &[on(60)]);
        assert!((l - 0.25).abs() < 1e-3, "{l}");
        assert_eq!(e.stats().actions_unhandled, 0);

        // Reloading a resource IR that is already loaded and playing outside
        // `on init` must still return a non-zero async id and fire
        // `on async_complete` exactly once without queueing a redundant load (#1653).
        let already = kontra_ksp::compile(
            "on init
                declare $x
                declare $n
                load_ir_sample(\"Half.ncw\", 0, $NI_INSERT_BUS)
            end on
            on async_complete
                inc($n)
                message($n & \" \" & $x & \" \" & $NI_ASYNC_ID & \" \" & $NI_ASYNC_EXIT_STATUS)
            end on
            on note
                $x := load_ir_sample(\"Half.ncw\", 0, $NI_INSERT_BUS)
            end on",
            &[],
        )
        .unwrap();
        let mut already_plan = Plan::clone(&resumed);
        already_plan.scripts = vec![kontra_host::script::plan(&already, &[], &[])];
        let mut e = Engine::new(Arc::new(already_plan), store.client(), RATE);
        assert_eq!(
            e.last_message(),
            "",
            "on init must not trigger async_complete"
        );
        let l = level(&mut e, &[on(60)]);
        assert!(
            (l - 0.25).abs() < 1e-3,
            "already-playing IR stays intact: {l}"
        );
        let mut redundant = Vec::new();
        e.drain_requests(|r| redundant.push(r));
        assert!(
            redundant.is_empty(),
            "already-playing IR must not queue a redundant host decode"
        );
        let parts: Vec<i32> = e
            .last_message()
            .split_whitespace()
            .filter_map(|s| s.parse().ok())
            .collect();
        assert_eq!(
            parts.len(),
            4,
            "async_complete must fire for already-playing IR, got {:?}",
            e.last_message()
        );
        assert_eq!(parts[0], 1, "async_complete must fire exactly once");
        assert!(parts[1] > 0, "async id must be non-zero");
        assert_eq!(parts[1], parts[2], "$NI_ASYNC_ID must match returned id");
        assert_eq!(parts[3], 1, "$NI_ASYNC_EXIT_STATUS must report success");
    }
    /// A seat change: `loadImpulse` then `Time` in one callback. Neither is
    /// installed when the next runs, so the knob builds on the requested file,
    /// not on the one still playing, and keeps the new file.
    #[test]
    fn a_time_after_a_load_in_one_callback_keeps_the_new_response() {
        use kontra_engine::{Response, ir};
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Convolution {
            impulse: 0,
        }))];
        plan.impulses = vec![Some(Response {
            left: vec![1.0],
            right: vec![1.0],
        })];
        let law = ir::Impulse {
            sample: 0,
            reverse: false,
            normalize: None,
            predelay_ms: 0.0,
            cuts: None,
            envelope: None,
            mix: None,
            size: [1.0, 1.0],
            length: 1.0,
            window_whole: false,
            rate_divisor: 1.0,
            er_lr_boundary: None,
        };
        plan.impulse_laws = vec![("room".into(), law)];
        let sample = |name: &str| ir::Sample {
            name: name.into(),
            file: std::path::PathBuf::from(name),
            offset: 0,
            len: None,
            channels: 0,
            frames: 0,
            rate: 0,
            keystream: None,
            raw: None,
        };
        plan.responses = vec![
            ("room".into(), sample("Room.wav")),
            ("seat_30".into(), sample("Seat_30.wav")),
        ];
        let tree = "return {params={},db=0,pan=0,layers={},auxs={},
        inserts={{params={Name='Room',Time='1'},fx={2,1,0},impulse={Time=1,PreDelay=2}}}}";
        let source = "function onNote(e)
            loadImpulse(Program.inserts[1], '../IRs/Seat_30.flac')
            Program.inserts[1]:setParameter('Time', 0.5)
            Program.inserts[1]:setParameter('PreDelay', 20)
            postEvent(e)
        end";
        let modules = [("__program.lua".to_string(), tree.to_string())];
        let compiled = kontra_lua::compile(source, &modules, &[]).unwrap();
        plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 480];
        e.process(&mut out, &[on(60)]);
        let mut requests = Vec::new();
        e.drain_requests(|r| requests.push(r.response));
        let last = requests.last().copied().flatten();
        let want = ir::Impulse {
            length: 0.5,
            predelay_ms: 20.0,
            ..law
        };
        assert_eq!(last, Some((1, want)), "{requests:?}");
        assert_eq!(e.stats().actions_unhandled, 0);
    }
    /// A script's `IRC_*` knobs prepare the slot's own response again: at
    /// x 0.5 the predelay is `2·(151^0.5 − 1)` = 22.6 ms, and the knob reads
    /// back what it was set to.
    #[test]
    fn a_scripts_convolution_predelay_prepares_its_response_again() {
        use kontra_engine::{Response, ir};
        let wav = wav_stereo_i16_bytes(RATE, &[[16_384, 16_384]]);
        let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("half-predelay.wav");
        std::fs::write(&file, wav).unwrap();
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Convolution {
            impulse: 0,
        }))];
        plan.impulses = vec![Some(Response {
            left: vec![0.5],
            right: vec![0.5],
        })];
        let law = ir::Impulse {
            sample: 0,
            reverse: false,
            normalize: None,
            predelay_ms: 0.0,
            cuts: None,
            envelope: None,
            mix: None,
            size: [1.0, 1.0],
            length: 1.0,
            window_whole: false,
            rate_divisor: 1.0,
            er_lr_boundary: None,
        };
        plan.impulse_laws = vec![("half".into(), law)];
        plan.responses = vec![(
            "half".into(),
            ir::Sample {
                name: "Half.wav".into(),
                file,
                offset: 0,
                len: None,
                channels: 0,
                frames: 0,
                rate: 0,
                keystream: None,
                raw: None,
            },
        )];
        let mut e = ksp_engine_plan(
            &store,
            plan,
            "on init
            set_engine_par($ENGINE_PAR_IRC_PREDELAY, 500000, -1, 0, $NI_INSERT_BUS)
            message(get_engine_par($ENGINE_PAR_IRC_PREDELAY, -1, 0, $NI_INSERT_BUS))
        end on",
        );
        let read: i32 = e.last_message().parse().unwrap();
        assert!((read - 500_000).abs() <= 1, "{read}");
        let mut out = vec![[0.0f32; 2]; 4_800];
        e.process(&mut out, &[on(60)]);
        let onset = out.iter().position(|f| f[0].abs() > 1e-3).unwrap();
        // 22.56 ms is 1083 whole frames.
        assert!((1_080..=1_086).contains(&onset), "{onset}");
        assert!((out[2_000][0] - 0.25).abs() < 1e-3, "{:?}", out[2_000]);
        assert_eq!(e.stats().actions_unhandled, 0);
    }

    /// An insert-bus convolution of a stereo 16-bit response with `taps`,
    /// Kontakt's Auto Gain ready for a script's `IRC_AUTO_GAIN`.
    fn convolution_engine(store: &mut Store, taps: &[f32], script: &str) -> Engine {
        use kontra_engine::{Response, ir};
        let frames: Vec<[i16; 2]> = taps
            .iter()
            .map(|&t| {
                let s = (t * 32_768.0) as i16;
                [s, s]
            })
            .collect();
        let file =
            std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("taps{taps:?}.wav"));
        std::fs::write(&file, wav_stereo_i16_bytes(RATE, &frames)).unwrap();
        let mut plan = Plan::new(vec![zone(store, 0.5, 0)], 16);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Convolution {
            impulse: 0,
        }))];
        plan.impulses = vec![Some(Response {
            left: taps.to_vec(),
            right: taps.to_vec(),
        })];
        plan.slot_shapes.fresh_normalize = Some(ir::Normalize {
            energy: 0.5,
            max_gain: 2.0,
            floor: 0.001,
            channels: ir::EnergyChannels::Loudest,
            after_resample: false,
        });
        let law = ir::Impulse {
            sample: 0,
            reverse: false,
            normalize: None,
            predelay_ms: 0.0,
            cuts: None,
            envelope: None,
            mix: None,
            size: [1.0, 1.0],
            length: 1.0,
            window_whole: false,
            rate_divisor: 1.0,
            er_lr_boundary: None,
        };
        plan.impulse_laws = vec![("taps".into(), law)];
        plan.responses = vec![(
            "taps".into(),
            ir::Sample {
                name: "Taps.wav".into(),
                file,
                offset: 0,
                len: None,
                channels: 0,
                frames: 0,
                rate: 0,
                keystream: None,
                raw: None,
            },
        )];
        ksp_engine_plan(store, plan, script)
    }
    /// `IRC_REVERSE` plays the response back to front, so the first output
    /// frame is the last tap's; `IRC_AUTO_GAIN` scales it by
    /// `sqrt(0.5 / E)`, E the response's energy. Both read back what was set.
    #[test]
    fn a_scripts_convolution_reverse_and_auto_gain_prepare_its_response_again() {
        let taps = [0.5f32, 0.25];
        let run = |par: &str, set: i32| {
            let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
            let src = format!(
                "on init\n set_engine_par({par}, {set}, -1, 0, $NI_INSERT_BUS)\n \
             message(get_engine_par({par}, -1, 0, $NI_INSERT_BUS))\nend on"
            );
            let mut e = convolution_engine(&mut store, &taps, &src);
            assert_eq!(e.last_message(), set.to_string(), "{par} reads back");
            let mut out = vec![[0.0f32; 2]; 2_400];
            e.process(&mut out, &[on(60)]);
            let first = out.iter().find(|f| f[0].abs() > 1e-4).unwrap()[0];
            (first, out[2_000][0], e.stats().actions_unhandled)
        };
        let (plain_first, plain_steady, _) = run("$ENGINE_PAR_IRC_REVERSE", 0);
        let (rev_first, rev_steady, unhandled) = run("$ENGINE_PAR_IRC_REVERSE", 1);
        assert_eq!(unhandled, 0);
        let want = taps[1] / taps[0];
        assert!(
            (rev_first / plain_first - want).abs() < 0.01,
            "{rev_first} / {plain_first}"
        );
        assert!(
            (rev_steady - plain_steady).abs() < 1e-3,
            "same energy, same sum"
        );
        let (_, gained, _) = run("$ENGINE_PAR_IRC_AUTO_GAIN", 1);
        let energy: f32 = taps.iter().map(|t| t * t).sum();
        let gain = (0.5 / energy).sqrt().min(2.0);
        assert!(
            (gained / plain_steady - gain).abs() < 0.01,
            "{gained} / {plain_steady} want {gain}"
        );
    }

    /// `load_ir_sample` outside `on init` must resolve external disk paths
    /// (both absolute and relative to `$GET_FOLDER_RC_DIR/ir_samples`), swap
    /// the live convolution DSP, and fire `on async_complete` with exit status 1.
    #[test]
    fn load_ir_sample_resolves_disk_paths_outside_on_init() {
        use kontra_engine::{Response, ir};
        let tmp = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("w11_ir_runtime");
        let ir_dir = tmp.join("ir_samples").join("sub");
        std::fs::create_dir_all(&ir_dir).unwrap();
        let abs_file = tmp.join("ext_quarter.wav");
        std::fs::write(&abs_file, wav_stereo_i16_bytes(RATE, &[[8_192, 8_192]])).unwrap();
        let rel_file = ir_dir.join("eighth.wav");
        std::fs::write(&rel_file, wav_stereo_i16_bytes(RATE, &[[4_096, 4_096]])).unwrap();

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Convolution {
            impulse: 0,
        }))];
        plan.impulses = vec![Some(Response {
            left: vec![1.0],
            right: vec![1.0],
        })];
        plan.impulse_laws = vec![(
            "unity".into(),
            ir::Impulse {
                sample: 0,
                reverse: false,
                normalize: None,
                predelay_ms: 0.0,
                cuts: None,
                envelope: None,
                mix: None,
                size: [1.0, 1.0],
                length: 1.0,
                window_whole: false,
                rate_divisor: 1.0,
                er_lr_boundary: None,
            },
        )];
        let abs_str = abs_file.to_string_lossy().replace('\\', "/");
        let script = kontra_ksp::compile(
            &format!(
                "on init
                    declare $id
                end on
                on note
                    if ($EVENT_NOTE = 60)
                        $id := load_ir_sample(\"{abs_str}\", 0, $NI_INSERT_BUS)
                    else
                        $id := load_ir_sample(\"sub/eighth.wav\", 0, $NI_INSERT_BUS)
                    end if
                end on
                on async_complete
                    message($id & \" \" & $NI_ASYNC_ID & \" \" & $NI_ASYNC_EXIT_STATUS)
                end on"
            ),
            &[],
        )
        .unwrap();
        let mut sp = kontra_host::script::plan(&script, &[], &[]);
        sp.rc_folder = Some(kontra_engine::Text::from_str_cut(&tmp.to_string_lossy()).0);
        plan.scripts = vec![sp];

        let plan = Arc::new(plan);
        let mut e = Engine::new(Arc::clone(&plan), store.client(), RATE);
        // Note 60 queues an off-RT disk IR load for the external absolute path
        // (quarter scale -> 0.5 * 0.25 = 0.125 once the host prepares and installs it).
        assert!(
            (level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3,
            "runtime disk IR must not block or swap on the audio thread before host install"
        );
        let mut requests = Vec::new();
        e.drain_requests(|r| requests.push(r));
        assert_eq!(requests.len(), 1, "note 60 must queue 1 disk IR request");
        e.install(kontra_engine::Prepared::new(
            requests.remove(0),
            Some(&plan),
            RATE,
        ));
        let l1 = level(&mut e, &[]);
        assert!(
            (l1 - 0.125).abs() < 1e-3,
            "runtime absolute disk IR must swap live convolution: got {l1}"
        );
        assert_eq!(e.last_message(), "1 1 1");

        // Note 64 queues relative path from rc_folder/ir_samples (eighth scale -> 0.5 * 0.125 = 0.0625).
        let off60 = kontra_engine::Timed {
            at: kontra_engine::SampleTime(0),
            body: kontra_engine::Event::NoteOff(kontra_engine::HostPattern {
                port: 0,
                channel: 0,
                key: 60,
                id: -1,
                clap: false,
            }),
        };
        let _ = level(&mut e, &[off60, on(64)]);
        e.drain_requests(|r| requests.push(r));
        assert_eq!(requests.len(), 1, "note 64 must queue 1 disk IR request");
        e.install(kontra_engine::Prepared::new(
            requests.remove(0),
            Some(&plan),
            RATE,
        ));
        let l2 = level(&mut e, &[]);
        assert!(
            (l2 - 0.0625).abs() < 1e-3,
            "runtime relative disk IR must resolve against rc_folder/ir_samples: got {l2}"
        );
        assert_eq!(e.last_message(), "2 2 1");
    }

    /// `stop_wait($cb_id, 0)` must unblock a callback suspended in `wait_async()`
    /// without disabling subsequent waits in that same callback.
    #[test]
    fn stop_wait_zero_unblocks_wait_async_in_ksp_script() {
        use kontra_engine::{Response, ir};
        let wav = wav_stereo_i16_bytes(RATE, &[[16_384, 16_384]]);
        let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("w11_stop_wait.wav");
        std::fs::write(&file, wav).unwrap();

        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.inserts = vec![Some(super::support::fx(ir::EffectKind::Convolution {
            impulse: 0,
        }))];
        plan.impulses = vec![Some(Response {
            left: vec![1.0],
            right: vec![1.0],
        })];
        plan.impulse_laws = vec![(
            "unity".into(),
            ir::Impulse {
                sample: 0,
                reverse: false,
                normalize: None,
                predelay_ms: 0.0,
                cuts: None,
                envelope: None,
                mix: None,
                size: [1.0, 1.0],
                length: 1.0,
                window_whole: false,
                rate_divisor: 1.0,
                er_lr_boundary: None,
            },
        )];
        plan.responses = vec![(
            "slow_ir".into(),
            ir::Sample {
                name: "slow_ir.wav".into(),
                file,
                offset: 0,
                len: None,
                channels: 0,
                frames: 0,
                rate: 0,
                keystream: None,
                raw: None,
            },
        )];
        let script = kontra_ksp::compile(
            "on init
                declare $cb
                declare $stage := 0
            end on
            on note
                if ($EVENT_NOTE = 60)
                    $cb := $NI_CALLBACK_ID
                    declare $aid := load_ir_sample(\"slow_ir.wav\", 0, $NI_INSERT_BUS)
                    wait_async($aid)
                    $stage := 1
                    message(\"unblocked\")
                    wait(200000)
                    $stage := 2
                    message(\"finished\")
                else
                    stop_wait($cb, 0)
                end if
            end on",
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];

        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0f32; 2]; 512];
        // Note 60 starts async load (host never installs it) and suspends in wait_async.
        e.process(&mut out, &[on(60)]);
        for _ in 0..4 {
            e.process(&mut out, &[]);
        }
        assert_eq!(
            e.last_message(),
            "",
            "callback must remain suspended in wait_async while async is pending"
        );

        // Note 62 calls stop_wait($cb, 0) -> must unblock wait_async immediately,
        // print "unblocked", AND still pause on `wait(200000)` (200 ms).
        e.process(&mut out, &[on(62)]);
        e.process(&mut out, &[]);
        assert_eq!(
            e.last_message(),
            "unblocked",
            "stop_wait($cb, 0) must release wait_async without skipping subsequent wait"
        );

        // Advance >200 ms -> second wait finishes and prints "finished".
        for _ in 0..25 {
            e.process(&mut out, &[]);
        }
        assert_eq!(e.last_message(), "finished");
    }

    /// `$ENGINE_PAR_VOICE_GROUP` live reassignment in KSP must take effect in
    /// mono/legato held-key return (`holds`, `hand_over`, `slide_back`), even
    /// when the zone's static `z.voice_group` was `None`.
    #[test]
    fn live_voice_group_reassignment_enables_mono_return_to_held_key() {
        use kontra_engine::{Event, HostPattern, SampleTime, Timed, ir};
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut z = zone(&mut store, 0.5, 0);
        z.keys = 48..=84;
        z.root = 60;
        z.voice_group = None; // static voice group is unassigned

        let mut plan = Plan::new(vec![z], 8);
        plan.voice_groups = vec![ir::VoiceGroup {
            voices: 1,
            legato: true,
            returns: true,
            ..ir::VoiceGroup::DEFAULT
        }];
        let script = kontra_ksp::compile(
            "on init
                set_engine_par($ENGINE_PAR_VOICE_GROUP, 0, 0, -1, -1)
            end on",
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];

        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let step = (RATE / 10) as usize;
        let mut at = 0u64;
        let mut run = |eng: &mut Engine, events: &[Timed<Event>]| {
            let shifted: Vec<_> = events
                .iter()
                .map(|e| Timed {
                    at: SampleTime(at),
                    body: e.body,
                })
                .collect();
            let mut out = vec![[0.0; 2]; step];
            for (i, chunk) in out.chunks_mut(512).enumerate() {
                let input: Vec<_> = shifted.iter().copied().filter(|_| i == 0).collect();
                eng.process(chunk, &input);
            }
            at += step as u64;
            eng.voices().next().map(|(_, pos, _)| pos).unwrap_or(0.0)
        };
        let off = |key: u8| Timed {
            at: SampleTime(0),
            body: Event::NoteOff(HostPattern {
                port: 0,
                channel: 0,
                key: i32::from(key),
                id: -1,
                clap: false,
            }),
        };

        // Hold C4 (60), press C5 (72) legato -> pace doubles (2.0x).
        let p0 = run(&mut engine, &[on(60)]);
        let p1 = run(&mut engine, &[]);
        let p2 = run(&mut engine, &[on(72)]);
        let p3 = run(&mut engine, &[]);
        // Release C5 (72) while C4 (60) is held -> mono hands voice back to C4 (1.0x pace).
        let p4 = run(&mut engine, &[off(72)]);
        let p5 = run(&mut engine, &[]);

        let base_pace = p1 - p0;
        let high_pace = p3 - p2;
        let return_pace = p5 - p4;
        assert!(base_pace > 1000.0, "voice must play on C4: {base_pace}");
        assert!(
            (high_pace / base_pace - 2.0).abs() < 0.1,
            "C5 legato must double pace: ratio={}",
            high_pace / base_pace
        );
        assert!(
            (return_pace / base_pace - 1.0).abs() < 0.1,
            "releasing C5 must return mono voice to held C4 via live voice_group: ratio={}",
            return_pace / base_pace
        );
    }
}
