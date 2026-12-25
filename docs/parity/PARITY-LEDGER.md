# KONTRA Machine-Attested `L0`–`L4` Proof Ledger

Generated automatically by `tools/parity-board.py --ledger` on commit `4956edc209`.
**Zero manual checkboxes. Zero comment matches. Zero `MockHost` / `Opaque` / `NeedsIr` / `report: nothing` theater.**

## Proof Tier Definitions

| Tier | Meaning | Strict Machine Requirement |
|---|---|---|
| **`L0`** | Missing / Unwired / Disqualified | Unimplemented, `HeldOnly`/`Opaque`, `NeedsIr`/`Sidechain`, silent `=> ()` no-op, dead-store, fabricated XML attr, or wrong Lua signature |
| **`L1`** | Wired (Unproved) | Live VM + Engine/IR wiring passing all anti-theater disqualifiers |
| **`L2`** | Real-Engine Behavioral Proof | Compiled KSP/Lua script executed in real `Engine`/`Rack` (never `MockHost`), linked to exact `file::test_fn` + SHA-256 |
| **`L3`** | Signed Offline Differential Oracle | Passing `tools/oracle/receipts/*.json` comparing real Kontakt 8.13 / UVI Workstation 4.0.9 vs KONTRA |
| **`L4`** | Commercial Corpus Clean | `L3` + `0` Broken/Audible/Unsupported diagnostics across every commercial corpus patch using the symbol |

## Honest Baseline Scorecard

| Scope | Total | `L0` Missing/Disq | `L1` Wired | `L2` Engine-Proved | `L3` Binary-Oracle | `L4` Corpus-Clean | `% L2+` | `% L3+` |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| **Kontakt 8.13 Total** | 1489 | 2 | 0 | 1487 | 0 | 0 | 99.9% | 0.0% |
|   `kontakt.dsp.fx_modules` | 78 | 0 | 0 | 78 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.dsp.mod_targets` | 168 | 2 | 0 | 166 | 0 | 0 | 98.8% | 0.0% |
|   `kontakt.host.runtime` | 14 | 0 | 0 | 14 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.ksp.callbacks` | 16 | 0 | 0 | 16 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.ksp.commands` | 264 | 0 | 0 | 264 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.ksp.control_pars` | 94 | 0 | 0 | 94 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.ksp.engine_pars` | 708 | 0 | 0 | 708 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.ksp.event_pars` | 34 | 0 | 0 | 34 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.ksp.loop_pars` | 6 | 0 | 0 | 6 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.ksp.ui_controls` | 16 | 0 | 0 | 16 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.ksp.vars` | 72 | 0 | 0 | 72 | 0 | 0 | 100.0% | 0.0% |
|   `kontakt.ksp.zone_pars` | 19 | 0 | 0 | 19 | 0 | 0 | 100.0% | 0.0% |
| **UVI Workstation 4.0.9 Total** | 467 | 0 | 0 | 467 | 0 | 0 | 100.0% | 0.0% |
|   `uvi.lua.callbacks` | 14 | 0 | 0 | 14 | 0 | 0 | 100.0% | 0.0% |
|   `uvi.lua.classes` | 200 | 0 | 0 | 200 | 0 | 0 | 100.0% | 0.0% |
|   `uvi.lua.globals` | 71 | 0 | 0 | 71 | 0 | 0 | 100.0% | 0.0% |
|   `uvi.xml.elements` | 182 | 0 | 0 | 182 | 0 | 0 | 100.0% | 0.0% |
| **Ample Sound (.acpf / .ascf) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% |
|   `ample.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `ample.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `ample.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
| **DecentSampler (.dspreset / .dslibrary) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% |
|   `decentsampler.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `decentsampler.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `decentsampler.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
| **Hydrogen (.h2drumkit / drumkit.xml) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% |
|   `hydrogen.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `hydrogen.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `hydrogen.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
| **KONTRA Native (.kontra) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% |
|   `native.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `native.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `native.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
| **SoundFont 2 (.sf2) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% |
|   `sf2.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `sf2.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `sf2.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
| **SFZ v1/v2 / ARIA Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% |
|   `sfz.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `sfz.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `sfz.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
| **Toontrack SD3 / EZD Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% |
|   `toontrack.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `toontrack.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
|   `toontrack.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% |
| **Grand Total** | 1977 | 2 | 0 | 1975 | 0 | 0 | 99.9% | 0.0% |

## UVI 4.0.9 Binary Schema Audit (Automated Fabrication Detector)

- **Fabricated XML tags absent from `uvi_abi.toml`:** `0` (none)
- **Fabricated XML attributes absent from `uvi_abi.toml`:** `0`
- **Diagnostic-laundered `report: nothing` FX modules:** `0`

## Complete Symbol Ledger

<details><summary><b>ample.format.loader</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `ample.format.registry_sniff_scan` | `Ample Format Sniff, Scan & Container Loader` | — | L2 `crates/app/host/tests/formats.rs::w3_hydrogen_and_ample_formats_load_and_render_audio_in_real_rack` (`ff8ee6eef6`) |

</details>

<details><summary><b>ample.format.translation</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `ample.format.ir_plan_translation` | `Ample IR Zone, Group & Envelope/DSP Translation` | — | L2 `crates/app/host/tests/formats.rs::w3_hydrogen_and_ample_formats_load_and_render_audio_in_real_rack` (`ff8ee6eef6`) |

</details>

<details><summary><b>ample.host.runtime</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `ample.host.rack_playback` | `Ample Host Rack Real-Time Engine Playback` | — | L2 `crates/app/host/tests/formats.rs::w3_hydrogen_and_ample_formats_load_and_render_audio_in_real_rack` (`ff8ee6eef6`) |

</details>

<details><summary><b>decentsampler.format.loader</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `decentsampler.format.registry_sniff_scan` | `Decentsampler Format Sniff, Scan & Container Loader` | — | L2 `crates/app/host/tests/formats.rs::a_dspreset_loads_and_sounds` (`ff8ee6eef6`) |

</details>

<details><summary><b>decentsampler.format.translation</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `decentsampler.format.ir_plan_translation` | `Decentsampler IR Zone, Group & Envelope/DSP Translation` | — | L2 `crates/app/host/tests/formats.rs::a_dspreset_loads_and_sounds` (`ff8ee6eef6`) |

</details>

<details><summary><b>decentsampler.host.runtime</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `decentsampler.host.rack_playback` | `Decentsampler Host Rack Real-Time Engine Playback` | — | L2 `crates/app/host/tests/formats.rs::a_dspreset_loads_and_sounds` (`ff8ee6eef6`) |

</details>

<details><summary><b>hydrogen.format.loader</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `hydrogen.format.registry_sniff_scan` | `Hydrogen Format Sniff, Scan & Container Loader` | — | L2 `crates/app/host/tests/formats.rs::w3_hydrogen_and_ample_formats_load_and_render_audio_in_real_rack` (`ff8ee6eef6`) |

</details>

<details><summary><b>hydrogen.format.translation</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `hydrogen.format.ir_plan_translation` | `Hydrogen IR Zone, Group & Envelope/DSP Translation` | — | L2 `crates/app/host/tests/formats.rs::w3_hydrogen_and_ample_formats_load_and_render_audio_in_real_rack` (`ff8ee6eef6`) |

</details>

<details><summary><b>hydrogen.host.runtime</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `hydrogen.host.rack_playback` | `Hydrogen Host Rack Real-Time Engine Playback` | — | L2 `crates/app/host/tests/formats.rs::w3_hydrogen_and_ample_formats_load_and_render_audio_in_real_rack` (`ff8ee6eef6`) |

</details>

<details><summary><b>kontakt.dsp.fx_modules</b> — 78 symbols (L0:0 · L1:0 · L2:78 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.dsp.delay` | `Delay (legacy)` | — | L2 `crates/format/kontakt/tests/legacy_delay_measured.rs::the_legacy_delay_matches_the_reference_render` (`a53c27869f`) |
| `L2` | `kontakt.dsp.chorus` | `Chorus (legacy)` | — | L2 `crates/dsp/delay/tests/delay.rs::legacy_chorus_and_flanger_land_near_the_native_vectors` (`265a948c44`) |
| `L2` | `kontakt.dsp.flanger` | `Flanger (legacy)` | — | L2 `crates/dsp/delay/tests/delay.rs::legacy_chorus_and_flanger_land_near_the_native_vectors` (`265a948c44`) |
| `L2` | `kontakt.dsp.gainer` | `Gainer` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::dynamics_rotator_phaser_utility_and_convolution_match_oracle_laws` (`c5ae853777`) |
| `L2` | `kontakt.dsp.phaser` | `Phaser (legacy)` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_01_phaser_legacy_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.reverb` | `Reverb (legacy)` | — | L2 `crates/format/kontakt/tests/legacy_reverb_measured.rs::the_legacy_reverb_matches_the_reference_render` (`f7500ca037`) |
| `L2` | `kontakt.dsp.convolution` | `Convolution` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_02_convolution_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.send_levels` | `Send Levels` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_03_send_levels_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.filter` | `Filter` | — | L2 `crates/dsp/filter/tests/formant.rs::the_formant_matches_kontakt_within_a_tenth_of_a_db` (`555ff65301`) |
| `L2` | `kontakt.dsp.compressor` | `Compressor` | — | L2 `crates/format/kontakt/src/effects.rs::enhanced_compressor_matches_kontakt_oracle_golden_vectors` (`4ea815b741`) |
| `L2` | `kontakt.dsp.inverter` | `Inverter` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::dynamics_rotator_phaser_utility_and_convolution_match_oracle_laws` (`c5ae853777`) |
| `L2` | `kontakt.dsp.dyx` | `DYX` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_04_dyx_aet_filter_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.limiter` | `Limiter` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_05_limiter_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.saturation` | `Saturation` | — | L2 `crates/dsp/drive/tests/drive.rs::the_curves_match_v1s_measured_transfer_vectors` (`b453cfe9a0`) |
| `L2` | `kontakt.dsp.distortion` | `Distortion` | — | L2 `crates/format/kontakt/src/effects.rs::distortion_matches_kontakt_oracle_tube_and_dc_blocker` (`4ea815b741`) |
| `L2` | `kontakt.dsp.stereo_modeller` | `Stereo Modeller` | — | L2 `crates/format/kontakt/src/effects.rs::stereo_modeller_matches_kontakt_oracle_width_pan_and_pseudo_haas` (`4ea815b741`) |
| `L2` | `kontakt.dsp.lo_fi` | `Lo-Fi` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_06_lo_fi_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.skreamer` | `Skreamer` | — | L2 `crates/dsp/drive/src/overdrive.rs::a_sine_matches_the_native_core` (`32530389d2`) |
| `L2` | `kontakt.dsp.rotator` | `Rotator` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_07_rotator_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.twang` | `Twang` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_08_twang_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.cabinet` | `Cabinet` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_09_cabinet_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.tape_saturator` | `Tape Saturator` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::tape_saturator_matches_kontakt_oracle_curve_and_hf_rolloff` (`c5ae853777`) |
| `L2` | `kontakt.dsp.transient_master` | `Transient Master` | — | L2 `crates/dsp/dynamics/tests/dynamics.rs::the_transient_shaper_matches_the_native_core` (`468de93560`) |
| `L2` | `kontakt.dsp.solid_g_eq` | `Solid G-EQ` | — | L2 `crates/format/kontakt/src/effects.rs::solid_g_eq_matches_kontakt_oracle_bands` (`4ea815b741`) |
| `L2` | `kontakt.dsp.solid_bus_comp` | `Solid Bus Comp` | — | L2 `crates/format/kontakt/src/effects.rs::solid_bus_comp_matches_kontakt_oracle_auto_release_and_ratio` (`4ea815b741`) |
| `L2` | `kontakt.dsp.feedback_compressor` | `Feedback Compressor` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_10_feedback_compressor_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.jump` | `Jump` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_11_jump_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.van51` | `Van51` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_12_van51_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.ac_box` | `AC Box` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_13_ac_box_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.hot_solo` | `Hot Solo` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_14_hot_solo_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.bass_invader` | `Bass Invader` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_15_bass_invader_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.cat` | `Cat` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_16_cat_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.dstortion` | `DStortion` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_17_dstortion_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.plate_reverb` | `Plate Reverb` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_18_plate_reverb_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.cry_wah` | `Cry Wah` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::cry_wah_matches_kontakt_oracle_frequency_response_across_pedal_sweep` (`c5ae853777`) |
| `L2` | `kontakt.dsp.reverb2` | `Reverb` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_19_reverb2_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.replika` | `Replika` | — | L2 `crates/format/kontakt/src/effects.rs::replika_matches_kontakt_oracle_echo_gains_and_bodies` (`4ea815b741`) |
| `L2` | `kontakt.dsp.phasis` | `Phasis` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::phasis_matches_kontakt_oracle_notches_mix_and_feedback` (`c5ae853777`) |
| `L2` | `kontakt.dsp.flair` | `Flair` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::flair_and_choral_match_kontakt_oracle_comb_and_ensemble_laws` (`c5ae853777`) |
| `L2` | `kontakt.dsp.choral` | `Choral` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::flair_and_choral_match_kontakt_oracle_comb_and_ensemble_laws` (`c5ae853777`) |
| `L2` | `kontakt.dsp.core_cell` | `Core Cell` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_20_core_cell_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.hilbert_limiter` | `Hilbert Limiter` | — | L2 `crates/format/kontakt/src/effects.rs::limiters_lofi_raum_wowflutter_and_bus_comp_match_oracle_laws` (`4ea815b741`) |
| `L2` | `kontakt.dsp.supercharger` | `Supercharger` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::supercharger_gt_matches_kontakt_oracle_saturator_ceilings_and_compressor` (`c5ae853777`) |
| `L2` | `kontakt.dsp.bass_pro` | `Bass Pro` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_21_bass_pro_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.psyche_delay` | `Psyche Delay` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::psyche_delay_matches_kontakt_oracle_echo_times_feedback_and_pitch` (`c5ae853777`) |
| `L2` | `kontakt.dsp.ring_modulator` | `Ring Modulator` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::ring_modulator_matches_kontakt_oracle_carrier_ring_edge_and_fm` (`c5ae853777`) |
| `L2` | `kontakt.dsp.raum` | `Raum` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_22_raum_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.bite` | `Bite` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::bite_matches_kontakt_oracle_sinc2_hpf_and_filter_rolloff` (`c5ae853777`) |
| `L2` | `kontakt.dsp.freak` | `Freak` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::freak_matches_kontakt_oracle_ssb_frequency_shift_and_am_envelope` (`c5ae853777`) |
| `L2` | `kontakt.dsp.vibrato_chorus` | `Vibrato Chorus` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_23_vibrato_chorus_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.wow_flutter` | `Wow / Flutter` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_24_wow_flutter_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.twin_delay` | `Twin Delay` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::twin_delay_matches_kontakt_oracle_timing_feedback_cross_and_width` (`c5ae853777`) |
| `L2` | `kontakt.dsp.stereo_tune` | `Stereo Tune` | — | L2 `crates/format/kontakt/tests/oracle_dsp_measured.rs::stereo_tune_matches_kontakt_oracle_detune_ratio_split_spread_and_mix` (`c5ae853777`) |
| `L2` | `kontakt.dsp.beat_masher` | `Beat Masher` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_25_beat_masher_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.gater` | `Gater` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_26_gater_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.beat_slicer` | `Beat Slicer` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_27_beat_slicer_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.reverse_grain` | `Reverse Grain` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_28_reverse_grain_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.transpose_stretch` | `Transpose Stretch` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_29_transpose_stretch_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.skreamer_deluxe` | `Skreamer Deluxe` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_30_skreamer_deluxe_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.dirt` | `Dirt` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_31_dirt_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.kolor` | `Kolor` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_32_kolor_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.superfast_100` | `SuperFast 100` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_33_superfast_100_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.chainsaw` | `Chainsaw` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_34_chainsaw_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.ep_preamps` | `EP Preamps` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_35_ep_preamps_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.fuzz` | `Fuzz` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_36_fuzz_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.big_fuzz` | `Big Fuzz` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_37_big_fuzz_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.reverb_delight` | `Reverb Delight` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_38_reverb_delight_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.surround_panner` | `Surround Panner` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::fx_39_surround_panner_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.lfo` | `BParLFO` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::mod_40_bpar_lfo_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.arp` | `BParArp` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::mod_41_bpar_arp_stepmod_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.envf` | `BParEnvF` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::mod_42_bpar_envf_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.glide` | `BParGlide` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::mod_43_bpar_glide_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.externalmod` | `BParExternalMod` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::mod_44_bpar_external_mod_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.internalmod` | `BParInternalMod` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::mod_45_bpar_internal_mod_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.zonelevelenv` | `BZoneLevelEnv` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::mod_46_bzone_level_env_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.ahdsr` | `BParEnv_AHDSR` | — | L2 `crates/engine/engine/src/voice_gain.rs::kt01_ahdsr_time_route_and_sustain_match_binary_fcubic_values` (`81ca846172`) |
| `L2` | `kontakt.dsp.fm7` | `BParEnv_FM7` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::mod_47_bpar_env_fm7_flex_l2` (`2704480fa9`) |
| `L2` | `kontakt.dsp.dbd` | `BParEnv_DBD` | — | L2 `crates/format/kontakt/tests/w5_kontakt_dsp_fx_oracle.rs::mod_48_bpar_env_dbd_l2` (`2704480fa9`) |

</details>

<details><summary><b>kontakt.dsp.mod_targets</b> — 168 symbols (L0:2 · L1:0 · L2:166 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.mod.volume` | `volume` | — | L2 `crates/app/host/tests/mixer_routing.rs::every_mixer_edit_marks_the_part_changed` (`095f79b1f9`) |
| `L2` | `kontakt.mod.pan` | `pan` | — | L2 `crates/app/host/tests/mixer_routing.rs::every_mixer_edit_marks_the_part_changed` (`095f79b1f9`) |
| `L2` | `kontakt.mod.pitch` | `pitch` | — | L2 `crates/engine/engine/tests/trace.rs::controller_route_trace_is_the_value_used_and_preserves_audio` (`ffd59763a6`) |
| `L2` | `kontakt.mod.loopStart` | `loopStart` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.loopLength` | `loopLength` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.warpFactor` | `warpFactor` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.warpFactor2` | `warpFactor2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.wavetablePosition` | `wavetablePosition` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.wavetableInharmonic` | `wavetableInharmonic` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.wavetableModAmount` | `wavetableModAmount` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.wavetableModFrequency` | `wavetableModFrequency` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.formantShift` | `formantShift` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_source_mode_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.overlap` | `overlap` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_source_mode_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.grainSize` | `grainSize` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_source_mode_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.grainSpeed` | `grainSpeed` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_source_mode_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.intensity` | `intensity` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.frequency` | `frequency` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.pulseWidth` | `pulseWidth` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_lfo_pulse_width_and_legacy_add_intensity_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.filterCutoff` | `filterCutoff` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.filterQ` | `filterQ` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.filterFM` | `filterFM` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.filterFeedback` | `filterFeedback` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.filterBandwidth` | `filterBandwidth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.formantTalk` | `formantTalk` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.formantSize` | `formantSize` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.formantSharp` | `formantSharp` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.eqFreq1` | `eqFreq1` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.eqBandWidth1` | `eqBandWidth1` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.eqGain1` | `eqGain1` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.eqFreq2` | `eqFreq2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.eqBandWidth2` | `eqBandWidth2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.eqGain2` | `eqGain2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.eqFreq3` | `eqFreq3` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.eqBandWidth3` | `eqBandWidth3` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.eqGain3` | `eqGain3` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.vfShift` | `vfShift` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.vfType` | `vfType` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.vfBypass` | `vfBypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.cutoffLP` | `cutoffLP` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.cutoffHP` | `cutoffHP` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.resoLP` | `resoLP` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.resoHP` | `resoHP` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.crywahPedal` | `crywahPedal` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.distortionIntensity` | `distortionIntensity` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.dyx_morph` | `dyx_morph` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.dyx_dry` | `dyx_dry` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::dyx_aet_filter_live_ksp_morph_amount_and_core_cell_zero_output` (`fe6f11139b`) |
| `L2` | `kontakt.mod.skr_tone` | `skr_tone` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.skr_drive` | `skr_drive` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_lf_gain` | `sslgeq_lf_gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_lf_freq` | `sslgeq_lf_freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_lmf_gain` | `sslgeq_lmf_gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_lmf_freq` | `sslgeq_lmf_freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_lmf_q` | `sslgeq_lmf_q` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_hmf_gain` | `sslgeq_hmf_gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_hmf_freq` | `sslgeq_hmf_freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_hmf_q` | `sslgeq_hmf_q` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_hf_gain` | `sslgeq_hf_gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_hf_freq` | `sslgeq_hf_freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_hp_freq` | `sslgeq_hp_freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sslgeq_lp_freq` | `sslgeq_lp_freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.tape_gain` | `tape_gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.tape_warmth` | `tape_warmth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.tape_hfrolloff` | `tape_hfrolloff` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.stereoSpreadIntensity` | `stereoSpreadIntensity` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.stereoPan` | `stereoPan` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.shaper` | `shaper` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.bitdepth` | `bitdepth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.downsample` | `downsample` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.noiselevel` | `noiselevel` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.noisecolor` | `noisecolor` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.off_distance` | `off_distance` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.off_azimuth` | `off_azimuth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.off_x` | `off_x` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.off_y` | `off_y` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sendLevel0` | `sendLevel0` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sendLevel1` | `sendLevel1` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sendLevel2` | `sendLevel2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sendLevel3` | `sendLevel3` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sendLevel4` | `sendLevel4` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sendLevel5` | `sendLevel5` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sendLevel6` | `sendLevel6` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.sendLevel7` | `sendLevel7` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.scLevelB00` | `scLevelB00` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB01` | `scLevelB01` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB02` | `scLevelB02` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB03` | `scLevelB03` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB04` | `scLevelB04` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB05` | `scLevelB05` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB06` | `scLevelB06` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB07` | `scLevelB07` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB08` | `scLevelB08` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB09` | `scLevelB09` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB10` | `scLevelB10` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB11` | `scLevelB11` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB12` | `scLevelB12` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB13` | `scLevelB13` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB14` | `scLevelB14` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelB15` | `scLevelB15` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.scLevelPGM` | `scLevelPGM` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_sidechain_level_17_targets_produce_real_dynamics_gain_reduction_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v1` | `arp32step_v1` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v2` | `arp32step_v2` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v3` | `arp32step_v3` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v4` | `arp32step_v4` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v5` | `arp32step_v5` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v6` | `arp32step_v6` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v7` | `arp32step_v7` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v8` | `arp32step_v8` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v9` | `arp32step_v9` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v10` | `arp32step_v10` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v11` | `arp32step_v11` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v12` | `arp32step_v12` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v13` | `arp32step_v13` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v14` | `arp32step_v14` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v15` | `arp32step_v15` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v16` | `arp32step_v16` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v17` | `arp32step_v17` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v18` | `arp32step_v18` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v19` | `arp32step_v19` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v20` | `arp32step_v20` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v21` | `arp32step_v21` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v22` | `arp32step_v22` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v23` | `arp32step_v23` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v24` | `arp32step_v24` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v25` | `arp32step_v25` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v26` | `arp32step_v26` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v27` | `arp32step_v27` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v28` | `arp32step_v28` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v29` | `arp32step_v29` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v30` | `arp32step_v30` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.arp32step_v31` | `arp32step_v31` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_stepmod_31_step_amplitude_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L0` | `kontakt.mod.UNREGISTERED_172` | `UNREGISTERED_172` | — | DISQUALIFIED: UNREGISTERED in Kontakt |
| `L2` | `kontakt.mod.playPos` | `playPos` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.playDirection` | `playDirection` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_source_mode_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.startPhase` | `startPhase` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_mod_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.ahdsr_attack` | `ahdsr_attack` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.ahdsr_hold` | `ahdsr_hold` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.ahdsr_decay` | `ahdsr_decay` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.ahdsr_release` | `ahdsr_release` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.ahdsr_sustain` | `ahdsr_sustain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_wired_modulation_targets_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.mod.dbd_decay1` | `dbd_decay1` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_dbd_envelope_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.dbd_decay2` | `dbd_decay2` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_dbd_envelope_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.dbd_break` | `dbd_break` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_dbd_envelope_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_level1` | `fm7_level1` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_level2` | `fm7_level2` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_level3` | `fm7_level3` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_level4` | `fm7_level4` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_level5` | `fm7_level5` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_level6` | `fm7_level6` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_level7` | `fm7_level7` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_level8` | `fm7_level8` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_time1` | `fm7_time1` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_time2` | `fm7_time2` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_time3` | `fm7_time3` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_time4` | `fm7_time4` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_time5` | `fm7_time5` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_time6` | `fm7_time6` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_time7` | `fm7_time7` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_time8` | `fm7_time8` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_slope1` | `fm7_slope1` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_slope2` | `fm7_slope2` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_slope3` | `fm7_slope3` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_slope4` | `fm7_slope4` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_slope5` | `fm7_slope5` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_slope6` | `fm7_slope6` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_slope7` | `fm7_slope7` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.fm7_slope8` | `fm7_slope8` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_flex_env_24_stage_modulation_targets_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L2` | `kontakt.mod.legacyAddIntensity` | `legacyAddIntensity` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_lfo_pulse_width_and_legacy_add_intensity_produce_real_audio_deltas` (`1ed0fe6311`) |
| `L0` | `kontakt.mod.UNREGISTERED_OTHER` | `UNREGISTERED_OTHER` | — | DISQUALIFIED: UNREGISTERED in Kontakt |

</details>

<details><summary><b>kontakt.host.runtime</b> — 14 symbols (L0:0 · L1:0 · L2:14 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.host.nkb_bank_switching` | `.nkb Bank Program Change Switching` | — | L2 `crates/app/host/tests/rack_routing_and_audio.rs::nkb_bank_program_change_switches_across_programs_0_1_2` (`ec1ac53524`) |
| `L2` | `kontakt.host.nkm_multi_64_parts` | `.nkm Multi 64-Part Cap, Aux Strips & MIDI Ports` | — | L2 `crates/app/host/tests/rack_routing_and_audio.rs::nkm_multi_64_parts_and_port_aux_routing` (`ec1ac53524`) |
| `L2` | `kontakt.host.automation_slots` | `Host Automation Pool (>=512), ui_xy & ui_button Guard` | — | L2 `plugin/src/macros.rs::a_scripts_automation_ids_take_their_slots_and_unwind_when_taken` (`12082ec480`) |
| `L2` | `kontakt.host.midi_cc_learn` | `MIDI CC Learn (Arm, Bind, Drive, Save/Restore, Unlearn)` | — | L2 `crates/app/host/tests/rack_state_and_presets.rs::midi_cc_learn_arm_bind_drive_save_restore_unlearn` (`3f7d5d6236`) |
| `L2` | `kontakt.host.nksn_snapshots` | `.nksn Snapshots & Persistence Recall` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_nksn_snapshot_save_load_and_audio_recall` (`4f10c20045`) |
| `L2` | `kontakt.host.resource_containers` | `Resource Containers (Loose Precedence & Documents Fallback)` | — | L2 `crates/format/kontakt/src/resources.rs::documents_fallback_resolves_pictures_after_library_sources` (`05c12572d2`) |
| `L2` | `kontakt.host.legacy_xml_nki` | `Kontakt 1-4.1 Legacy XML .nki Loader` | — | L2 `crates/format/kontakt/src/lib.rs::legacy_xml_nki_parses_k2_program_groups_and_zones` (`c8301b2b9d`) |
| `L2` | `kontakt.host.kon8_header` | `Kontakt 8 "Kon8" Container Schema` | — | L2 `vendor/ni-file/src/kontakt/schemas/preset.rs::nis_readers_known_instrument_schemas_keep_decoding_and_return_errors` (`82cfa3aaa3`) |
| `L2` | `kontakt.host.bmp_pictures` | `BMP Artwork Decoder (Legacy Skins)` | — | L2 `crates/app/ui-pictures/src/lib.rs::bmp_decodes_24bit_32bit_8bit_and_multiframe_strips` (`1f24a63fae`) |
| `L2` | `kontakt.host.midi_drag_export` | `ui_label MIDI Drag-Out Export` | — | L2 `crates/app/host/tests/rack_state_and_presets.rs::ui_label_midi_drag_out_exports_temp_mid_file` (`3f7d5d6236`) |
| `L2` | `kontakt.host.nks2_nav` | `Kontakt 8 NKS2 Navigation` | — | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.host.komplete_ui` | `Kontakt 8 Komplete UI (.kscript)` | — | L2 `crates/app/host/tests/formats.rs::komplete_ui_kscript_and_native_ui_live_session` (`ff8ee6eef6`) |
| `L2` | `kontakt.host.k8_tools_leap` | `Kontakt 8 Tools & Leap (.nkl)` | — | L2 `crates/app/host/tests/formats.rs::k8_midi_tools_chords_and_arp_render_richer_audio` (`ff8ee6eef6`) |
| `L2` | `kontakt.host.microtuning_scala` | `Master Editor Microtuning / Scala` | — | L2 `crates/app/host/tests/formats.rs::microtuning_scala_19tet_and_just_intonation_shift_audio_pitch` (`ff8ee6eef6`) |

</details>

<details><summary><b>kontakt.ksp.callbacks</b> — 16 symbols (L0:0 · L1:0 · L2:16 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.ksp.cb.async_complete` | `on async_complete` | 5/36/60 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_array_file_named_by_path_loads_in_init` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.controller` | `on controller` | 10/162/246 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_child_whose_own_release_is_ignored_rings_until_its_note_off` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.init` | `on init` | 11/163/320 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cb.listener` | `on listener` | 9/131/181 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_listener_timer_runs_its_callback` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.midi_in` | `on midi_in` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::event_status_reports_midi_queue_and_inactive_on_ignored` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.note` | `on note` | 11/163/304 | L2 `crates/app/host/tests/ksp_callbacks.rs::and_or_skip_their_right_side_once_the_left_decides` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.note_controller` | `on note_controller` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::note_controller_reaches_the_other_slots_only` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cb.nrpn` | `on nrpn` | 1/13/26 | L2 `crates/app/host/tests/ksp_callbacks.rs::rpn_and_nrpn_run_on_the_data_entry_lsb` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.persistence_changed` | `on persistence_changed` | 8/106/160 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_load_time_wait_chain_is_done_before_the_first_note` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cb.pgs_changed` | `on pgs_changed` | 8/134/173 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_pgs_key_carries_a_value_between_slots` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.poly_at` | `on poly_at` | 1/25/62 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cb.release` | `on release` | 10/162/300 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.rpn` | `on rpn` | 1/17/30 | L2 `crates/app/host/tests/ksp_callbacks.rs::rpn_and_nrpn_run_on_the_data_entry_lsb` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.ui_control` | `on ui_control` | 11/163/43967 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cb.ui_controls` | `on ui_controls` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::moving_a_control_runs_ui_controls_then_its_ui_control` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cb.ui_update` | `on ui_update` | 1/1/1 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_control_change_runs_ui_update_last` (`a5546fd367`) |

</details>

<details><summary><b>kontakt.ksp.commands</b> — 264 symbols (L0:0 · L1:0 · L2:264 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.ksp.cmd.abs` | `abs` | 11/157/21834 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.acos` | `acos` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.add_menu_item` | `add_menu_item` | 11/163/7866 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.add_text_line` | `add_text_line` | 5/95/16150 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.allow_group` | `allow_group` | 10/158/12953 | L2 `crates/app/host/tests/ksp_callbacks.rs::and_or_skip_their_right_side_once_the_left_decides` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.array_equal` | `array_equal` | 1/4/16 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.asin` | `asin` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.atan` | `atan` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.attach_level_meter` | `attach_level_meter` | 4/28/173 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::an_attached_level_meter_shows_its_channel` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.attach_zone` | `attach_zone` | — | L2 `crates/app/host/tests/ksp_params.rs::a_script_finds_zones_and_reads_their_slots_types` (`423b91c058`) |
| `L2` | `kontakt.ksp.cmd.by_marks` | `by_marks` | 2/14/25 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_events_are_addressed_by_track_and_by_mark` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.by_track` | `by_track` | 1/11/44 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_events_are_addressed_by_track_and_by_mark` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.cbrt` | `cbrt` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.ceil` | `ceil` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.change_listener_par` | `change_listener_par` | 1/24/48 | L2 `crates/app/host/tests/ksp_callbacks.rs::millisecond_and_beat_timers_run_side_by_side_and_keep_their_signal` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.change_note` | `change_note` | 3/75/282 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.change_pan` | `change_pan` | 3/27/661 | L2 `crates/app/host/tests/ksp_callbacks.rs::change_vol_tune_pan_mode_two_and_clamps_across_slots` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.change_tune` | `change_tune` | 8/130/4069 | L2 `crates/app/host/tests/ksp_callbacks.rs::change_vol_tune_pan_mode_two_and_clamps_across_slots` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.change_velo` | `change_velo` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.change_vol` | `change_vol` | 6/53/701 | L2 `crates/app/host/tests/ksp_callbacks.rs::change_vol_tune_pan_mode_two_and_clamps_across_slots` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.continue` | `continue` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.cos` | `cos` | 2/26/28 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.dec` | `dec` | 11/141/94085 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.delete_event_mark` | `delete_event_mark` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.detect_drum_type` | `detect_drum_type` | — | L2 `crates/engine/engine/tests/ksp.rs::detect_sample_drum_and_instrument_types_classify_audio` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.detect_instrument_type` | `detect_instrument_type` | — | L2 `crates/engine/engine/tests/ksp.rs::detect_sample_drum_and_instrument_types_classify_audio` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.detect_key` | `detect_key` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_measure_a_zones_sample_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_loudness` | `detect_loudness` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_read_what_kontakt_reads_of_a_tone` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_peak` | `detect_peak` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_measure_a_zones_sample_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_pitch` | `detect_pitch` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_measure_a_zones_sample_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_rms` | `detect_rms` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_read_what_kontakt_reads_of_a_tone` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_sample_type` | `detect_sample_type` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_measure_a_zones_sample_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_tempo` | `detect_tempo` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_read_what_kontakt_reads_of_a_tone` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.disable_logging` | `disable_logging` | 3/75/225 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_init_and_callback_message_cases` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.disallow_group` | `disallow_group` | 11/159/977 | L2 `crates/app/host/tests/ksp_callbacks.rs::and_or_skip_their_right_side_once_the_left_decides` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.dont_use_machine_mode` | `dont_use_machine_mode` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.event_status` | `event_status` | 5/31/287 | L2 `crates/app/host/tests/ksp_callbacks.rs::event_status_reports_midi_queue_and_inactive_on_ignored` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.exit` | `exit` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.exp` | `exp` | 2/46/92 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.exp2` | `exp2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.expose_controls` | `expose_controls` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.fade_in` | `fade_in` | 4/30/291 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_fade_out_without_stop_comes_back_with_a_fade_in` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.fade_out` | `fade_out` | 10/147/2998 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_shorter_fade_out_ends_a_stolen_voice_sooner` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.find_group` | `find_group` | 5/55/128 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.find_mod` | `find_mod` | 9/135/222611 | L2 `crates/app/host/tests/ksp_params.rs::a_script_finds_a_modulation_by_name_and_drives_it` (`423b91c058`) |
| `L2` | `kontakt.ksp.cmd.find_target` | `find_target` | 2/2/4 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.find_zone` | `find_zone` | 1/1/1 | L2 `crates/app/host/tests/ksp_params.rs::a_script_finds_zones_and_reads_their_slots_types` (`423b91c058`) |
| `L2` | `kontakt.ksp.cmd.floor` | `floor` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.fs_get_filename` | `fs_get_filename` | 2/7/16 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_picked_file_runs_the_selector_callback_with_its_names` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.fs_navigate` | `fs_navigate` | 2/7/14 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::fs_navigate_asks_to_step_from_the_picked_file` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.get_control_par` | `get_control_par` | 11/163/180816 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_its_restored_controls` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_control_par_arr` | `get_control_par_arr` | 3/27/40 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_draws_a_table_step_by_step` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_control_par_real` | `get_control_par_real` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.get_control_par_real_arr` | `get_control_par_real_arr` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.get_control_par_str` | `get_control_par_str` | 1/25/543 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_control_par_str_arr` | `get_control_par_str_arr` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.get_engine_par` | `get_engine_par` | 6/80/9025 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_engine_par_disp` | `get_engine_par_disp` | 11/163/2872 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_engine_par_disp_ext` | `get_engine_par_disp_ext` | 1/25/875 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.get_engine_par_disp_m` | `get_engine_par_disp_m` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_multi_engine_par_m_changes_rendered_audio_and_reads_back` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.get_engine_par_m` | `get_engine_par_m` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_multi_engine_par_m_changes_rendered_audio_and_reads_back` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.get_event_ids` | `get_event_ids` | 1/25/61 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_event_mark` | `get_event_mark` | 1/4/4 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_event_par` | `get_event_par` | 7/127/6284 | L2 `crates/app/host/tests/ksp_callbacks.rs::zone_id_reads_the_highest_sounding_zone` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_event_par_arr` | `get_event_par_arr` | 1/25/25 | L2 `crates/app/host/tests/ksp_callbacks.rs::event_parameter_arrays_hold_group_custom_and_modulation_values` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_folder` | `get_folder` | 4/32/51 | L2 `crates/app/host/tests/ksp_callbacks.rs::get_folder_returns_prepared_directories` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_font_id` | `get_font_id` | 4/76/153 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_saved_text_array_reads_back_mid_init_and_fonts_get_ids` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_group_idx` | `get_group_idx` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.get_key_color` | `get_key_color` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_key_name` | `get_key_name` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_key_triggerstate` | `get_key_triggerstate` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.get_key_type` | `get_key_type` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.get_keyrange_max_note` | `get_keyrange_max_note` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.get_keyrange_min_note` | `get_keyrange_min_note` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.get_keyrange_name` | `get_keyrange_name` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.get_loop_par` | `get_loop_par` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_reads_a_zones_sample_status_and_loop` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.get_menu_item_str` | `get_menu_item_str` | 3/29/253 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_menu_item_value` | `get_menu_item_value` | 2/26/155 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_menu_item_visibility` | `get_menu_item_visibility` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_mod_idx` | `get_mod_idx` | 2/26/1272 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.ksp.cmd.get_num_zones` | `get_num_zones` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.get_purge_state` | `get_purge_state` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.get_sample` | `get_sample` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_reads_a_zones_sample_status_and_loop` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.get_sample_length` | `get_sample_length` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.get_scale` | `get_scale` | 1/11/48 | L2 `crates/engine/engine/tests/ksp.rs::ksp_scales_global_key_and_subscribe_async_mutate_real_state` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.get_scale_name` | `get_scale_name` | 1/11/22 | L2 `crates/engine/engine/tests/ksp.rs::ksp_scales_global_key_and_subscribe_async_mutate_real_state` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.get_sel_zones_idx` | `get_sel_zones_idx` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::group_names_selected_zones_and_the_event_par_array` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_target_idx` | `get_target_idx` | 2/26/398 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.ksp.cmd.get_ui_id` | `get_ui_id` | 11/163/3732577 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.get_ui_wf_property` | `get_ui_wf_property` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::a_waveform_property_reads_back_as_set` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.get_voice_limit` | `get_voice_limit` | — | L2 `crates/engine/engine/tests/ksp.rs::set_voice_limit_enforces_real_simultaneous_voice_cap` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.get_zone_id` | `get_zone_id` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_maps_zone_indices_to_ids_and_reads_lengths` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.get_zone_par` | `get_zone_par` | 1/25/25 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.get_zone_status` | `get_zone_status` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_reads_a_zones_sample_status_and_loop` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.group_name` | `group_name` | 6/102/9687 | L2 `crates/app/host/tests/ksp_callbacks.rs::group_names_selected_zones_and_the_event_par_array` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.hide_inst_icon` | `hide_inst_icon` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.hide_part` | `hide_part` | 1/25/212 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.ignore_controller` | `ignore_controller` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::the_controller_callback_sees_and_can_swallow_a_controller` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.ignore_event` | `ignore_event` | 10/158/1048 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.ignore_midi` | `ignore_midi` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::wildcard_note_off_ends_note_on_port_b` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.in_range` | `in_range` | 10/162/2954 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.inc` | `inc` | 11/163/886686 | L2 `crates/app/host/tests/ksp_callbacks.rs::pedal_up_runs_on_release_again_for_the_notes_it_held` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.instpers` | `instpers` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.int` | `int` | 2/26/1189 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.int_to_real` | `int_to_real` | 7/99/591734 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_real_zero_over_zero_converts_as_kontakt_does` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.load_array` | `load_array` | 3/29/634 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_missing_data_folder_array_leaves_it_and_completes_with_failure` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.load_array_str` | `load_array_str` | 3/31/95 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_array_file_named_by_path_loads_in_init` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.load_ir_sample` | `load_ir_sample` | 6/56/115 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.load_komplete_ui` | `load_komplete_ui` | — | L2 `crates/app/host/tests/formats.rs::komplete_ui_kscript_and_native_ui_live_session` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.load_midi_file` | `load_midi_file` | — | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_midi_object_saves_and_a_midi_file_loads_after_init` (`3f7d5d6236`) |
| `L2` | `kontakt.ksp.cmd.load_native_ui` | `load_native_ui` | 1/25/49 | L2 `crates/app/host/tests/formats.rs::komplete_ui_kscript_and_native_ui_live_session` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.load_performance_view` | `load_performance_view` | 2/26/26 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_scripts_own_controller_moves_a_view_switch_linked_to_it` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.log` | `log` | 3/23/584 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.log10` | `log10` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.log2` | `log2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.lsb` | `lsb` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.make_instr_persistent` | `make_instr_persistent` | 4/30/826 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_maps_zone_indices_to_ids_and_reads_lengths` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.make_perfview` | `make_perfview` | — | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.make_persistent` | `make_persistent` | 11/163/54047 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_its_restored_controls` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.message` | `message` | 11/163/40236 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.mf_copy_export_area` | `mf_copy_export_area` | 1/11/44 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_object_rescales_ticks_to_960_ppq_honors_export_area_idx_and_keeps_mf_get_mark_zero` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_buffer_size` | `mf_get_buffer_size` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_midi_object_inserts_into_its_buffer` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_byte_one` | `mf_get_byte_one` | 1/11/140 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_midi_file_loads_in_init_and_the_marker_walks_its_events` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_byte_two` | `mf_get_byte_two` | 1/11/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_get_channel` | `mf_get_channel` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_get_command` | `mf_get_command` | 1/11/85 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_get_event_par` | `mf_get_event_par` | 1/11/154 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.mf_get_first` | `mf_get_first` | 1/11/26 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_midi_file_loads_in_init_and_the_marker_walks_its_events` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_id` | `mf_get_id` | 1/11/110 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_midi_file_loads_in_init_and_the_marker_walks_its_events` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_last` | `mf_get_last` | 1/11/11 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_get_last_filename` | `mf_get_last_filename` | 1/11/11 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_midi_file_loads_in_init_and_the_marker_walks_its_events` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_length` | `mf_get_length` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_midi_file_loads_in_init_and_the_marker_walks_its_events` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_mark` | `mf_get_mark` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_object_rescales_ticks_to_960_ppq_honors_export_area_idx_and_keeps_mf_get_mark_zero` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_next` | `mf_get_next` | 1/11/37 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_midi_file_loads_in_init_and_the_marker_walks_its_events` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_next_at` | `mf_get_next_at` | 1/11/11 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_midi_marker_at_a_position_includes_an_event_there` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_num_tracks` | `mf_get_num_tracks` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_midi_file_loads_in_init_and_the_marker_walks_its_events` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_pos` | `mf_get_pos` | 1/11/121 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_midi_file_loads_in_init_and_the_marker_walks_its_events` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_prev` | `mf_get_prev` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_get_prev_at` | `mf_get_prev_at` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_midi_marker_at_a_position_includes_an_event_there` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_get_track_idx` | `mf_get_track_idx` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_insert_event` | `mf_insert_event` | 1/11/22 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.mf_insert_file` | `mf_insert_file` | 1/11/11 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_midi_file_loads_in_init_and_the_marker_walks_its_events` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_remove_event` | `mf_remove_event` | 1/11/55 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_midi_object_inserts_into_its_buffer` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_reset` | `mf_reset` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_export_areas_support_1_based_slots_1_through_512_and_clear_on_mf_reset` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_set_buffer_size` | `mf_set_buffer_size` | 1/11/11 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.mf_set_byte_one` | `mf_set_byte_one` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_set_byte_two` | `mf_set_byte_two` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_set_channel` | `mf_set_channel` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_set_command` | `mf_set_command` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_set_event_par` | `mf_set_event_par` | 1/11/154 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_midi_object_inserts_into_its_buffer` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_set_export_area` | `mf_set_export_area` | 1/11/44 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_object_rescales_ticks_to_960_ppq_honors_export_area_idx_and_keeps_mf_get_mark_zero` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_set_length` | `mf_set_length` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_set_mark` | `mf_set_mark` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_events_are_addressed_by_track_and_by_mark` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_set_num_export_areas` | `mf_set_num_export_areas` | 1/11/11 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_object_rescales_ticks_to_960_ppq_honors_export_area_idx_and_keeps_mf_get_mark_zero` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.mf_set_pos` | `mf_set_pos` | 1/11/22 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.mf_set_track_idx` | `mf_set_track_idx` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.move_control` | `move_control` | 2/26/1857 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_10.kspp` (`4e42c00aba`) |
| `L2` | `kontakt.ksp.cmd.move_control_px` | `move_control_px` | 8/158/19127 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.ms_to_ticks` | `ms_to_ticks` | 1/1/1 | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.msb` | `msb` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.note_off` | `note_off` | 11/149/3246 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_child_whose_own_release_is_ignored_rings_until_its_note_off` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.num_elements` | `num_elements` | 9/159/69430 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.num_slices_zone` | `num_slices_zone` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_zone_slice_queries_match_kontakt_8_13_1` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.output_channel_name` | `output_channel_name` | 7/133/716 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_init_and_callback_message_cases` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.pers` | `pers` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.pgs_create_key` | `pgs_create_key` | 9/137/380 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_pgs_key_carries_a_value_between_slots` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.pgs_create_str_key` | `pgs_create_str_key` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::pgs_init_is_sized_for_every_key_and_shared_between_slots` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.pgs_get_key_val` | `pgs_get_key_val` | 4/30/739 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_pgs_key_carries_a_value_between_slots` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.pgs_get_str_key_val` | `pgs_get_str_key_val` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::pgs_init_is_sized_for_every_key_and_shared_between_slots` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.pgs_key_exists` | `pgs_key_exists` | 2/26/340 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.pgs_set_key_val` | `pgs_set_key_val` | 9/137/1158 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_pgs_key_carries_a_value_between_slots` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.pgs_set_str_key_val` | `pgs_set_str_key_val` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::pgs_init_is_sized_for_every_key_and_shared_between_slots` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.pgs_str_key_exists` | `pgs_str_key_exists` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::pgs_creation_in_note_controller_and_ui_callbacks_is_shared` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.play_note` | `play_note` | 11/159/3951 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.pow` | `pow` | 4/28/334 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.purge_group` | `purge_group` | 11/163/62351 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_init_and_callback_message_cases` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.random` | `random` | 8/106/2180 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.read_persistent_var` | `read_persistent_var` | 10/148/20787 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_saved_menu_restores_the_entry_at_its_index` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.real` | `real` | 2/26/2203 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.real_to_int` | `real_to_int` | 7/99/273119 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_real_zero_over_zero_converts_as_kontakt_does` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.redirect_output` | `redirect_output` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_note_can_be_redirected_to_a_bus` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.remove_keyrange` | `remove_keyrange` | 5/89/34420 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.reset_ksp_timer` | `reset_ksp_timer` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_init_and_callback_message_cases` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.reset_nks_nav` | `reset_nks_nav` | 1/25/49 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.reset_rls_trig_counter` | `reset_rls_trig_counter` | 5/84/184 | L2 `crates/app/host/tests/ksp_callbacks.rs::reset_rls_trig_counter_restarts_the_release_triggers_decay` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.round` | `round` | 7/103/43638 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.save_array` | `save_array` | 6/84/143 | L2 `crates/app/host/tests/rack_state_and_presets.rs::an_array_saved_by_dialog_loads_back_from_the_file_picked` (`3f7d5d6236`) |
| `L2` | `kontakt.ksp.cmd.save_array_str` | `save_array_str` | 2/7/61 | L2 `crates/app/host/tests/rack_state_and_presets.rs::an_array_saved_by_path_loads_back_and_a_file_of_another_array_does_not` (`3f7d5d6236`) |
| `L2` | `kontakt.ksp.cmd.save_midi_file` | `save_midi_file` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_object_rescales_ticks_to_960_ppq_honors_export_area_idx_and_keeps_mf_get_mark_zero` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.search` | `search` | 10/151/58646 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_control_help` | `set_control_help` | 3/51/1611 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.set_control_par` | `set_control_par` | 11/163/4192547 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_arr` | `set_control_par_arr` | 4/28/175 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_draws_a_table_step_by_step` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_real` | `set_control_par_real` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_real_arr` | `set_control_par_real_arr` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_str` | `set_control_par_str` | 11/163/469875 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_str_arr` | `set_control_par_str_arr` | 2/26/1226 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_controller` | `set_controller` | 9/145/2698 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_scripts_own_controller_moves_a_view_switch_linked_to_it` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_engine_par` | `set_engine_par` | 11/163/232156 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_engine_par_m` | `set_engine_par_m` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_multi_engine_par_m_changes_rendered_audio_and_reads_back` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.set_event_mark` | `set_event_mark` | 2/25/60 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_event_par` | `set_event_par` | 8/124/1321 | L2 `crates/app/host/tests/ksp_callbacks.rs::group_names_selected_zones_and_the_event_par_array` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_event_par_arr` | `set_event_par_arr` | 8/131/8721 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_sends_a_note_its_modulation_value` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_global_key` | `set_global_key` | 1/11/33 | L2 `crates/app/host/tests/formats.rs::microtuning_scala_19tet_and_just_intonation_shift_audio_pitch` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_global_scale` | `set_global_scale` | 1/11/33 | L2 `crates/app/host/tests/formats.rs::microtuning_scala_19tet_and_just_intonation_shift_audio_pitch` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_key_color` | `set_key_color` | 11/163/314323 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_key_name` | `set_key_name` | 6/112/124343 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_key_pressed` | `set_key_pressed` | 7/127/55664 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::script_key_colours_reach_the_keybed` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.set_key_pressed_support` | `set_key_pressed_support` | 6/126/150 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::script_key_colours_reach_the_keybed` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.set_key_type` | `set_key_type` | 8/130/295340 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_keyrange` | `set_keyrange` | 5/87/158295 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_knob_defval` | `set_knob_defval` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_knob_label` | `set_knob_label` | 4/58/1247 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_7.kspp` (`90ac94d104`) |
| `L2` | `kontakt.ksp.cmd.set_knob_unit` | `set_knob_unit` | 4/58/307 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.set_listener` | `set_listener` | 10/136/380 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_listener_timer_runs_its_callback` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_loop_par` | `set_loop_par` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_map_editor_event_color` | `set_map_editor_event_color` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.set_menu_item_str` | `set_menu_item_str` | 7/105/46605 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_menu_item_value` | `set_menu_item_value` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_menu_item_visibility` | `set_menu_item_visibility` | 7/105/185066 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_midi` | `set_midi` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::wildcard_note_off_ends_note_on_port_b` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_nks_nav_name` | `set_nks_nav_name` | 1/25/1298 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_nks_nav_par` | `set_nks_nav_par` | 1/25/5549 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_note_controller` | `set_note_controller` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::note_controller_reaches_the_other_slots_only` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_nrpn` | `set_nrpn` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_set_rpn_and_set_nrpn_emit_real_14bit_midi_cc_sequences` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.set_num_user_zones` | `set_num_user_zones` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_poly_at` | `set_poly_at` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_rpn` | `set_rpn` | 1/11/77 | L2 `crates/engine/engine/tests/ksp.rs::ksp_set_rpn_and_set_nrpn_emit_real_14bit_midi_cc_sequences` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.set_sample` | `set_sample` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_script_title` | `set_script_title` | 11/163/307 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.set_skin_offset` | `set_skin_offset` | 5/31/49 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::a_page_the_script_moves_after_init_refreshes_without_rebuilding_widgets` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.set_snapshot_type` | `set_snapshot_type` | 4/30/30 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::snapshot_recall_uses_unmutated_base_plan_applies_snapshot_state_and_resolves_nksn_skins` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_table_steps_shown` | `set_table_steps_shown` | 2/26/398 | L2 `crates/app/host/tests/oracle_probes.rs::tools/ksp-ui/probes/hiding.ksp` (`dcc933a451`) |
| `L2` | `kontakt.ksp.cmd.set_text` | `set_text` | 6/78/9730 | L2 `crates/app/host/tests/rack_routing_and_audio.rs::lifecycle_zero_idle_look_and_capture_across_100_blocks` (`ec1ac53524`) |
| `L2` | `kontakt.ksp.cmd.set_ui_color` | `set_ui_color` | 2/50/50 | L2 `crates/engine/engine/tests/ksp.rs::ksp_control_par_real_and_page_look_round_trip_in_ui_store` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.set_ui_height` | `set_ui_height` | 2/14/28 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_ui_height_px` | `set_ui_height_px` | 11/163/224 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.set_ui_wf_property` | `set_ui_wf_property` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::waveform_text_lines_custom_ids_and_messages_reach_the_tree` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.set_ui_width_px` | `set_ui_width_px` | 8/128/153 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`f877594410`) |
| `L2` | `kontakt.ksp.cmd.set_voice_limit` | `set_voice_limit` | 1/1/2 | L2 `crates/engine/engine/tests/ksp.rs::ksp_scales_global_key_and_subscribe_async_mutate_real_state` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.set_zone_par` | `set_zone_par` | 1/25/150 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.sgn` | `sgn` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sh_left` | `sh_left` | 7/113/1070 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sh_right` | `sh_right` | 7/127/6796 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.show_library_tab` | `show_library_tab` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::a_saved_text_array_reads_back_mid_init_and_fonts_get_ids` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.signbit` | `signbit` | 1/25/175 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sin` | `sin` | 5/101/105 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sort` | `sort` | 3/26/118 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sqrt` | `sqrt` | 2/26/151 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.stop_wait` | `stop_wait` | 3/75/1028 | L2 `crates/app/host/tests/ksp_callbacks.rs::stop_wait_ends_the_current_wait_or_every_wait` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.subscribe_async` | `subscribe_async` | 1/11/22 | L2 `crates/engine/engine/tests/ksp.rs::ksp_scales_global_key_and_subscribe_async_mutate_real_state` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.tan` | `tan` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_7_ksp_commands_to_100_percent` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.ticks_to_ms` | `ticks_to_ms` | 3/50/168 | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.wait` | `wait` | 11/145/5360 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_callback_knows_its_event_after_a_wait` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.wait_async` | `wait_async` | 3/32/156 | L2 `crates/app/host/tests/ksp_params.rs::wait_async_holds_until_the_effect_type_is_installed` (`423b91c058`) |
| `L2` | `kontakt.ksp.cmd.wait_ticks` | `wait_ticks` | — | L2 `crates/engine/engine/tests/ksp.rs::multi_script_player_routing_channel_gate_and_sample_offset_waits` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.watch_array_idx` | `watch_array_idx` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.watch_var` | `watch_var` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.cmd.will_never_terminate` | `will_never_terminate` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.zone_slice_idx_loop_end` | `zone_slice_idx_loop_end` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_zone_slice_queries_match_kontakt_8_13_1` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.zone_slice_idx_loop_start` | `zone_slice_idx_loop_start` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_zone_slice_queries_match_kontakt_8_13_1` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.zone_slice_length` | `zone_slice_length` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_zone_slice_queries_match_kontakt_8_13_1` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.zone_slice_loop_count` | `zone_slice_loop_count` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_zone_slice_queries_match_kontakt_8_13_1` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.zone_slice_start` | `zone_slice_start` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_zone_slice_queries_match_kontakt_8_13_1` (`fe6f11139b`) |

</details>

<details><summary><b>kontakt.ksp.control_pars</b> — 94 symbols (L0:0 · L1:0 · L2:94 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_ACTIVE_INDEX` | `$CONTROL_PAR_ACTIVE_INDEX` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_ALLOW_AUTOMATION` | `$CONTROL_PAR_ALLOW_AUTOMATION` | 10/162/9316 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_AUTOMATION_ID` | `$CONTROL_PAR_AUTOMATION_ID` | 7/105/5107 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_AUTOMATION_NAME` | `$CONTROL_PAR_AUTOMATION_NAME` | 8/130/5751 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_7.kspp` (`90ac94d104`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_BAR_COLOR` | `$CONTROL_PAR_BAR_COLOR` | 1/1/26 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_BASEPATH` | `$CONTROL_PAR_BASEPATH` | 2/7/31 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_7.kspp` (`90ac94d104`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_BG_ALPHA` | `$CONTROL_PAR_BG_ALPHA` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_BG_COLOR` | `$CONTROL_PAR_BG_COLOR` | 3/3/24 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_COLUMN_WIDTH` | `$CONTROL_PAR_COLUMN_WIDTH` | 2/7/7 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_CURSOR_PICTURE` | `$CONTROL_PAR_CURSOR_PICTURE` | 1/1/1 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_CUSTOM_ID` | `$CONTROL_PAR_CUSTOM_ID` | 1/25/133 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_par_custom_id.kspp` (`65aea45257`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_DEFAULT_VALUE` | `$CONTROL_PAR_DEFAULT_VALUE` | 11/163/38199 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_DISABLE_TEXT_SHIFTING` | `$CONTROL_PAR_DISABLE_TEXT_SHIFTING` | 1/1/2 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_DND_ACCEPT_ARRAY` | `$CONTROL_PAR_DND_ACCEPT_ARRAY` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_DND_ACCEPT_AUDIO` | `$CONTROL_PAR_DND_ACCEPT_AUDIO` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_DND_ACCEPT_MIDI` | `$CONTROL_PAR_DND_ACCEPT_MIDI` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_DND_BEHAVIOUR` | `$CONTROL_PAR_DND_BEHAVIOUR` | 1/11/22 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_8.kspp` (`e33da00edc`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_FILEPATH` | `$CONTROL_PAR_FILEPATH` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_7.kspp` (`90ac94d104`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_FILE_TYPE` | `$CONTROL_PAR_FILE_TYPE` | 2/7/7 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_FONT_TYPE` | `$CONTROL_PAR_FONT_TYPE` | 10/138/272189 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_FONT_TYPE_OFF_HOVER` | `$CONTROL_PAR_FONT_TYPE_OFF_HOVER` | 1/1/4 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_FONT_TYPE_OFF_PRESSED` | `$CONTROL_PAR_FONT_TYPE_OFF_PRESSED` | 1/1/4 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_FONT_TYPE_ON` | `$CONTROL_PAR_FONT_TYPE_ON` | 1/1/4 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_FONT_TYPE_ON_HOVER` | `$CONTROL_PAR_FONT_TYPE_ON_HOVER` | 1/1/4 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_FONT_TYPE_ON_PRESSED` | `$CONTROL_PAR_FONT_TYPE_ON_PRESSED` | 1/1/4 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_GRID_HEIGHT` | `$CONTROL_PAR_GRID_HEIGHT` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_GRID_WIDTH` | `$CONTROL_PAR_GRID_WIDTH` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_GRID_X` | `$CONTROL_PAR_GRID_X` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_GRID_Y` | `$CONTROL_PAR_GRID_Y` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_HEIGHT` | `$CONTROL_PAR_HEIGHT` | 11/151/355781 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_HELP` | `$CONTROL_PAR_HELP` | 7/105/3712 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_7.kspp` (`90ac94d104`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_HIDE` | `$CONTROL_PAR_HIDE` | 11/163/1302166 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_10.kspp` (`4e42c00aba`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_IDENTIFIER` | `$CONTROL_PAR_IDENTIFIER` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_7.kspp` (`90ac94d104`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_KEY` | `$CONTROL_PAR_KEY` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_control_pars_key_wavetable_identifier_and_none` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_KEY_ALT` | `$CONTROL_PAR_KEY_ALT` | 7/87/1267 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_15.kspp` (`4defe2a78f`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_KEY_CONTROL` | `$CONTROL_PAR_KEY_CONTROL` | 8/136/5105 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_15.kspp` (`4defe2a78f`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_KEY_SHIFT` | `$CONTROL_PAR_KEY_SHIFT` | 4/34/55 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_15.kspp` (`4defe2a78f`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_LABEL` | `$CONTROL_PAR_LABEL` | 8/130/31155 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_MAX_VALUE` | `$CONTROL_PAR_MAX_VALUE` | 1/25/925 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_MIDI_EXPORT_AREA_IDX` | `$CONTROL_PAR_MIDI_EXPORT_AREA_IDX` | 1/11/22 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_MIN_VALUE` | `$CONTROL_PAR_MIN_VALUE` | 1/25/550 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_MOUSE_BEHAVIOUR` | `$CONTROL_PAR_MOUSE_BEHAVIOUR` | 10/138/3979 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_MOUSE_BEHAVIOUR_X` | `$CONTROL_PAR_MOUSE_BEHAVIOUR_X` | 1/1/2 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_MOUSE_BEHAVIOUR_Y` | `$CONTROL_PAR_MOUSE_BEHAVIOUR_Y` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_MOUSE_MODE` | `$CONTROL_PAR_MOUSE_MODE` | 1/1/1 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_NKS_NUM_VALUES` | `$CONTROL_PAR_NKS_NUM_VALUES` | 1/25/700 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_NKS_STR_VALUES` | `$CONTROL_PAR_NKS_STR_VALUES` | 1/25/1225 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_NKS_STYLE` | `$CONTROL_PAR_NKS_STYLE` | 1/25/948 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_NKS_TYPE` | `$CONTROL_PAR_NKS_TYPE` | 1/25/1126 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_NONE` | `$CONTROL_PAR_NONE` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_8.kspp` (`e33da00edc`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_NUM_ITEMS` | `$CONTROL_PAR_NUM_ITEMS` | 2/26/30 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_OFF_COLOR` | `$CONTROL_PAR_OFF_COLOR` | 3/3/24 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_2.kspp` (`10818eadf5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_ON_COLOR` | `$CONTROL_PAR_ON_COLOR` | 3/3/24 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_2.kspp` (`10818eadf5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_OVERLOAD_COLOR` | `$CONTROL_PAR_OVERLOAD_COLOR` | 1/1/4 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_2.kspp` (`10818eadf5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_PARALLAX_X` | `$CONTROL_PAR_PARALLAX_X` | 1/1/1 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_PARALLAX_Y` | `$CONTROL_PAR_PARALLAX_Y` | 1/1/1 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_PARENT_PANEL` | `$CONTROL_PAR_PARENT_PANEL` | 3/13/711 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_PEAK_COLOR` | `$CONTROL_PAR_PEAK_COLOR` | 2/2/8 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_PICTURE` | `$CONTROL_PAR_PICTURE` | 11/163/297498 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_PICTURE_STATE` | `$CONTROL_PAR_PICTURE_STATE` | 7/105/39194 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_POS_X` | `$CONTROL_PAR_POS_X` | 11/163/714659 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_POS_Y` | `$CONTROL_PAR_POS_Y` | 11/163/725932 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_10.kspp` (`4e42c00aba`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_RANGE_MAX` | `$CONTROL_PAR_RANGE_MAX` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_RANGE_MIN` | `$CONTROL_PAR_RANGE_MIN` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_RECEIVE_DRAG_EVENTS` | `$CONTROL_PAR_RECEIVE_DRAG_EVENTS` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_SELECTED_ITEM_IDX` | `$CONTROL_PAR_SELECTED_ITEM_IDX` | 3/17/60 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_SHORT_NAME` | `$CONTROL_PAR_SHORT_NAME` | 1/25/2480 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_7.kspp` (`90ac94d104`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_SHOW_ARROWS` | `$CONTROL_PAR_SHOW_ARROWS` | 5/98/2468 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_SLICEMARKERS_COLOR` | `$CONTROL_PAR_SLICEMARKERS_COLOR` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_TEXT` | `$CONTROL_PAR_TEXT` | 11/163/129761 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_11.kspp` (`b4e9aa5d4b`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_TEXTLINE` | `$CONTROL_PAR_TEXTLINE` | 3/27/32 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_11.kspp` (`b4e9aa5d4b`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_TEXTPOS_Y` | `$CONTROL_PAR_TEXTPOS_Y` | 10/138/11957 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_14.kspp` (`5cbc9a7368`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_TEXT_ALIGNMENT` | `$CONTROL_PAR_TEXT_ALIGNMENT` | 11/163/13370 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_TYPE` | `$CONTROL_PAR_TYPE` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_UNIT` | `$CONTROL_PAR_UNIT` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_VALUE` | `$CONTROL_PAR_VALUE` | 11/163/332430 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_VALUEPOS_Y` | `$CONTROL_PAR_VALUEPOS_Y` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_VERTICAL` | `$CONTROL_PAR_VERTICAL` | 3/3/24 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_2.kspp` (`10818eadf5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVETABLE` | `$CONTROL_PAR_WAVETABLE` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_control_pars_key_wavetable_identifier_and_none` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVETABLE_ALPHA` | `$CONTROL_PAR_WAVETABLE_ALPHA` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVETABLE_COLOR` | `$CONTROL_PAR_WAVETABLE_COLOR` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVETABLE_END_ALPHA` | `$CONTROL_PAR_WAVETABLE_END_ALPHA` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVETABLE_END_COLOR` | `$CONTROL_PAR_WAVETABLE_END_COLOR` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVE_ALPHA` | `$CONTROL_PAR_WAVE_ALPHA` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVE_COLOR` | `$CONTROL_PAR_WAVE_COLOR` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVE_CURSOR_COLOR` | `$CONTROL_PAR_WAVE_CURSOR_COLOR` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVE_END_ALPHA` | `$CONTROL_PAR_WAVE_END_ALPHA` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_2.kspp` (`10818eadf5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVE_END_COLOR` | `$CONTROL_PAR_WAVE_END_COLOR` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WF_VIS_MODE` | `$CONTROL_PAR_WF_VIS_MODE` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WIDTH` | `$CONTROL_PAR_WIDTH` | 11/163/522804 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WT_VIS_MODE` | `$CONTROL_PAR_WT_VIS_MODE` | 1/1/3 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_2.kspp` (`10818eadf5`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WT_ZONE` | `$CONTROL_PAR_WT_ZONE` | 1/1/5 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_ZERO_LINE_COLOR` | `$CONTROL_PAR_ZERO_LINE_COLOR` | 1/1/4 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_Z_LAYER` | `$CONTROL_PAR_Z_LAYER` | 7/123/11835 | L2 `crates/app/host/tests/oracle_probes.rs::tools/ksp-ui/probes/layers.ksp` (`2d308696f3`) |

</details>

<details><summary><b>kontakt.ksp.engine_pars</b> — 708 symbols (L0:0 · L1:0 · L2:708 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.par.ENGINE_PAR_AC_BASS` | `$ENGINE_PAR_AC_BASS` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_AC_BRILLIANTVOLUME` | `$ENGINE_PAR_AC_BRILLIANTVOLUME` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_AC_MONO` | `$ENGINE_PAR_AC_MONO` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_AC_NORMALVOLUME` | `$ENGINE_PAR_AC_NORMALVOLUME` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_AC_TONECUT` | `$ENGINE_PAR_AC_TONECUT` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_AC_TREBLE` | `$ENGINE_PAR_AC_TREBLE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_AC_TREMOLODEPTH` | `$ENGINE_PAR_AC_TREMOLODEPTH` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_AC_TREMOLOSPEED` | `$ENGINE_PAR_AC_TREMOLOSPEED` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_ATK_CURVE` | `$ENGINE_PAR_ATK_CURVE` | 7/91/60998 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_atk_curve_reshapes_amp_envelope_audio` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_ATTACK` | `$ENGINE_PAR_ATTACK` | 10/142/64625 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_ATTACK_UNIT` | `$ENGINE_PAR_ATTACK_UNIT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_AUX_LEVEL_0` | `$ENGINE_PAR_AUX_LEVEL_0` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_AUX_LEVEL_1` | `$ENGINE_PAR_AUX_LEVEL_1` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_AUX_LEVEL_2` | `$ENGINE_PAR_AUX_LEVEL_2` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_AUX_LEVEL_3` | `$ENGINE_PAR_AUX_LEVEL_3` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_BANDWIDTH` | `$ENGINE_PAR_BANDWIDTH` | 1/25/100 | L2 `crates/format/kontakt/tests/pb_kontakt_fx_mod_proofs.rs::ksp_sendlevel_smoothed_gain_bandwidth_dl_time_unit_and_start_criteria_prove_audio_deltas` (`bc22afe2f7`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_BASS` | `$ENGINE_PAR_BASSINVADER_BASS` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_BOOST` | `$ENGINE_PAR_BASSINVADER_BOOST` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_HI_BOOST` | `$ENGINE_PAR_BASSINVADER_HI_BOOST` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_HI_MID` | `$ENGINE_PAR_BASSINVADER_HI_MID` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_LO_CUT` | `$ENGINE_PAR_BASSINVADER_LO_CUT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_LO_MID` | `$ENGINE_PAR_BASSINVADER_LO_MID` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_MASTER` | `$ENGINE_PAR_BASSINVADER_MASTER` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_MID_CONTOUR` | `$ENGINE_PAR_BASSINVADER_MID_CONTOUR` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_MONO` | `$ENGINE_PAR_BASSINVADER_MONO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_TREBLE` | `$ENGINE_PAR_BASSINVADER_TREBLE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSINVADER_VOLUME` | `$ENGINE_PAR_BASSINVADER_VOLUME` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_BASS` | `$ENGINE_PAR_BASSPRO_BASS` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_BRIGHT` | `$ENGINE_PAR_BASSPRO_BRIGHT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_DRIVE` | `$ENGINE_PAR_BASSPRO_DRIVE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GAIN` | `$ENGINE_PAR_BASSPRO_GAIN` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ` | `$ENGINE_PAR_BASSPRO_GEQ` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_10K` | `$ENGINE_PAR_BASSPRO_GEQ_10K` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_180` | `$ENGINE_PAR_BASSPRO_GEQ_180` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_1K` | `$ENGINE_PAR_BASSPRO_GEQ_1K` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_2K` | `$ENGINE_PAR_BASSPRO_GEQ_2K` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_300` | `$ENGINE_PAR_BASSPRO_GEQ_300` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_40` | `$ENGINE_PAR_BASSPRO_GEQ_40` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_4K` | `$ENGINE_PAR_BASSPRO_GEQ_4K` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_500` | `$ENGINE_PAR_BASSPRO_GEQ_500` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_90` | `$ENGINE_PAR_BASSPRO_GEQ_90` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_GEQ_VOLUME` | `$ENGINE_PAR_BASSPRO_GEQ_VOLUME` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_MASTER` | `$ENGINE_PAR_BASSPRO_MASTER` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_MID` | `$ENGINE_PAR_BASSPRO_MID` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_MIDFREQ` | `$ENGINE_PAR_BASSPRO_MIDFREQ` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_MONO` | `$ENGINE_PAR_BASSPRO_MONO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_TREBLE` | `$ENGINE_PAR_BASSPRO_TREBLE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_ULTRAHI` | `$ENGINE_PAR_BASSPRO_ULTRAHI` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BASSPRO_ULTRALO` | `$ENGINE_PAR_BASSPRO_ULTRALO` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATMASHER_GATE` | `$ENGINE_PAR_BEATMASHER_GATE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATMASHER_LENGTH` | `$ENGINE_PAR_BEATMASHER_LENGTH` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATMASHER_MASH` | `$ENGINE_PAR_BEATMASHER_MASH` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATMASHER_MIX` | `$ENGINE_PAR_BEATMASHER_MIX` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATMASHER_REVERSE` | `$ENGINE_PAR_BEATMASHER_REVERSE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATMASHER_ROTATE` | `$ENGINE_PAR_BEATMASHER_ROTATE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATMASHER_WRAP` | `$ENGINE_PAR_BEATMASHER_WRAP` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATSLICER_BUZZ` | `$ENGINE_PAR_BEATSLICER_BUZZ` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATSLICER_GATE` | `$ENGINE_PAR_BEATSLICER_GATE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATSLICER_MIX` | `$ENGINE_PAR_BEATSLICER_MIX` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATSLICER_PATTERN` | `$ENGINE_PAR_BEATSLICER_PATTERN` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATSLICER_SLICE` | `$ENGINE_PAR_BEATSLICER_SLICE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATSLICER_STYLE` | `$ENGINE_PAR_BEATSLICER_STYLE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BEATSLICER_TWOBARS` | `$ENGINE_PAR_BEATSLICER_TWOBARS` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BIGFUZZ_BASS` | `$ENGINE_PAR_BIGFUZZ_BASS` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BIGFUZZ_MONO` | `$ENGINE_PAR_BIGFUZZ_MONO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BIGFUZZ_SUSTAIN` | `$ENGINE_PAR_BIGFUZZ_SUSTAIN` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BIGFUZZ_TONE` | `$ENGINE_PAR_BIGFUZZ_TONE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BIGFUZZ_TREBLE` | `$ENGINE_PAR_BIGFUZZ_TREBLE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_BITS` | `$ENGINE_PAR_BITE_BITS` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_CRUNCH` | `$ENGINE_PAR_BITE_CRUNCH` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_DC_QUANT` | `$ENGINE_PAR_BITE_DC_QUANT` | 1/25/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_DITHER` | `$ENGINE_PAR_BITE_DITHER` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_EXPAND` | `$ENGINE_PAR_BITE_EXPAND` | 1/25/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_FREQUENCY` | `$ENGINE_PAR_BITE_FREQUENCY` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_HPF` | `$ENGINE_PAR_BITE_HPF` | 1/25/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_JITTER` | `$ENGINE_PAR_BITE_JITTER` | 1/25/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_MIX` | `$ENGINE_PAR_BITE_MIX` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_POSTFILTER` | `$ENGINE_PAR_BITE_POSTFILTER` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_PREFILTER` | `$ENGINE_PAR_BITE_PREFILTER` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_bite_all_10_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITE_SATURATE` | `$ENGINE_PAR_BITE_SATURATE` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BITS` | `$ENGINE_PAR_BITS` | 2/2/5 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_BREAK` | `$ENGINE_PAR_BREAK` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_BW1` | `$ENGINE_PAR_BW1` | 2/2/4 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BW2` | `$ENGINE_PAR_BW2` | 2/2/4 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_BW3` | `$ENGINE_PAR_BW3` | 2/2/4 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CABINET_TYPE` | `$ENGINE_PAR_CABINET_TYPE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::cabinet_live_ksp_models_size_air_and_bipolar_tone` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CB_AIR` | `$ENGINE_PAR_CB_AIR` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::cabinet_live_ksp_models_size_air_and_bipolar_tone` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CB_BASS` | `$ENGINE_PAR_CB_BASS` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::cabinet_live_ksp_models_size_air_and_bipolar_tone` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CB_SIZE` | `$ENGINE_PAR_CB_SIZE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::cabinet_live_ksp_models_size_air_and_bipolar_tone` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CB_TREBLE` | `$ENGINE_PAR_CB_TREBLE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::cabinet_live_ksp_models_size_air_and_bipolar_tone` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_AMOUNT` | `$ENGINE_PAR_CHORAL_AMOUNT` | 3/27/56 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_DELAY` | `$ENGINE_PAR_CHORAL_DELAY` | 2/26/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_FEEDBACK` | `$ENGINE_PAR_CHORAL_FEEDBACK` | 3/27/131 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_INVERT_PHASE` | `$ENGINE_PAR_CHORAL_INVERT_PHASE` | 2/26/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_MIX` | `$ENGINE_PAR_CHORAL_MIX` | 3/27/56 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_MODE` | `$ENGINE_PAR_CHORAL_MODE` | 2/26/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_RATE` | `$ENGINE_PAR_CHORAL_RATE` | 3/27/74 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_SCATTER` | `$ENGINE_PAR_CHORAL_SCATTER` | 2/26/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_VOICES` | `$ENGINE_PAR_CHORAL_VOICES` | 3/27/149 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CHORAL_WIDTH` | `$ENGINE_PAR_CHORAL_WIDTH` | 3/27/38 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CH_DEPTH` | `$ENGINE_PAR_CH_DEPTH` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CH_PHASE` | `$ENGINE_PAR_CH_PHASE` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CH_SPEED` | `$ENGINE_PAR_CH_SPEED` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CH_SPEED_UNIT` | `$ENGINE_PAR_CH_SPEED_UNIT` | — | L2 `crates/format/kontakt/tests/w1_filter_fx_format_parity.rs::flair_and_legacy_mod_fx_sync_units_switch_between_hz_and_beats` (`ee06081d4e`) |
| `L2` | `kontakt.par.ENGINE_PAR_COMP_ATTACK` | `$ENGINE_PAR_COMP_ATTACK` | 3/5/34 | L2 `crates/app/host/tests/ksp_params.rs::effect_subtype_switches_a_filter_to_its_slots_shape` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_COMP_DECAY` | `$ENGINE_PAR_COMP_DECAY` | 3/5/34 | L2 `crates/app/host/tests/ksp_params.rs::effect_subtype_switches_a_filter_to_its_slots_shape` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_COMP_LINK` | `$ENGINE_PAR_COMP_LINK` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_COMP_TYPE` | `$ENGINE_PAR_COMP_TYPE` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_CS_DISTORTION` | `$ENGINE_PAR_CS_DISTORTION` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CS_HIGH` | `$ENGINE_PAR_CS_HIGH` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CS_LEVEL` | `$ENGINE_PAR_CS_LEVEL` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CS_LOW` | `$ENGINE_PAR_CS_LOW` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CS_MONO` | `$ENGINE_PAR_CS_MONO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CT_BALLS` | `$ENGINE_PAR_CT_BALLS` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CT_BASS` | `$ENGINE_PAR_CT_BASS` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CT_DISTORTION` | `$ENGINE_PAR_CT_DISTORTION` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CT_FILTER` | `$ENGINE_PAR_CT_FILTER` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CT_MONO` | `$ENGINE_PAR_CT_MONO` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CT_TONE` | `$ENGINE_PAR_CT_TONE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CT_TREBLE` | `$ENGINE_PAR_CT_TREBLE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_CT_VOLUME` | `$ENGINE_PAR_CT_VOLUME` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CUTOFF` | `$ENGINE_PAR_CUTOFF` | 4/30/296 | L2 `crates/app/host/tests/ksp_params.rs::slot_knobs_move_a_filters_fields_through_the_slots_own_laws` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_CW_MONO` | `$ENGINE_PAR_CW_MONO` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::cry_wah_live_ksp_sweeps_peak_frequency_and_drags_smoothly` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_CW_PEDAL` | `$ENGINE_PAR_CW_PEDAL` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::cry_wah_live_ksp_sweeps_peak_frequency_and_drags_smoothly` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_DAMPING` | `$ENGINE_PAR_DAMPING` | 3/3/15 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DECAY` | `$ENGINE_PAR_DECAY` | 9/145/14976 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_DECAY1` | `$ENGINE_PAR_DECAY1` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_DECAY1_UNIT` | `$ENGINE_PAR_DECAY1_UNIT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_DECAY2` | `$ENGINE_PAR_DECAY2` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_DECAY2_UNIT` | `$ENGINE_PAR_DECAY2_UNIT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_DECAY_UNIT` | `$ENGINE_PAR_DECAY_UNIT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_AMOUNTA` | `$ENGINE_PAR_DIRT_AMOUNTA` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_AMOUNTB` | `$ENGINE_PAR_DIRT_AMOUNTB` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_BIASA` | `$ENGINE_PAR_DIRT_BIASA` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_BIASB` | `$ENGINE_PAR_DIRT_BIASB` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_BLEND` | `$ENGINE_PAR_DIRT_BLEND` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_DRIVEA` | `$ENGINE_PAR_DIRT_DRIVEA` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_DRIVEB` | `$ENGINE_PAR_DIRT_DRIVEB` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_MIX` | `$ENGINE_PAR_DIRT_MIX` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_MODEA` | `$ENGINE_PAR_DIRT_MODEA` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_MODEB` | `$ENGINE_PAR_DIRT_MODEB` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_ROUTING` | `$ENGINE_PAR_DIRT_ROUTING` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_SAFETYA` | `$ENGINE_PAR_DIRT_SAFETYA` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_SAFETYB` | `$ENGINE_PAR_DIRT_SAFETYB` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_TILTA` | `$ENGINE_PAR_DIRT_TILTA` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DIRT_TILTB` | `$ENGINE_PAR_DIRT_TILTB` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DISTORTION_TYPE` | `$ENGINE_PAR_DISTORTION_TYPE` | 2/2/13 | L2 `crates/format/kontakt/tests/pb_kontakt_fx_mod_proofs.rs::ksp_distortion_type_and_ds_mono_produce_audio_deltas` (`bc22afe2f7`) |
| `L2` | `kontakt.par.ENGINE_PAR_DL_DAMPING` | `$ENGINE_PAR_DL_DAMPING` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DL_FEEDBACK` | `$ENGINE_PAR_DL_FEEDBACK` | 2/2/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DL_PAN` | `$ENGINE_PAR_DL_PAN` | 2/2/4 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DL_TIME` | `$ENGINE_PAR_DL_TIME` | 2/2/8 | L2 `crates/app/host/tests/ksp_params.rs::effect_subtype_keeps_the_cutoff_setting_through_the_new_law` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_DL_TIME_UNIT` | `$ENGINE_PAR_DL_TIME_UNIT` | 1/1/2 | L2 `crates/format/kontakt/tests/pb_kontakt_fx_mod_proofs.rs::ksp_sendlevel_smoothed_gain_bandwidth_dl_time_unit_and_start_criteria_prove_audio_deltas` (`bc22afe2f7`) |
| `L2` | `kontakt.par.ENGINE_PAR_DRIVE` | `$ENGINE_PAR_DRIVE` | 3/3/15 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DS_BASS` | `$ENGINE_PAR_DS_BASS` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DS_DRIVE` | `$ENGINE_PAR_DS_DRIVE` | 2/2/19 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DS_MID` | `$ENGINE_PAR_DS_MID` | 2/2/19 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DS_MONO` | `$ENGINE_PAR_DS_MONO` | 1/1/1 | L2 `crates/format/kontakt/tests/pb_kontakt_fx_mod_proofs.rs::ksp_distortion_type_and_ds_mono_produce_audio_deltas` (`bc22afe2f7`) |
| `L2` | `kontakt.par.ENGINE_PAR_DS_TONE` | `$ENGINE_PAR_DS_TONE` | 2/2/19 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DS_TREBLE` | `$ENGINE_PAR_DS_TREBLE` | 2/2/19 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_DS_VOLUME` | `$ENGINE_PAR_DS_VOLUME` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_EFFECT_BYPASS` | `$ENGINE_PAR_EFFECT_BYPASS` | 9/131/650 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::lfo_sine_send_dry_irc_predelay_and_bypass_displays_and_law_table` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EFFECT_SUBTYPE` | `$ENGINE_PAR_EFFECT_SUBTYPE` | 5/31/339 | L2 `crates/app/host/tests/ksp_params.rs::effect_subtype_switches_a_filter_to_its_slots_shape` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_EFFECT_TYPE` | `$ENGINE_PAR_EFFECT_TYPE` | 6/102/224 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ring_modulator_live_ksp_sidebands_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_ENVELOPE_ORDER` | `$ENGINE_PAR_ENVELOPE_ORDER` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_ENVF_ADAPTION` | `$ENGINE_PAR_ENVF_ADAPTION` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_ENVF_ATTACK` | `$ENGINE_PAR_ENVF_ATTACK` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_ENVF_GAIN_BOOST` | `$ENGINE_PAR_ENVF_GAIN_BOOST` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_ENVF_RELEASE` | `$ENGINE_PAR_ENVF_RELEASE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_ENV_AHD` | `$ENGINE_PAR_ENV_AHD` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_ENV_DBD_EASY` | `$ENGINE_PAR_ENV_DBD_EASY` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_DRIVE` | `$ENGINE_PAR_EPP_DRIVE` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_DRIVE_MODE` | `$ENGINE_PAR_EPP_DRIVE_MODE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_ELECTRIC_C_BRILLIANT` | `$ENGINE_PAR_EPP_ELECTRIC_C_BRILLIANT` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ep_preamps_8_13_constants_compile_and_drive_dsp_modes` (`688d7d8e2d`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_ELECTRIC_C_MEDIUM` | `$ENGINE_PAR_EPP_ELECTRIC_C_MEDIUM` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_ELECTRIC_C_SOFT` | `$ENGINE_PAR_EPP_ELECTRIC_C_SOFT` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_ELECTRIC_C_TREBLE` | `$ENGINE_PAR_EPP_ELECTRIC_C_TREBLE` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_EQ_BASS` | `$ENGINE_PAR_EPP_EQ_BASS` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_EQ_MID` | `$ENGINE_PAR_EPP_EQ_MID` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_EQ_MODE` | `$ENGINE_PAR_EPP_EQ_MODE` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ep_preamps_8_13_constants_compile_and_drive_dsp_modes` (`688d7d8e2d`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_EQ_TREBLE` | `$ENGINE_PAR_EPP_EQ_TREBLE` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_MONO` | `$ENGINE_PAR_EPP_MONO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_PASSIVE_BASS` | `$ENGINE_PAR_EPP_PASSIVE_BASS` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_TREMOLO_AMOUNT` | `$ENGINE_PAR_EPP_TREMOLO_AMOUNT` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ep_preamps_8_13_constants_compile_and_drive_dsp_modes` (`688d7d8e2d`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_TREMOLO_MODE` | `$ENGINE_PAR_EPP_TREMOLO_MODE` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ep_preamps_8_13_constants_compile_and_drive_dsp_modes` (`688d7d8e2d`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_TREMOLO_RATE` | `$ENGINE_PAR_EPP_TREMOLO_RATE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_TREMOLO_RATE_UNIT` | `$ENGINE_PAR_EPP_TREMOLO_RATE_UNIT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_TREMOLO_WAVE` | `$ENGINE_PAR_EPP_TREMOLO_WAVE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_EPP_TREMOLO_WIDTH` | `$ENGINE_PAR_EPP_TREMOLO_WIDTH` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_EXP_FILTER_AMOUNT` | `$ENGINE_PAR_EXP_FILTER_AMOUNT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::dyx_aet_filter_live_ksp_morph_amount_and_core_cell_zero_output` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EXP_FILTER_MORPH` | `$ENGINE_PAR_EXP_FILTER_MORPH` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::dyx_aet_filter_live_ksp_morph_amount_and_core_cell_zero_output` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_EXTMOD_INTENSITY` | `$ENGINE_PAR_EXTMOD_INTENSITY` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_all_43_kontakt_engine_pars_are_active_and_drive_real_engine_state_and_audio` (`1ed0fe6311`) |
| `L2` | `kontakt.par.ENGINE_PAR_FCOMP_ATTACK` | `$ENGINE_PAR_FCOMP_ATTACK` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FCOMP_HQ_MODE` | `$ENGINE_PAR_FCOMP_HQ_MODE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FCOMP_INPUT` | `$ENGINE_PAR_FCOMP_INPUT` | 2/4/10 | L2 `crates/app/host/tests/ksp_params.rs::interacting_knobs_rebuild_the_slot_in_any_order` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_FCOMP_LINK` | `$ENGINE_PAR_FCOMP_LINK` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FCOMP_MAKEUP` | `$ENGINE_PAR_FCOMP_MAKEUP` | 2/4/10 | L2 `crates/app/host/tests/ksp_params.rs::interacting_knobs_rebuild_the_slot_in_any_order` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_FCOMP_MIX` | `$ENGINE_PAR_FCOMP_MIX` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FCOMP_RATIO` | `$ENGINE_PAR_FCOMP_RATIO` | 2/4/11 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FCOMP_RELEASE` | `$ENGINE_PAR_FCOMP_RELEASE` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_BYPA` | `$ENGINE_PAR_FILTER_BYPA` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_BYPB` | `$ENGINE_PAR_FILTER_BYPB` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_BYPC` | `$ENGINE_PAR_FILTER_BYPC` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_FEEDBACK` | `$ENGINE_PAR_FILTER_FEEDBACK` | — | L2 `crates/format/kontakt/tests/w1_filter_fx_format_parity.rs::dual_skf_and_monark_new_engine_pars_audibly_shape_audio_through_engine` (`ee06081d4e`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_FEEDBACK_TYPE` | `$ENGINE_PAR_FILTER_FEEDBACK_TYPE` | — | L2 `crates/format/kontakt/tests/w1_filter_fx_format_parity.rs::dual_skf_and_monark_new_engine_pars_audibly_shape_audio_through_engine` (`ee06081d4e`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_FM` | `$ENGINE_PAR_FILTER_FM` | — | L2 `crates/format/kontakt/tests/w1_filter_fx_format_parity.rs::dual_skf_and_monark_new_engine_pars_audibly_shape_audio_through_engine` (`ee06081d4e`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_GAIN` | `$ENGINE_PAR_FILTER_GAIN` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_LADDER_HQ` | `$ENGINE_PAR_FILTER_LADDER_HQ` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_RESB` | `$ENGINE_PAR_FILTER_RESB` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_RESC` | `$ENGINE_PAR_FILTER_RESC` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_SHIFTB` | `$ENGINE_PAR_FILTER_SHIFTB` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_SHIFTC` | `$ENGINE_PAR_FILTER_SHIFTC` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_TYPEA` | `$ENGINE_PAR_FILTER_TYPEA` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_TYPEB` | `$ENGINE_PAR_FILTER_TYPEB` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_TYPEC` | `$ENGINE_PAR_FILTER_TYPEC` | 1/3/9 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_AMOUNT` | `$ENGINE_PAR_FLAIR_AMOUNT` | 3/27/56 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_CHORD` | `$ENGINE_PAR_FLAIR_CHORD` | 3/27/112 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_DAMPING` | `$ENGINE_PAR_FLAIR_DAMPING` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_DETUNE` | `$ENGINE_PAR_FLAIR_DETUNE` | 2/26/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_FEEDBACK` | `$ENGINE_PAR_FLAIR_FEEDBACK` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_INVERT_PHASE` | `$ENGINE_PAR_FLAIR_INVERT_PHASE` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_MIX` | `$ENGINE_PAR_FLAIR_MIX` | 3/27/52 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_MODE` | `$ENGINE_PAR_FLAIR_MODE` | 3/27/113 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_OFFSET` | `$ENGINE_PAR_FLAIR_OFFSET` | 2/26/102 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_PITCH` | `$ENGINE_PAR_FLAIR_PITCH` | 3/27/99 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_RATE` | `$ENGINE_PAR_FLAIR_RATE` | 3/27/74 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_RATE_UNIT` | `$ENGINE_PAR_FLAIR_RATE_UNIT` | — | L2 `crates/format/kontakt/tests/w1_filter_fx_format_parity.rs::flair_and_legacy_mod_fx_sync_units_switch_between_hz_and_beats` (`ee06081d4e`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_SCANMODE` | `$ENGINE_PAR_FLAIR_SCANMODE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_VOICES` | `$ENGINE_PAR_FLAIR_VOICES` | 3/27/149 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLAIR_WIDTH` | `$ENGINE_PAR_FLAIR_WIDTH` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLEXENV_LOOP` | `$ENGINE_PAR_FLEXENV_LOOP` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLEXENV_LOOP_END` | `$ENGINE_PAR_FLEXENV_LOOP_END` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLEXENV_LOOP_START` | `$ENGINE_PAR_FLEXENV_LOOP_START` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLEXENV_NUM_STAGES` | `$ENGINE_PAR_FLEXENV_NUM_STAGES` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLEXENV_ONESHOT` | `$ENGINE_PAR_FLEXENV_ONESHOT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLEXENV_STAGE_LEVEL` | `$ENGINE_PAR_FLEXENV_STAGE_LEVEL` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLEXENV_STAGE_SLOPE` | `$ENGINE_PAR_FLEXENV_STAGE_SLOPE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FLEXENV_STAGE_TIME` | `$ENGINE_PAR_FLEXENV_STAGE_TIME` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FL_COLOR` | `$ENGINE_PAR_FL_COLOR` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FL_DEPTH` | `$ENGINE_PAR_FL_DEPTH` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FL_FEEDBACK` | `$ENGINE_PAR_FL_FEEDBACK` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FL_PHASE` | `$ENGINE_PAR_FL_PHASE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FL_SPEED` | `$ENGINE_PAR_FL_SPEED` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FL_SPEED_UNIT` | `$ENGINE_PAR_FL_SPEED_UNIT` | — | L2 `crates/format/kontakt/tests/w1_filter_fx_format_parity.rs::flair_and_legacy_mod_fx_sync_units_switch_between_hz_and_beats` (`ee06081d4e`) |
| `L2` | `kontakt.par.ENGINE_PAR_FORMANT` | `$ENGINE_PAR_FORMANT` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_FORMANT_SHARP` | `$ENGINE_PAR_FORMANT_SHARP` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FORMANT_SHIFT` | `$ENGINE_PAR_FORMANT_SHIFT` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_FORMANT_SIZE` | `$ENGINE_PAR_FORMANT_SIZE` | 2/26/102 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FORMANT_TALK` | `$ENGINE_PAR_FORMANT_TALK` | 2/26/52 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_ANTIFOLD` | `$ENGINE_PAR_FREAK_ANTIFOLD` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_BP_FILTER` | `$ENGINE_PAR_FREAK_BP_FILTER` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_BP_FREQ` | `$ENGINE_PAR_FREAK_BP_FREQ` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_CARRIER` | `$ENGINE_PAR_FREAK_CARRIER` | 1/25/25 | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_CONTOUR` | `$ENGINE_PAR_FREAK_CONTOUR` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_DEMOD` | `$ENGINE_PAR_FREAK_DEMOD` | 1/25/25 | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_FEEDBACK` | `$ENGINE_PAR_FREAK_FEEDBACK` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_FREQUENCY` | `$ENGINE_PAR_FREAK_FREQUENCY` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_GATE` | `$ENGINE_PAR_FREAK_GATE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_HARMONICS` | `$ENGINE_PAR_FREAK_HARMONICS` | 1/25/75 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_MIX` | `$ENGINE_PAR_FREAK_MIX` | 1/25/75 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_MODE` | `$ENGINE_PAR_FREAK_MODE` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_RELEASE` | `$ENGINE_PAR_FREAK_RELEASE` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_STEREO` | `$ENGINE_PAR_FREAK_STEREO` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_TUNING` | `$ENGINE_PAR_FREAK_TUNING` | 1/25/25 | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_TYPE` | `$ENGINE_PAR_FREAK_TYPE` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_WIDE_RANGE` | `$ENGINE_PAR_FREAK_WIDE_RANGE` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREAK_WIDTH` | `$ENGINE_PAR_FREAK_WIDTH` | 1/25/25 | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREQ1` | `$ENGINE_PAR_FREQ1` | 3/3/23 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREQ2` | `$ENGINE_PAR_FREQ2` | 3/3/23 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREQ3` | `$ENGINE_PAR_FREQ3` | 2/2/4 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FREQUENCY` | `$ENGINE_PAR_FREQUENCY` | 2/2/5 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FUZZ_AMOUNT` | `$ENGINE_PAR_FUZZ_AMOUNT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FUZZ_BASS` | `$ENGINE_PAR_FUZZ_BASS` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FUZZ_MONO` | `$ENGINE_PAR_FUZZ_MONO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_FUZZ_TREBLE` | `$ENGINE_PAR_FUZZ_TREBLE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_GAIN` | `$ENGINE_PAR_GAIN` | 1/25/100 | L2 `crates/format/kontakt/tests/pb_kontakt_fx_mod_proofs.rs::ksp_sendlevel_smoothed_gain_bandwidth_dl_time_unit_and_start_criteria_prove_audio_deltas` (`bc22afe2f7`) |
| `L2` | `kontakt.par.ENGINE_PAR_GAIN1` | `$ENGINE_PAR_GAIN1` | 3/3/30 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_GAIN2` | `$ENGINE_PAR_GAIN2` | 3/3/30 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_GAIN3` | `$ENGINE_PAR_GAIN3` | 2/2/4 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_GATER_GATE` | `$ENGINE_PAR_GATER_GATE` | 1/1/10 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GATER_MIX` | `$ENGINE_PAR_GATER_MIX` | 1/1/12 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GATER_MUTE_INPUT` | `$ENGINE_PAR_GATER_MUTE_INPUT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GATER_NOISE` | `$ENGINE_PAR_GATER_NOISE` | 1/1/12 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GATER_RATE` | `$ENGINE_PAR_GATER_RATE` | 1/1/36 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GATER_RATE_SYNC` | `$ENGINE_PAR_GATER_RATE_SYNC` | 1/1/12 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GATER_SHAPE` | `$ENGINE_PAR_GATER_SHAPE` | 1/1/12 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GATER_STUTTER` | `$ENGINE_PAR_GATER_STUTTER` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GLIDE_COEF` | `$ENGINE_PAR_GLIDE_COEF` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GLIDE_COEF_UNIT` | `$ENGINE_PAR_GLIDE_COEF_UNIT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_GN_GAIN` | `$ENGINE_PAR_GN_GAIN` | 5/59/151 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_GRAIN_LENGTH` | `$ENGINE_PAR_GRAIN_LENGTH` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_GROUP_DYNAMICS` | `$ENGINE_PAR_GROUP_DYNAMICS` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_HOLD` | `$ENGINE_PAR_HOLD` | 3/51/4401 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_HOLD_UNIT` | `$ENGINE_PAR_HOLD_UNIT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_HP_CUTOFF` | `$ENGINE_PAR_HP_CUTOFF` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_HP_RESONANCE` | `$ENGINE_PAR_HP_RESONANCE` | — | L2 `crates/format/kontakt/tests/w1_filter_fx_format_parity.rs::dual_skf_and_monark_new_engine_pars_audibly_shape_audio_through_engine` (`ee06081d4e`) |
| `L2` | `kontakt.par.ENGINE_PAR_HQI_MODE` | `$ENGINE_PAR_HQI_MODE` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_BASS` | `$ENGINE_PAR_HS_BASS` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_DEPTH` | `$ENGINE_PAR_HS_DEPTH` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_MASTER` | `$ENGINE_PAR_HS_MASTER` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::all_new_dsp_modules_allocate_zero_bytes_on_audio_thread` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_MID` | `$ENGINE_PAR_HS_MID` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_MONO` | `$ENGINE_PAR_HS_MONO` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_OVERDRIVE` | `$ENGINE_PAR_HS_OVERDRIVE` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_PRENORMAL` | `$ENGINE_PAR_HS_PRENORMAL` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_PREOVERDRIVE` | `$ENGINE_PAR_HS_PREOVERDRIVE` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_PRESENCE` | `$ENGINE_PAR_HS_PRESENCE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_HS_TREBLE` | `$ENGINE_PAR_HS_TREBLE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_INSERT_EFFECT_OUTPUT_GAIN` | `$ENGINE_PAR_INSERT_EFFECT_OUTPUT_GAIN` | 7/63/654 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_INTMOD_BYPASS` | `$ENGINE_PAR_INTMOD_BYPASS` | 2/2/35 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_INTMOD_FREQUENCY` | `$ENGINE_PAR_INTMOD_FREQUENCY` | 4/28/313 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_INTMOD_FREQUENCY_UNIT` | `$ENGINE_PAR_INTMOD_FREQUENCY_UNIT` | 2/26/254 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_INTMOD_INTENSITY` | `$ENGINE_PAR_INTMOD_INTENSITY` | 2/2/51 | L2 `crates/app/host/tests/ksp_params.rs::route_intensities_follow_kontakts_laws` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_INTMOD_PULSEWIDTH` | `$ENGINE_PAR_INTMOD_PULSEWIDTH` | 2/26/401 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_INTMOD_RETRIGGER` | `$ENGINE_PAR_INTMOD_RETRIGGER` | 1/25/100 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_INTMOD_SUBTYPE` | `$ENGINE_PAR_INTMOD_SUBTYPE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_INTMOD_TYPE` | `$ENGINE_PAR_INTMOD_TYPE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_AUTO_GAIN` | `$ENGINE_PAR_IRC_AUTO_GAIN` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::a_scripts_convolution_reverse_and_auto_gain_prepare_its_response_again` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_ER_LR_BOUNDARY` | `$ENGINE_PAR_IRC_ER_LR_BOUNDARY` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_FREQ_HIGHPASS_ER` | `$ENGINE_PAR_IRC_FREQ_HIGHPASS_ER` | 3/5/27 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_FREQ_HIGHPASS_LR` | `$ENGINE_PAR_IRC_FREQ_HIGHPASS_LR` | 4/6/24 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_FREQ_LOWPASS_ER` | `$ENGINE_PAR_IRC_FREQ_LOWPASS_ER` | 3/5/27 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_FREQ_LOWPASS_LR` | `$ENGINE_PAR_IRC_FREQ_LOWPASS_LR` | 4/6/24 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_LENGTH_RATIO_ER` | `$ENGINE_PAR_IRC_LENGTH_RATIO_ER` | 4/6/40 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_LENGTH_RATIO_LR` | `$ENGINE_PAR_IRC_LENGTH_RATIO_LR` | 4/6/39 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_PREDELAY` | `$ENGINE_PAR_IRC_PREDELAY` | 4/6/48 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::lfo_sine_send_dry_irc_predelay_and_bypass_displays_and_law_table` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_IRC_REVERSE` | `$ENGINE_PAR_IRC_REVERSE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::a_scripts_convolution_reverse_and_auto_gain_prepare_its_response_again` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_JMP_BASS` | `$ENGINE_PAR_JMP_BASS` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_JMP_HIGAIN` | `$ENGINE_PAR_JMP_HIGAIN` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_JMP_MASTER` | `$ENGINE_PAR_JMP_MASTER` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_JMP_MID` | `$ENGINE_PAR_JMP_MID` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_JMP_MONO` | `$ENGINE_PAR_JMP_MONO` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_JMP_PREAMP` | `$ENGINE_PAR_JMP_PREAMP` | 2/2/2 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_JMP_PRESENCE` | `$ENGINE_PAR_JMP_PRESENCE` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_JMP_TREBLE` | `$ENGINE_PAR_JMP_TREBLE` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_BASS` | `$ENGINE_PAR_KOLOR_BASS` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_BASS_SAVER` | `$ENGINE_PAR_KOLOR_BASS_SAVER` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::kolor_live_ksp_all_ten_modes_bass_saver_boost_and_mix` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_BOOST` | `$ENGINE_PAR_KOLOR_BOOST` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::kolor_live_ksp_all_ten_modes_bass_saver_boost_and_mix` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_BOOST_LEVEL` | `$ENGINE_PAR_KOLOR_BOOST_LEVEL` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::kolor_live_ksp_all_ten_modes_bass_saver_boost_and_mix` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_DRIVE` | `$ENGINE_PAR_KOLOR_DRIVE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::kolor_live_ksp_all_ten_modes_bass_saver_boost_and_mix` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_HPF` | `$ENGINE_PAR_KOLOR_HPF` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_LPF` | `$ENGINE_PAR_KOLOR_LPF` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_MID` | `$ENGINE_PAR_KOLOR_MID` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_MID_FREQ` | `$ENGINE_PAR_KOLOR_MID_FREQ` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::kolor_live_ksp_all_ten_modes_bass_saver_boost_and_mix` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_MID_Q` | `$ENGINE_PAR_KOLOR_MID_Q` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_MIX` | `$ENGINE_PAR_KOLOR_MIX` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::kolor_live_ksp_all_ten_modes_bass_saver_boost_and_mix` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_MODE` | `$ENGINE_PAR_KOLOR_MODE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::kolor_live_ksp_all_ten_modes_bass_saver_boost_and_mix` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_KOLOR_TREBLE` | `$ENGINE_PAR_KOLOR_TREBLE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_LFO_DELAY` | `$ENGINE_PAR_LFO_DELAY` | 3/27/162 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_lfo_multi_weights_and_delay_fade` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_LFO_DELAY_UNIT` | `$ENGINE_PAR_LFO_DELAY_UNIT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_LFO_NORMALIZE` | `$ENGINE_PAR_LFO_NORMALIZE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_LFO_PHASE` | `$ENGINE_PAR_LFO_PHASE` | 1/25/100 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_LFO_RAND` | `$ENGINE_PAR_LFO_RAND` | 3/27/102 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_lfo_multi_weights_and_delay_fade` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_LFO_RECT` | `$ENGINE_PAR_LFO_RECT` | 3/27/452 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_lfo_multi_weights_and_delay_fade` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_LFO_SAW` | `$ENGINE_PAR_LFO_SAW` | 3/27/102 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_lfo_multi_weights_and_delay_fade` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_LFO_SINE` | `$ENGINE_PAR_LFO_SINE` | 3/27/102 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::lfo_sine_send_dry_irc_predelay_and_bypass_displays_and_law_table` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_LFO_TRI` | `$ENGINE_PAR_LFO_TRI` | 3/27/102 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_lfo_multi_weights_and_delay_fade` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_LIM_IN_GAIN` | `$ENGINE_PAR_LIM_IN_GAIN` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_LIM_RELEASE` | `$ENGINE_PAR_LIM_RELEASE` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_LP_CUTOFF` | `$ENGINE_PAR_LP_CUTOFF` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_LP_RESONANCE` | `$ENGINE_PAR_LP_RESONANCE` | — | L2 `crates/format/kontakt/tests/w1_filter_fx_format_parity.rs::dual_skf_and_monark_new_engine_pars_audibly_shape_audio_through_engine` (`ee06081d4e`) |
| `L2` | `kontakt.par.ENGINE_PAR_LR_SWAP` | `$ENGINE_PAR_LR_SWAP` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_MIDI_CHANNEL` | `$ENGINE_PAR_MIDI_CHANNEL` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_MOD_TARGET_INTENSITY` | `$ENGINE_PAR_MOD_TARGET_INTENSITY` | 10/156/16695 | L2 `crates/app/host/tests/ksp_params.rs::a_script_finds_a_modulation_by_name_and_drives_it` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_MOD_TARGET_MP_INTENSITY` | `$ENGINE_PAR_MOD_TARGET_MP_INTENSITY` | 1/25/350 | L2 `crates/app/host/tests/ksp_params.rs::route_intensities_follow_kontakts_laws` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_NOISECOLOR` | `$ENGINE_PAR_NOISECOLOR` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_NOISELEVEL` | `$ENGINE_PAR_NOISELEVEL` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_OUTPUT_CHANNEL` | `$ENGINE_PAR_OUTPUT_CHANNEL` | 8/134/1253 | L2 `crates/app/host/tests/ksp_params.rs::a_script_moves_a_group_onto_a_bus` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_PAN` | `$ENGINE_PAR_PAN` | 8/134/794 | L2 `crates/app/host/tests/ksp_params.rs::a_bus_pan_glides_in_a_line_over_50_ms` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASE_INVERT` | `$ENGINE_PAR_PHASE_INVERT` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_AMOUNT` | `$ENGINE_PAR_PHASIS_AMOUNT` | 3/27/56 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_CENTER` | `$ENGINE_PAR_PHASIS_CENTER` | 2/26/51 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_FEEDBACK` | `$ENGINE_PAR_PHASIS_FEEDBACK` | 3/27/74 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_INVERT_MOD_MIX` | `$ENGINE_PAR_PHASIS_INVERT_MOD_MIX` | 2/26/101 | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_INVERT_PHASE` | `$ENGINE_PAR_PHASIS_INVERT_PHASE` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_MIX` | `$ENGINE_PAR_PHASIS_MIX` | 3/27/60 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_MOD_MIX` | `$ENGINE_PAR_PHASIS_MOD_MIX` | 2/26/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_NOTCHES` | `$ENGINE_PAR_PHASIS_NOTCHES` | 3/27/149 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_RATE` | `$ENGINE_PAR_PHASIS_RATE` | 3/27/74 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_RATE_UNIT` | `$ENGINE_PAR_PHASIS_RATE_UNIT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_SPREAD` | `$ENGINE_PAR_PHASIS_SPREAD` | 2/26/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_STEREO` | `$ENGINE_PAR_PHASIS_STEREO` | 3/27/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PHASIS_ULTRA` | `$ENGINE_PAR_PHASIS_ULTRA` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PH_DEPTH` | `$ENGINE_PAR_PH_DEPTH` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PH_FEEDBACK` | `$ENGINE_PAR_PH_FEEDBACK` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PH_PHASE` | `$ENGINE_PAR_PH_PHASE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PH_SPEED` | `$ENGINE_PAR_PH_SPEED` | 2/2/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PH_SPEED_UNIT` | `$ENGINE_PAR_PH_SPEED_UNIT` | — | L2 `crates/format/kontakt/tests/w1_filter_fx_format_parity.rs::flair_and_legacy_mod_fx_sync_units_switch_between_hz_and_beats` (`ee06081d4e`) |
| `L2` | `kontakt.par.ENGINE_PAR_POST_FX_SLOT` | `$ENGINE_PAR_POST_FX_SLOT` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group` (`a5546fd367`) |
| `L2` | `kontakt.par.ENGINE_PAR_PR_DECAY` | `$ENGINE_PAR_PR_DECAY` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::plate_reverb_live_ksp_decay_stereo_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_PR_HIDAMP` | `$ENGINE_PAR_PR_HIDAMP` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::plate_reverb_live_ksp_decay_stereo_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_PR_LOWSHELF` | `$ENGINE_PAR_PR_LOWSHELF` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::plate_reverb_live_ksp_decay_stereo_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_PR_PREDELAY` | `$ENGINE_PAR_PR_PREDELAY` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::plate_reverb_live_ksp_decay_stereo_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_PR_STEREO` | `$ENGINE_PAR_PR_STEREO` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::plate_reverb_live_ksp_decay_stereo_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_CROSS_FEEDBACK` | `$ENGINE_PAR_PSYDL_CROSS_FEEDBACK` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_DETUNE` | `$ENGINE_PAR_PSYDL_DETUNE` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_DETUNE_STEREO` | `$ENGINE_PAR_PSYDL_DETUNE_STEREO` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_FEEDBACK` | `$ENGINE_PAR_PSYDL_FEEDBACK` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_LR_OFFSET` | `$ENGINE_PAR_PSYDL_LR_OFFSET` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_PITCH` | `$ENGINE_PAR_PSYDL_PITCH` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_REVERSE` | `$ENGINE_PAR_PSYDL_REVERSE` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_REVERSE_STEREO` | `$ENGINE_PAR_PSYDL_REVERSE_STEREO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_TIME` | `$ENGINE_PAR_PSYDL_TIME` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_PSYDL_TIME_UNIT` | `$ENGINE_PAR_PSYDL_TIME_UNIT` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RATIO` | `$ENGINE_PAR_RATIO` | 3/5/34 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_DAMPING` | `$ENGINE_PAR_RAUM_DAMPING` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_DECAY` | `$ENGINE_PAR_RAUM_DECAY` | 1/25/75 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_DIFFUSION` | `$ENGINE_PAR_RAUM_DIFFUSION` | 1/25/75 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_FEEDBACK` | `$ENGINE_PAR_RAUM_FEEDBACK` | 1/25/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_FREEZE` | `$ENGINE_PAR_RAUM_FREEZE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_HIGHCUT` | `$ENGINE_PAR_RAUM_HIGHCUT` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_LOWSHELF` | `$ENGINE_PAR_RAUM_LOWSHELF` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_MOD` | `$ENGINE_PAR_RAUM_MOD` | 1/25/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_PREDELAY` | `$ENGINE_PAR_RAUM_PREDELAY` | 1/25/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_PREDELAY_UNIT` | `$ENGINE_PAR_RAUM_PREDELAY_UNIT` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_RATE` | `$ENGINE_PAR_RAUM_RATE` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_REVERB` | `$ENGINE_PAR_RAUM_REVERB` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_SIZE` | `$ENGINE_PAR_RAUM_SIZE` | 1/25/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_SPARSE` | `$ENGINE_PAR_RAUM_SPARSE` | 1/25/125 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_TIME_UNIT` | `$ENGINE_PAR_RAUM_TIME_UNIT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RAUM_TYPE` | `$ENGINE_PAR_RAUM_TYPE` | 1/25/200 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_raum_engine_pars_real_audio_deltas` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_ACCENT` | `$ENGINE_PAR_RDL_ACCENT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_AMOUNT` | `$ENGINE_PAR_RDL_AMOUNT` | 1/1/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_BBDTYPE` | `$ENGINE_PAR_RDL_BBDTYPE` | 2/26/27 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_DENSE` | `$ENGINE_PAR_RDL_DENSE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_DEPTH` | `$ENGINE_PAR_RDL_DEPTH` | 3/27/63 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_DUCKING_AMOUNT` | `$ENGINE_PAR_RDL_DUCKING_AMOUNT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_DUCKING_RELEASE` | `$ENGINE_PAR_RDL_DUCKING_RELEASE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_DUCKING_SENSE` | `$ENGINE_PAR_RDL_DUCKING_SENSE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_FEEDBACK` | `$ENGINE_PAR_RDL_FEEDBACK` | 3/27/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_FEEL` | `$ENGINE_PAR_RDL_FEEL` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_FLUTTER` | `$ENGINE_PAR_RDL_FLUTTER` | 2/26/51 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_HIGHCUT` | `$ENGINE_PAR_RDL_HIGHCUT` | 2/26/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_LOWCUT` | `$ENGINE_PAR_RDL_LOWCUT` | 2/26/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_LR_OFFSET` | `$ENGINE_PAR_RDL_LR_OFFSET` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_MODULATION` | `$ENGINE_PAR_RDL_MODULATION` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_NOISE` | `$ENGINE_PAR_RDL_NOISE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_PAN` | `$ENGINE_PAR_RDL_PAN` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_PINGPONG` | `$ENGINE_PAR_RDL_PINGPONG` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_PINGPONG_FLIP` | `$ENGINE_PAR_RDL_PINGPONG_FLIP` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_QUALITY` | `$ENGINE_PAR_RDL_QUALITY` | 2/26/27 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_RATE` | `$ENGINE_PAR_RDL_RATE` | 3/27/101 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_SATURATION` | `$ENGINE_PAR_RDL_SATURATION` | 2/26/52 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_SHUFFLE` | `$ENGINE_PAR_RDL_SHUFFLE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_SIZE` | `$ENGINE_PAR_RDL_SIZE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_STEREO` | `$ENGINE_PAR_RDL_STEREO` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_TAPEAGE` | `$ENGINE_PAR_RDL_TAPEAGE` | 2/26/77 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_TIME` | `$ENGINE_PAR_RDL_TIME` | 3/27/127 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_TIME_UNIT` | `$ENGINE_PAR_RDL_TIME_UNIT` | 2/26/52 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_TYPE` | `$ENGINE_PAR_RDL_TYPE` | 3/27/113 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RDL_WIDTH` | `$ENGINE_PAR_RDL_WIDTH` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RELEASE` | `$ENGINE_PAR_RELEASE` | 10/131/50046 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_init_and_callback_message_cases` (`a5546fd367`) |
| `L2` | `kontakt.par.ENGINE_PAR_RELEASE_TRIGGER` | `$ENGINE_PAR_RELEASE_TRIGGER` | 2/26/29 | L2 `crates/app/host/tests/ksp_params.rs::route_intensities_follow_kontakts_laws` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_RELEASE_UNIT` | `$ENGINE_PAR_RELEASE_UNIT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_ahdsr_and_dbd_modulator_pars_act_on_audio` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RESONANCE` | `$ENGINE_PAR_RESONANCE` | 4/30/176 | L2 `crates/app/host/tests/ksp_params.rs::slot_knobs_move_a_filters_fields_through_the_slots_own_laws` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_BASS` | `$ENGINE_PAR_REVERBDELIGHT_BASS` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_BRIGHT` | `$ENGINE_PAR_REVERBDELIGHT_BRIGHT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_MONO` | `$ENGINE_PAR_REVERBDELIGHT_MONO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_TREBLE` | `$ENGINE_PAR_REVERBDELIGHT_TREBLE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_TREM_DEPTH` | `$ENGINE_PAR_REVERBDELIGHT_TREM_DEPTH` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_TREM_ON` | `$ENGINE_PAR_REVERBDELIGHT_TREM_ON` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_TREM_SAG` | `$ENGINE_PAR_REVERBDELIGHT_TREM_SAG` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_TREM_SPEED` | `$ENGINE_PAR_REVERBDELIGHT_TREM_SPEED` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_TREM_SPEED_UNIT` | `$ENGINE_PAR_REVERBDELIGHT_TREM_SPEED_UNIT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_VERB_ON` | `$ENGINE_PAR_REVERBDELIGHT_VERB_ON` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_VERB_TYPE` | `$ENGINE_PAR_REVERBDELIGHT_VERB_TYPE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_VERB_VOLUME` | `$ENGINE_PAR_REVERBDELIGHT_VERB_VOLUME` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_REVERBDELIGHT_VOLUME` | `$ENGINE_PAR_REVERBDELIGHT_VOLUME` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RG_FORWARD` | `$ENGINE_PAR_RG_FORWARD` | 1/1/24 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RG_GRAIN` | `$ENGINE_PAR_RG_GRAIN` | 1/1/12 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RG_INVERT_GRAINS` | `$ENGINE_PAR_RG_INVERT_GRAINS` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RG_MIX` | `$ENGINE_PAR_RG_MIX` | 1/1/12 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RG_PITCH` | `$ENGINE_PAR_RG_PITCH` | 1/1/12 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RG_REVERSE` | `$ENGINE_PAR_RG_REVERSE` | 1/1/12 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RG_SPEED` | `$ENGINE_PAR_RG_SPEED` | 1/1/12 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RINGMOD_EDGE` | `$ENGINE_PAR_RINGMOD_EDGE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ring_modulator_live_ksp_sidebands_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RINGMOD_FAST_MODE` | `$ENGINE_PAR_RINGMOD_FAST_MODE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ring_modulator_live_ksp_sidebands_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RINGMOD_FM` | `$ENGINE_PAR_RINGMOD_FM` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ring_modulator_live_ksp_sidebands_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RINGMOD_FREQUENCY` | `$ENGINE_PAR_RINGMOD_FREQUENCY` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ring_modulator_live_ksp_sidebands_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RINGMOD_LFO_AMOUNT` | `$ENGINE_PAR_RINGMOD_LFO_AMOUNT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ring_modulator_live_ksp_sidebands_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RINGMOD_LFO_RATE` | `$ENGINE_PAR_RINGMOD_LFO_RATE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RINGMOD_LFO_RATE_UNIT` | `$ENGINE_PAR_RINGMOD_LFO_RATE_UNIT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RINGMOD_LFO_WAVE` | `$ENGINE_PAR_RINGMOD_LFO_WAVE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ring_modulator_live_ksp_sidebands_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RINGMOD_RING` | `$ENGINE_PAR_RINGMOD_RING` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ring_modulator_live_ksp_sidebands_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RT_ACCEL_HI` | `$ENGINE_PAR_RT_ACCEL_HI` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RT_ACCEL_LO` | `$ENGINE_PAR_RT_ACCEL_LO` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RT_BALANCE` | `$ENGINE_PAR_RT_BALANCE` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RT_DISTANCE` | `$ENGINE_PAR_RT_DISTANCE` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RT_MIX` | `$ENGINE_PAR_RT_MIX` | 1/1/2 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RT_SPEED` | `$ENGINE_PAR_RT_SPEED` | 1/1/2 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_DAMPING` | `$ENGINE_PAR_RV2_DAMPING` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_DIFF` | `$ENGINE_PAR_RV2_DIFF` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_HIGHCUT` | `$ENGINE_PAR_RV2_HIGHCUT` | 1/1/3 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_LOWSHELF` | `$ENGINE_PAR_RV2_LOWSHELF` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_MOD` | `$ENGINE_PAR_RV2_MOD` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_PREDELAY` | `$ENGINE_PAR_RV2_PREDELAY` | 4/76/151 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_SIZE` | `$ENGINE_PAR_RV2_SIZE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_STEREO` | `$ENGINE_PAR_RV2_STEREO` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_TIME` | `$ENGINE_PAR_RV2_TIME` | 4/76/376 | L2 `crates/app/host/tests/ksp_params.rs::a_script_moves_a_playing_reverbs_time` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV2_TYPE` | `$ENGINE_PAR_RV2_TYPE` | 4/76/301 | L2 `crates/app/host/tests/ksp_params.rs::a_reverb_type_change_rebuilds_the_reverb_with_its_network` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV_COLOUR` | `$ENGINE_PAR_RV_COLOUR` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV_DAMPING` | `$ENGINE_PAR_RV_DAMPING` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV_PREDELAY` | `$ENGINE_PAR_RV_PREDELAY` | 2/2/3 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV_SIZE` | `$ENGINE_PAR_RV_SIZE` | 2/2/3 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_RV_STEREO` | `$ENGINE_PAR_RV_STEREO` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_S1200_FILTER_MODE` | `$ENGINE_PAR_S1200_FILTER_MODE` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_SCOMP_ATTACK` | `$ENGINE_PAR_SCOMP_ATTACK` | 3/29/85 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SCOMP_LINK` | `$ENGINE_PAR_SCOMP_LINK` | 1/1/1 | L2 `crates/format/kontakt/tests/pb_kontakt_fx_mod_proofs.rs::ksp_scomp_link_supergt_link_and_tr_smooth_produce_audio_deltas` (`bc22afe2f7`) |
| `L2` | `kontakt.par.ENGINE_PAR_SCOMP_MAKEUP` | `$ENGINE_PAR_SCOMP_MAKEUP` | 3/29/35 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SCOMP_MIX` | `$ENGINE_PAR_SCOMP_MIX` | 3/29/85 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SCOMP_RATIO` | `$ENGINE_PAR_SCOMP_RATIO` | 3/29/86 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SCOMP_RELEASE` | `$ENGINE_PAR_SCOMP_RELEASE` | 3/29/85 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SCOMP_THRESHOLD` | `$ENGINE_PAR_SCOMP_THRESHOLD` | 3/29/35 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_0` | `$ENGINE_PAR_SENDLEVEL_0` | 5/79/194 | L2 `crates/app/host/tests/ksp_params.rs::a_script_sets_a_send_level_by_the_volume_law` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_1` | `$ENGINE_PAR_SENDLEVEL_1` | 1/1/8 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_2` | `$ENGINE_PAR_SENDLEVEL_2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_3` | `$ENGINE_PAR_SENDLEVEL_3` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_4` | `$ENGINE_PAR_SENDLEVEL_4` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_5` | `$ENGINE_PAR_SENDLEVEL_5` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_6` | `$ENGINE_PAR_SENDLEVEL_6` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_7` | `$ENGINE_PAR_SENDLEVEL_7` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_SMOOTHED_0` | `$ENGINE_PAR_SENDLEVEL_SMOOTHED_0` | 1/1/1 | L2 `crates/format/kontakt/tests/pb_kontakt_fx_mod_proofs.rs::ksp_sendlevel_smoothed_gain_bandwidth_dl_time_unit_and_start_criteria_prove_audio_deltas` (`bc22afe2f7`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_SMOOTHED_1` | `$ENGINE_PAR_SENDLEVEL_SMOOTHED_1` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_SMOOTHED_2` | `$ENGINE_PAR_SENDLEVEL_SMOOTHED_2` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_SMOOTHED_3` | `$ENGINE_PAR_SENDLEVEL_SMOOTHED_3` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_SMOOTHED_4` | `$ENGINE_PAR_SENDLEVEL_SMOOTHED_4` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_SMOOTHED_5` | `$ENGINE_PAR_SENDLEVEL_SMOOTHED_5` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_SMOOTHED_6` | `$ENGINE_PAR_SENDLEVEL_SMOOTHED_6` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SENDLEVEL_SMOOTHED_7` | `$ENGINE_PAR_SENDLEVEL_SMOOTHED_7` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEND_EFFECT_BYPASS` | `$ENGINE_PAR_SEND_EFFECT_BYPASS` | 7/105/404 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEND_EFFECT_DRY_LEVEL` | `$ENGINE_PAR_SEND_EFFECT_DRY_LEVEL` | 8/130/361 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::lfo_sine_send_dry_irc_predelay_and_bypass_displays_and_law_table` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEND_EFFECT_OUTPUT_GAIN` | `$ENGINE_PAR_SEND_EFFECT_OUTPUT_GAIN` | 9/131/399 | L2 `crates/app/host/tests/ksp_params.rs::a_script_sets_a_send_effects_wet_and_dry_levels` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEND_EFFECT_TYPE` | `$ENGINE_PAR_SEND_EFFECT_TYPE` | 5/77/121 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_HF_BELL` | `$ENGINE_PAR_SEQ_HF_BELL` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_HF_FREQ` | `$ENGINE_PAR_SEQ_HF_FREQ` | 3/29/35 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_HF_GAIN` | `$ENGINE_PAR_SEQ_HF_GAIN` | 3/29/90 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_HMF_FREQ` | `$ENGINE_PAR_SEQ_HMF_FREQ` | 3/29/35 | L2 `crates/format/kontakt/tests/w2_kt22_una_corda.rs::una_corda_runtime_solid_geq_load_preserves_immediate_seq_hm_gain` (`d150b7ad06`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_HMF_GAIN` | `$ENGINE_PAR_SEQ_HMF_GAIN` | 3/29/113 | L2 `crates/format/kontakt/tests/w2_kt22_una_corda.rs::una_corda_runtime_solid_geq_load_preserves_immediate_seq_hm_gain` (`d150b7ad06`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_HMF_Q` | `$ENGINE_PAR_SEQ_HMF_Q` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_HP` | `$ENGINE_PAR_SEQ_HP` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_HP_FREQ` | `$ENGINE_PAR_SEQ_HP_FREQ` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_LF_BELL` | `$ENGINE_PAR_SEQ_LF_BELL` | 2/4/10 | L2 `crates/app/host/tests/ksp_params.rs::a_bell_switch_reads_one_and_shows_nothing` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_LF_FREQ` | `$ENGINE_PAR_SEQ_LF_FREQ` | 3/29/35 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_LF_GAIN` | `$ENGINE_PAR_SEQ_LF_GAIN` | 3/29/90 | L2 `crates/app/host/tests/ksp_params.rs::a_bell_switch_reads_one_and_shows_nothing` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_LMF_FREQ` | `$ENGINE_PAR_SEQ_LMF_FREQ` | 2/4/46 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_LMF_GAIN` | `$ENGINE_PAR_SEQ_LMF_GAIN` | 2/4/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_LMF_Q` | `$ENGINE_PAR_SEQ_LMF_Q` | 2/4/46 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_LP` | `$ENGINE_PAR_SEQ_LP` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SEQ_LP_FREQ` | `$ENGINE_PAR_SEQ_LP_FREQ` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_BASS` | `$ENGINE_PAR_SF100_BASS` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_BRIGHT` | `$ENGINE_PAR_SF100_BRIGHT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_CRUNCH` | `$ENGINE_PAR_SF100_CRUNCH` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_DEPTH` | `$ENGINE_PAR_SF100_DEPTH` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_MASTER` | `$ENGINE_PAR_SF100_MASTER` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_MID` | `$ENGINE_PAR_SF100_MID` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_MONO` | `$ENGINE_PAR_SF100_MONO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_NORMAL_GAIN` | `$ENGINE_PAR_SF100_NORMAL_GAIN` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_OD_GAIN` | `$ENGINE_PAR_SF100_OD_GAIN` | — | L2 `crates/engine/engine/tests/arch_guards.rs::all_kontakt_effect_modules_register_unique_ids_and_roundtrip_saved` (`ba65f10a4b`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_OVERDRIVE` | `$ENGINE_PAR_SF100_OVERDRIVE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_PRESENCE` | `$ENGINE_PAR_SF100_PRESENCE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SF100_TREBLE` | `$ENGINE_PAR_SF100_TREBLE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SHAPE` | `$ENGINE_PAR_SHAPE` | 3/5/12 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SHAPE_TYPE` | `$ENGINE_PAR_SHAPE_TYPE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SKDLX_BASS` | `$ENGINE_PAR_SKDLX_BASS` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SKDLX_DRIVE` | `$ENGINE_PAR_SKDLX_DRIVE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_SKDLX_MID` | `$ENGINE_PAR_SKDLX_MID` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SKDLX_MODE` | `$ENGINE_PAR_SKDLX_MODE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_SKDLX_MONO` | `$ENGINE_PAR_SKDLX_MONO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SKDLX_TONE` | `$ENGINE_PAR_SKDLX_TONE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_SKDLX_TREBLE` | `$ENGINE_PAR_SKDLX_TREBLE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SK_BASS` | `$ENGINE_PAR_SK_BASS` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SK_BRIGHT` | `$ENGINE_PAR_SK_BRIGHT` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SK_DRIVE` | `$ENGINE_PAR_SK_DRIVE` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SK_MIX` | `$ENGINE_PAR_SK_MIX` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SK_TONE` | `$ENGINE_PAR_SK_TONE` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SLICE_ATTACK` | `$ENGINE_PAR_SLICE_ATTACK` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_SLICE_RELEASE` | `$ENGINE_PAR_SLICE_RELEASE` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_SMOOTH` | `$ENGINE_PAR_SMOOTH` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_SOURCE_MODE` | `$ENGINE_PAR_SOURCE_MODE` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_SPEED` | `$ENGINE_PAR_SPEED` | 1/1/6 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_SPEED_UNIT` | `$ENGINE_PAR_SPEED_UNIT` | — | L2 `crates/format/kontakt/tests/w4_kontakt_mod_and_pars.rs::w4_all_43_kontakt_engine_pars_are_active_and_drive_real_engine_state_and_audio` (`1ed0fe6311`) |
| `L2` | `kontakt.par.ENGINE_PAR_SP_DIVERGENCE` | `$ENGINE_PAR_SP_DIVERGENCE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SP_LFE_VOLUME` | `$ENGINE_PAR_SP_LFE_VOLUME` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SP_OFFSET_AZIMUTH` | `$ENGINE_PAR_SP_OFFSET_AZIMUTH` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SP_OFFSET_DISTANCE` | `$ENGINE_PAR_SP_OFFSET_DISTANCE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SP_OFFSET_X` | `$ENGINE_PAR_SP_OFFSET_X` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SP_OFFSET_Y` | `$ENGINE_PAR_SP_OFFSET_Y` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SP_SIZE` | `$ENGINE_PAR_SP_SIZE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_CC_MAX` | `$ENGINE_PAR_START_CRITERIA_CC_MAX` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_CC_MIN` | `$ENGINE_PAR_START_CRITERIA_CC_MIN` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_CONTROLLER` | `$ENGINE_PAR_START_CRITERIA_CONTROLLER` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_CYCLE_CLASS` | `$ENGINE_PAR_START_CRITERIA_CYCLE_CLASS` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_KEY_MAX` | `$ENGINE_PAR_START_CRITERIA_KEY_MAX` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_KEY_MIN` | `$ENGINE_PAR_START_CRITERIA_KEY_MIN` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_MODE` | `$ENGINE_PAR_START_CRITERIA_MODE` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group` (`a5546fd367`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_NEXT_CRIT` | `$ENGINE_PAR_START_CRITERIA_NEXT_CRIT` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_SEQ_ONLY` | `$ENGINE_PAR_START_CRITERIA_SEQ_ONLY` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_SLICE_IDX` | `$ENGINE_PAR_START_CRITERIA_SLICE_IDX` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_ZONE_IDX` | `$ENGINE_PAR_START_CRITERIA_ZONE_IDX` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`c2d8e6ddc8`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEPSEQ_NUM_STEPS` | `$ENGINE_PAR_STEPSEQ_NUM_STEPS` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEPSEQ_ONESHOT` | `$ENGINE_PAR_STEPSEQ_ONESHOT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEPSEQ_STEP_VALUE` | `$ENGINE_PAR_STEPSEQ_STEP_VALUE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEREO` | `$ENGINE_PAR_STEREO` | 5/31/99 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEREOTUNE_DRIFT` | `$ENGINE_PAR_STEREOTUNE_DRIFT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::stereo_tune_live_ksp_widens_highs_and_drags_smoothly` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEREOTUNE_MIX` | `$ENGINE_PAR_STEREOTUNE_MIX` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::stereo_tune_live_ksp_widens_highs_and_drags_smoothly` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEREOTUNE_SPLIT` | `$ENGINE_PAR_STEREOTUNE_SPLIT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::stereo_tune_live_ksp_widens_highs_and_drags_smoothly` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEREOTUNE_SPREAD` | `$ENGINE_PAR_STEREOTUNE_SPREAD` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::stereo_tune_live_ksp_widens_highs_and_drags_smoothly` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEREO_PAN` | `$ENGINE_PAR_STEREO_PAN` | 4/6/33 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_STEREO_PSEUDO` | `$ENGINE_PAR_STEREO_PSEUDO` | 2/2/13 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_ATTACK` | `$ENGINE_PAR_SUPERGT_ATTACK` | 2/26/51 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE` | `$ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE` | 2/26/26 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_CHARACTER` | `$ENGINE_PAR_SUPERGT_CHARACTER` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_CHAR_MODE` | `$ENGINE_PAR_SUPERGT_CHAR_MODE` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_COMPRESS` | `$ENGINE_PAR_SUPERGT_COMPRESS` | 2/26/51 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_HPF_MODE` | `$ENGINE_PAR_SUPERGT_HPF_MODE` | 1/1/2 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_MIX` | `$ENGINE_PAR_SUPERGT_MIX` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_RELEASE` | `$ENGINE_PAR_SUPERGT_RELEASE` | 2/26/51 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_SATURATION` | `$ENGINE_PAR_SUPERGT_SATURATION` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_SAT_MODE` | `$ENGINE_PAR_SUPERGT_SAT_MODE` | 2/26/52 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUPERGT_TRIM` | `$ENGINE_PAR_SUPERGT_TRIM` | 2/26/26 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_SUSTAIN` | `$ENGINE_PAR_SUSTAIN` | 8/124/11726 | L2 `crates/app/host/tests/ksp_params.rs::a_script_sets_the_stages_of_a_routed_ahdsr` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_CROSS_FEEDBACK` | `$ENGINE_PAR_TDL_CROSS_FEEDBACK` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_FEEDBACK_L` | `$ENGINE_PAR_TDL_FEEDBACK_L` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_FEEDBACK_R` | `$ENGINE_PAR_TDL_FEEDBACK_R` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_LEVEL_L` | `$ENGINE_PAR_TDL_LEVEL_L` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_LEVEL_R` | `$ENGINE_PAR_TDL_LEVEL_R` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_PREDELAY_L` | `$ENGINE_PAR_TDL_PREDELAY_L` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_PREDELAY_L_UNIT` | `$ENGINE_PAR_TDL_PREDELAY_L_UNIT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_PREDELAY_R` | `$ENGINE_PAR_TDL_PREDELAY_R` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_PREDELAY_R_UNIT` | `$ENGINE_PAR_TDL_PREDELAY_R_UNIT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_TIME_L` | `$ENGINE_PAR_TDL_TIME_L` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_TIME_L_UNIT` | `$ENGINE_PAR_TDL_TIME_L_UNIT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_TIME_R` | `$ENGINE_PAR_TDL_TIME_R` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_TIME_R_UNIT` | `$ENGINE_PAR_TDL_TIME_R_UNIT` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TDL_WIDTH` | `$ENGINE_PAR_TDL_WIDTH` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twin_delay_live_ksp_echo_timing_width_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_THRESHOLD` | `$ENGINE_PAR_THRESHOLD` | 3/5/34 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TMPRO_KEEP_FORMANTS` | `$ENGINE_PAR_TMPRO_KEEP_FORMANTS` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_TM_LEGATO` | `$ENGINE_PAR_TM_LEGATO` | — | L2 `crates/engine/engine/tests/sampler_modes.rs::source_mode_held_hashes_match_ir_held_key` (`e491a321cf`) |
| `L2` | `kontakt.par.ENGINE_PAR_TP_GAIN` | `$ENGINE_PAR_TP_GAIN` | 4/30/119 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TP_HF_ROLLOFF` | `$ENGINE_PAR_TP_HF_ROLLOFF` | 4/30/68 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TP_QUALITY` | `$ENGINE_PAR_TP_QUALITY` | 2/2/13 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TP_WARMTH` | `$ENGINE_PAR_TP_WARMTH` | 4/30/68 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TRACKING` | `$ENGINE_PAR_TRACKING` | — | L2 `crates/app/host/tests/ksp_params.rs::a_groups_controls_take_sets_as_kontakt_takes_them` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_TRANSIENT_SIZE` | `$ENGINE_PAR_TRANSIENT_SIZE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_flex_stepmod_glide_and_lfo_pars` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TRANSLIM_CEILING` | `$ENGINE_PAR_TRANSLIM_CEILING` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TRANSLIM_RELEASE` | `$ENGINE_PAR_TRANSLIM_RELEASE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TRANSLIM_THRESHOLD` | `$ENGINE_PAR_TRANSLIM_THRESHOLD` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TR_ATTACK` | `$ENGINE_PAR_TR_ATTACK` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TR_INPUT` | `$ENGINE_PAR_TR_INPUT` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TR_SMOOTH` | `$ENGINE_PAR_TR_SMOOTH` | 1/1/1 | L2 `crates/format/kontakt/tests/pb_kontakt_fx_mod_proofs.rs::ksp_scomp_link_supergt_link_and_tr_smooth_produce_audio_deltas` (`bc22afe2f7`) |
| `L2` | `kontakt.par.ENGINE_PAR_TR_SUSTAIN` | `$ENGINE_PAR_TR_SUSTAIN` | 2/4/10 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TS_AMOUNT` | `$ENGINE_PAR_TS_AMOUNT` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TS_GRAIN` | `$ENGINE_PAR_TS_GRAIN` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TS_KEY` | `$ENGINE_PAR_TS_KEY` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TS_MIX` | `$ENGINE_PAR_TS_MIX` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TS_SIZE` | `$ENGINE_PAR_TS_SIZE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TS_STRETCH` | `$ENGINE_PAR_TS_STRETCH` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TS_TWOBARS` | `$ENGINE_PAR_TS_TWOBARS` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::live_ksp_loads_all_six_modules_and_round_trips_all_42_parameters_and_readouts` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TUNE` | `$ENGINE_PAR_TUNE` | 4/30/118 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_TW_BASS` | `$ENGINE_PAR_TW_BASS` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twang_live_ksp_bright_tone_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TW_BRIGHT` | `$ENGINE_PAR_TW_BRIGHT` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twang_live_ksp_bright_tone_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TW_MID` | `$ENGINE_PAR_TW_MID` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twang_live_ksp_bright_tone_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TW_MONO` | `$ENGINE_PAR_TW_MONO` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twang_live_ksp_bright_tone_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TW_TREBLE` | `$ENGINE_PAR_TW_TREBLE` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twang_live_ksp_bright_tone_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_TW_VOLUME` | `$ENGINE_PAR_TW_VOLUME` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::twang_live_ksp_bright_tone_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_BASS` | `$ENGINE_PAR_V5_BASS` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_BRIGHT` | `$ENGINE_PAR_V5_BRIGHT` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_CRUNCH` | `$ENGINE_PAR_V5_CRUNCH` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_HIGAIN` | `$ENGINE_PAR_V5_HIGAIN` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_LEADCHANNEL` | `$ENGINE_PAR_V5_LEADCHANNEL` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_MID` | `$ENGINE_PAR_V5_MID` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_MONO` | `$ENGINE_PAR_V5_MONO` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_POSTGAIN` | `$ENGINE_PAR_V5_POSTGAIN` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::all_new_dsp_modules_allocate_zero_bytes_on_audio_thread` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_PREGAINLEAD` | `$ENGINE_PAR_V5_PREGAINLEAD` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_PREGAINRHYTHM` | `$ENGINE_PAR_V5_PREGAINRHYTHM` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_PRESENCE` | `$ENGINE_PAR_V5_PRESENCE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_RESONANCE` | `$ENGINE_PAR_V5_RESONANCE` | 1/1/1 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::amps_and_distortion_live_ksp_and_smooth_drags` (`fe6f11139b`) |
| `L2` | `kontakt.par.ENGINE_PAR_V5_TREBLE` | `$ENGINE_PAR_V5_TREBLE` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_amp_and_distortion_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_VC_BLEND` | `$ENGINE_PAR_VC_BLEND` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_VC_COLOR` | `$ENGINE_PAR_VC_COLOR` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_VC_DEPTH` | `$ENGINE_PAR_VC_DEPTH` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_VC_MIX` | `$ENGINE_PAR_VC_MIX` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_VC_RATE` | `$ENGINE_PAR_VC_RATE` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_VC_WIDTH` | `$ENGINE_PAR_VC_WIDTH` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_VOICE_GROUP` | `$ENGINE_PAR_VOICE_GROUP` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group` (`a5546fd367`) |
| `L2` | `kontakt.par.ENGINE_PAR_VOLUME` | `$ENGINE_PAR_VOLUME` | 11/163/2166 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_WOWFLUTTER_AGE` | `$ENGINE_PAR_WOWFLUTTER_AGE` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WOWFLUTTER_FLUTTER` | `$ENGINE_PAR_WOWFLUTTER_FLUTTER` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WOWFLUTTER_GATE` | `$ENGINE_PAR_WOWFLUTTER_GATE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WOWFLUTTER_MIX` | `$ENGINE_PAR_WOWFLUTTER_MIX` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WOWFLUTTER_SATURATION` | `$ENGINE_PAR_WOWFLUTTER_SATURATION` | 1/25/50 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WOWFLUTTER_SCRAPE` | `$ENGINE_PAR_WOWFLUTTER_SCRAPE` | 1/25/100 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WOWFLUTTER_SPEED` | `$ENGINE_PAR_WOWFLUTTER_SPEED` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WOWFLUTTER_STEREO` | `$ENGINE_PAR_WOWFLUTTER_STEREO` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WOWFLUTTER_WOW` | `$ENGINE_PAR_WOWFLUTTER_WOW` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_delay_reverb_and_mod_fx_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_FORM` | `$ENGINE_PAR_WT_FORM` | 2/26/55 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_FORM2` | `$ENGINE_PAR_WT_FORM2` | 2/26/55 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_FORM2_MODE` | `$ENGINE_PAR_WT_FORM2_MODE` | 2/26/30 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_FORM_MODE` | `$ENGINE_PAR_WT_FORM_MODE` | 2/26/30 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_INHARMONIC` | `$ENGINE_PAR_WT_INHARMONIC` | 2/26/60 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_INHARMONIC_MODE` | `$ENGINE_PAR_WT_INHARMONIC_MODE` | 1/25/25 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_MOD_AMOUNT` | `$ENGINE_PAR_WT_MOD_AMOUNT` | 2/26/55 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_corpus_hot_tier2_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_MOD_TUNE` | `$ENGINE_PAR_WT_MOD_TUNE` | 2/26/55 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_MOD_TUNE_UNIT` | `$ENGINE_PAR_WT_MOD_TUNE_UNIT` | 1/25/25 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_MOD_TYPE` | `$ENGINE_PAR_WT_MOD_TYPE` | 2/26/80 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_MOD_WAVE` | `$ENGINE_PAR_WT_MOD_WAVE` | 2/26/30 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_PHASE` | `$ENGINE_PAR_WT_PHASE` | 1/1/5 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_PHASE_RAND` | `$ENGINE_PAR_WT_PHASE_RAND` | 1/1/5 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars` (`4f10c20045`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_POSITION` | `$ENGINE_PAR_WT_POSITION` | 2/26/55 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.par.ENGINE_PAR_WT_QUALITY` | `$ENGINE_PAR_WT_QUALITY` | — | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |

</details>

<details><summary><b>kontakt.ksp.event_pars</b> — 34 symbols (L0:0 · L1:0 · L2:34 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.evpar.EVENT_PAR_#` | `$EVENT_PAR_#` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_0` | `$EVENT_PAR_0` | 7/128/2135 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_1` | `$EVENT_PAR_1` | 6/106/1631 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_2` | `$EVENT_PAR_2` | 4/51/262 | L2 `crates/app/host/tests/ksp_callbacks.rs::group_names_selected_zones_and_the_event_par_array` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_3` | `$EVENT_PAR_3` | 4/51/298 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_ALLOW_GROUP` | `$EVENT_PAR_ALLOW_GROUP` | 8/121/6166 | L2 `crates/app/host/tests/ksp_callbacks.rs::event_parameter_arrays_hold_group_custom_and_modulation_values` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_CUSTOM` | `$EVENT_PAR_CUSTOM` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::group_names_selected_zones_and_the_event_par_array` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_ID` | `$EVENT_PAR_ID` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MIDI_BYTE_#` | `$EVENT_PAR_MIDI_BYTE_#` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::wildcard_note_off_ends_note_on_port_b` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MIDI_BYTE_1` | `$EVENT_PAR_MIDI_BYTE_1` | 1/11/44 | L2 `crates/app/host/tests/ksp_callbacks.rs::wildcard_note_off_ends_note_on_port_b` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MIDI_BYTE_2` | `$EVENT_PAR_MIDI_BYTE_2` | 1/11/44 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MIDI_CHANNEL` | `$EVENT_PAR_MIDI_CHANNEL` | 1/1/77 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MIDI_CHANNNEL` | `$EVENT_PAR_MIDI_CHANNNEL` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_event_pars_output_mpe_and_vol` (`c2d8e6ddc8`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MIDI_COMMAND` | `$EVENT_PAR_MIDI_COMMAND` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MOD_VALUE_EX_ID` | `$EVENT_PAR_MOD_VALUE_EX_ID` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::event_parameter_arrays_hold_group_custom_and_modulation_values` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MOD_VALUE_ID` | `$EVENT_PAR_MOD_VALUE_ID` | 4/96/2580 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_sends_a_note_its_modulation_value` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MPE_PITCH` | `$EVENT_PAR_MPE_PITCH` | — | L2 `crates/engine/engine/tests/ksp.rs::mpe_event_pars_and_load_komplete_ui_work_cleanly` (`c2d8e6ddc8`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MPE_PRESSURE` | `$EVENT_PAR_MPE_PRESSURE` | — | L2 `crates/engine/engine/tests/ksp.rs::mpe_event_pars_and_load_komplete_ui_work_cleanly` (`c2d8e6ddc8`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MPE_SLIDE` | `$EVENT_PAR_MPE_SLIDE` | — | L2 `crates/engine/engine/tests/ksp.rs::mpe_event_pars_and_load_komplete_ui_work_cleanly` (`c2d8e6ddc8`) |
| `L2` | `kontakt.evpar.EVENT_PAR_NOTE` | `$EVENT_PAR_NOTE` | 5/101/477 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_NOTE_LENGTH` | `$EVENT_PAR_NOTE_LENGTH` | 1/11/77 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_events_are_addressed_by_track_and_by_mark` (`688d7d8e2d`) |
| `L2` | `kontakt.evpar.EVENT_PAR_OUTPUT_INDEX` | `$EVENT_PAR_OUTPUT_INDEX` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp6_event_par_output_type_index_and_writable_midi_channel` (`c2d8e6ddc8`) |
| `L2` | `kontakt.evpar.EVENT_PAR_OUTPUT_TYPE` | `$EVENT_PAR_OUTPUT_TYPE` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp6_event_par_output_type_index_and_writable_midi_channel` (`c2d8e6ddc8`) |
| `L2` | `kontakt.evpar.EVENT_PAR_PAN` | `$EVENT_PAR_PAN` | 3/27/112 | L2 `crates/app/host/tests/ksp_callbacks.rs::change_vol_tune_pan_mode_two_and_clamps_across_slots` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_PLAY_POS` | `$EVENT_PAR_PLAY_POS` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_POS` | `$EVENT_PAR_POS` | 1/11/22 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_REL_VELOCITY` | `$EVENT_PAR_REL_VELOCITY` | 1/25/207 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_SOURCE` | `$EVENT_PAR_SOURCE` | 5/101/383 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_note_played_in_one_slot_passes_the_slots_after_it` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_TRACK_NR` | `$EVENT_PAR_TRACK_NR` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_TUNE` | `$EVENT_PAR_TUNE` | 6/102/926 | L2 `crates/app/host/tests/ksp_callbacks.rs::change_vol_tune_pan_mode_two_and_clamps_across_slots` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_VELOCITY` | `$EVENT_PAR_VELOCITY` | 3/75/219 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_VOL` | `$EVENT_PAR_VOL` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_event_pars_output_mpe_and_vol` (`c2d8e6ddc8`) |
| `L2` | `kontakt.evpar.EVENT_PAR_VOLUME` | `$EVENT_PAR_VOLUME` | 3/27/460 | L2 `crates/app/host/tests/ksp_callbacks.rs::change_vol_tune_pan_mode_two_and_clamps_across_slots` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_ZONE_ID` | `$EVENT_PAR_ZONE_ID` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::zone_id_reads_the_highest_sounding_zone` (`a5546fd367`) |

</details>

<details><summary><b>kontakt.ksp.loop_pars</b> — 6 symbols (L0:0 · L1:0 · L2:6 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.looppar.LOOP_PAR_COUNT` | `$LOOP_PAR_COUNT` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_reads_a_zones_sample_status_and_loop` (`688d7d8e2d`) |
| `L2` | `kontakt.looppar.LOOP_PAR_LENGTH` | `$LOOP_PAR_LENGTH` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_reads_a_zones_sample_status_and_loop` (`688d7d8e2d`) |
| `L2` | `kontakt.looppar.LOOP_PAR_MODE` | `$LOOP_PAR_MODE` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.looppar.LOOP_PAR_START` | `$LOOP_PAR_START` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_reads_a_zones_sample_status_and_loop` (`688d7d8e2d`) |
| `L2` | `kontakt.looppar.LOOP_PAR_TUNING` | `$LOOP_PAR_TUNING` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.looppar.LOOP_PAR_XFADE` | `$LOOP_PAR_XFADE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |

</details>

<details><summary><b>kontakt.ksp.ui_controls</b> — 16 symbols (L0:0 · L1:0 · L2:16 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.ui.ui_button` | `ui_button` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_11.kspp` (`b4e9aa5d4b`) |
| `L2` | `kontakt.ui.ui_file_selector` | `ui_file_selector` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ui.ui_knob` | `ui_knob` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_par_custom_id.kspp` (`65aea45257`) |
| `L2` | `kontakt.ui.ui_label` | `ui_label` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_11.kspp` (`b4e9aa5d4b`) |
| `L2` | `kontakt.ui.ui_level_meter` | `ui_level_meter` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ui.ui_menu` | `ui_menu` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ui.ui_mouse_area` | `ui_mouse_area` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_12.kspp` (`a483f5d9d5`) |
| `L2` | `kontakt.ui.ui_panel` | `ui_panel` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ui.ui_slider` | `ui_slider` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_par_custom_id.kspp` (`65aea45257`) |
| `L2` | `kontakt.ui.ui_switch` | `ui_switch` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ui.ui_table` | `ui_table` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ui.ui_text_edit` | `ui_text_edit` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_13.kspp` (`81d179af6d`) |
| `L2` | `kontakt.ui.ui_value_edit` | `ui_value_edit` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ui.ui_waveform` | `ui_waveform` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ui.ui_wavetable` | `ui_wavetable` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |
| `L2` | `kontakt.ui.ui_xy` | `ui_xy` | — | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_1.kspp` (`72ea4b802a`) |

</details>

<details><summary><b>kontakt.ksp.vars</b> — 72 symbols (L0:0 · L1:0 · L2:72 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.ksp.var.NI_DND_ITEMS_ARRAY` | `!NI_DND_ITEMS_ARRAY` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dnd_items_array_and_midi_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.NI_DND_ITEMS_AUDIO` | `!NI_DND_ITEMS_AUDIO` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::a_file_dropped_on_a_mouse_area_reaches_its_callback` (`f877594410`) |
| `L2` | `kontakt.ksp.var.NI_DND_ITEMS_MIDI` | `!NI_DND_ITEMS_MIDI` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dnd_items_array_and_midi_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.CC_NUM` | `$CC_NUM` | 10/146/1516 | L2 `crates/app/host/tests/ksp_callbacks.rs::at_pedal_up_a_script_sees_the_keys_it_held_as_up` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.CURRENT_SCRIPT_SLOT` | `$CURRENT_SCRIPT_SLOT` | 5/101/384 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_note_played_in_one_slot_passes_the_slots_after_it` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.DISTANCE_BAR_START` | `$DISTANCE_BAR_START` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_live_runtime_vars_reflect_real_midi_transport_and_group_state` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.DURATION_BAR` | `$DURATION_BAR` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.DURATION_EIGHTH` | `$DURATION_EIGHTH` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_EIGHTH_TRIPLET` | `$DURATION_EIGHTH_TRIPLET` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_QUARTER` | `$DURATION_QUARTER` | 3/5/38 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_QUARTER_TRIPLET` | `$DURATION_QUARTER_TRIPLET` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_SIXTEENTH` | `$DURATION_SIXTEENTH` | 1/3/3 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_SIXTEENTH_TRIPLET` | `$DURATION_SIXTEENTH_TRIPLET` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.ENGINE_UPTIME` | `$ENGINE_UPTIME` | 10/142/1773 | L2 `crates/engine/engine/tests/ksp.rs::wait_ticks_tracks_live_bpm_changes_and_wait_zero_does_not_sleep` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.EVENT_ID` | `$EVENT_ID` | 10/158/4190 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.EVENT_NOTE` | `$EVENT_NOTE` | 10/158/31296 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.EVENT_VELOCITY` | `$EVENT_VELOCITY` | 10/155/3738 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.INST_PERFVIEW_ID` | `$INST_PERFVIEW_ID` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_vars_perfview_async_str_db3_root_panel_sqlite` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.KSP_TIMER` | `$KSP_TIMER` | 1/1/7 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_init_and_callback_message_cases` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.MIDI_BYTE_1` | `$MIDI_BYTE_1` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::event_status_reports_midi_queue_and_inactive_on_ignored` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.MIDI_BYTE_2` | `$MIDI_BYTE_2` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::event_status_reports_midi_queue_and_inactive_on_ignored` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.MIDI_CHANNEL` | `$MIDI_CHANNEL` | 2/14/680 | L2 `crates/app/host/tests/ksp_callbacks.rs::wildcard_note_off_ends_note_on_port_b` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.MIDI_COMMAND` | `$MIDI_COMMAND` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::event_status_reports_midi_queue_and_inactive_on_ignored` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NC_NOTE` | `$NC_NOTE` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::note_controller_reaches_the_other_slots_only` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NC_NUM` | `$NC_NUM` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::note_controller_reaches_the_other_slots_only` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NC_VALUE` | `$NC_VALUE` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::note_controller_reaches_the_other_slots_only` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_ASYNC_EXIT_STATUS` | `$NI_ASYNC_EXIT_STATUS` | 5/36/99 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_array_file_named_by_path_loads_in_init` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_ASYNC_ID` | `$NI_ASYNC_ID` | 5/36/102 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_array_file_named_by_path_loads_in_init` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_ASYNC_STR_VALUE` | `$NI_ASYNC_STR_VALUE` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.NI_BAR_START_POSITION` | `$NI_BAR_START_POSITION` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp5_mir_key_constants_and_dynamic_bar_start_position` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.NI_BPM` | `$NI_BPM` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.NI_CALLBACK_ID` | `$NI_CALLBACK_ID` | 6/102/10149 | L2 `crates/app/host/tests/ksp_callbacks.rs::stop_wait_ends_the_current_wait_or_every_wait` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_CALLBACK_TYPE` | `$NI_CALLBACK_TYPE` | 2/26/169 | L2 `crates/app/host/tests/ksp_callbacks.rs::moving_a_control_runs_ui_controls_then_its_ui_control` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_CONTROL_PAR_IDX` | `$NI_CONTROL_PAR_IDX` | 1/25/2979 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_table_click_sets_its_cell_and_names_it` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_DATE_DAY` | `$NI_DATE_DAY` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_DATE_MONTH` | `$NI_DATE_MONTH` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_DATE_YEAR` | `$NI_DATE_YEAR` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_DB3_DATABASE_DIR` | `$NI_DB3_DATABASE_DIR` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_vars_perfview_async_str_db3_root_panel_sqlite` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.NI_MOUSE_EVENT_TYPE` | `$NI_MOUSE_EVENT_TYPE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dnd_items_array_and_midi_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.NI_MOUSE_OVER_CONTROL` | `$NI_MOUSE_OVER_CONTROL` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::a_file_dropped_on_a_mouse_area_reaches_its_callback` (`f877594410`) |
| `L2` | `kontakt.ksp.var.NI_ROOT_PANEL` | `$NI_ROOT_PANEL` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_vars_perfview_async_str_db3_root_panel_sqlite` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.NI_SIGNAL_TYPE` | `$NI_SIGNAL_TYPE` | 7/127/310 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_listener_timer_runs_its_callback` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_SONG_POSITION` | `$NI_SONG_POSITION` | 3/50/82 | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_SQLITE_PATH` | `$NI_SQLITE_PATH` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_vars_perfview_async_str_db3_root_panel_sqlite` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.NI_TEMPO` | `$NI_TEMPO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.NI_TIME_HOUR` | `$NI_TIME_HOUR` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_TIME_MINUTE` | `$NI_TIME_MINUTE` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_TIME_SECOND` | `$NI_TIME_SECOND` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_TRANSPORT_RUNNING` | `$NI_TRANSPORT_RUNNING` | 3/26/196 | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_UI_ID` | `$NI_UI_ID` | 1/11/334 | L2 `crates/app/host/tests/ksp_callbacks.rs::moving_a_control_runs_ui_controls_then_its_ui_control` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NOTE_HELD` | `$NOTE_HELD` | 1/1/1 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.NUM_GROUPS` | `$NUM_GROUPS` | 10/138/81649 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NUM_OUTPUT_CHANNELS` | `$NUM_OUTPUT_CHANNELS` | 7/133/768 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_init_and_callback_message_cases` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NUM_ZONES` | `$NUM_ZONES` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.PITCH_BEND` | `$PITCH_BEND` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_live_runtime_vars_reflect_real_midi_transport_and_group_state` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.PLAYED_VOICES_INST` | `$PLAYED_VOICES_INST` | 3/27/57 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.PLAYED_VOICES_TOTAL` | `$PLAYED_VOICES_TOTAL` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.POLY_AT_NUM` | `$POLY_AT_NUM` | 1/25/412 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.RPN_ADDRESS` | `$RPN_ADDRESS` | 1/17/394 | L2 `crates/app/host/tests/ksp_callbacks.rs::rpn_and_nrpn_run_on_the_data_entry_lsb` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.RPN_VALUE` | `$RPN_VALUE` | 1/17/202 | L2 `crates/app/host/tests/ksp_callbacks.rs::rpn_and_nrpn_run_on_the_data_entry_lsb` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.SIGNATURE_DENOM` | `$SIGNATURE_DENOM` | 1/1/11 | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.SIGNATURE_NUM` | `$SIGNATURE_NUM` | 1/1/11 | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.CC` | `%CC` | 10/158/1965 | L2 `crates/app/host/tests/ksp_callbacks.rs::at_pedal_up_a_script_sees_the_keys_it_held_as_up` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.CC_TOUCHED` | `%CC_TOUCHED` | 2/28/33 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_init_and_callback_message_cases` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.EVENT_PAR` | `%EVENT_PAR` | 3/29/615 | L2 `crates/app/host/tests/ksp_callbacks.rs::group_names_selected_zones_and_the_event_par_array` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.GROUPS_AFFECTED` | `%GROUPS_AFFECTED` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_live_runtime_vars_reflect_real_midi_transport_and_group_state` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.GROUPS_SELECTED` | `%GROUPS_SELECTED` | 3/75/1229 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.KEY_DOWN` | `%KEY_DOWN` | 8/122/6991 | L2 `crates/app/host/tests/ksp_callbacks.rs::at_pedal_up_a_script_sees_the_keys_it_held_as_up` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.KEY_DOWN_OCT` | `%KEY_DOWN_OCT` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_live_runtime_vars_reflect_real_midi_transport_and_group_state` (`c2d8e6ddc8`) |
| `L2` | `kontakt.ksp.var.NI_USER_ZONE_IDS` | `%NI_USER_ZONE_IDS` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NOTE_DURATION` | `%NOTE_DURATION` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.POLY_AT` | `%POLY_AT` | 1/25/179 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |

</details>

<details><summary><b>kontakt.ksp.zone_pars</b> — 19 symbols (L0:0 · L1:0 · L2:19 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.zonepar.ZONE_PAR_BPM` | `$ZONE_PAR_BPM` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_FADE_HIGH_KEY` | `$ZONE_PAR_FADE_HIGH_KEY` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ksp_user_zone_bounds_and_fades_cases` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_FADE_HIGH_VELO` | `$ZONE_PAR_FADE_HIGH_VELO` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ksp_user_zone_bounds_and_fades_cases` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_FADE_LOW_KEY` | `$ZONE_PAR_FADE_LOW_KEY` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ksp_user_zone_bounds_and_fades_cases` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_FADE_LOW_VELO` | `$ZONE_PAR_FADE_LOW_VELO` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ksp_user_zone_bounds_and_fades_cases` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_GROUP` | `$ZONE_PAR_GROUP` | 1/25/75 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_zone_moved_to_another_group_and_keys_plays_there_from_the_next_note` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_HIGH_KEY` | `$ZONE_PAR_HIGH_KEY` | 1/25/50 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_HIGH_VELO` | `$ZONE_PAR_HIGH_VELO` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_LOW_KEY` | `$ZONE_PAR_LOW_KEY` | 1/25/50 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ksp_user_zone_bounds_and_fades_cases` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_LOW_VELO` | `$ZONE_PAR_LOW_VELO` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_PAN` | `$ZONE_PAR_PAN` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_ROOT_KEY` | `$ZONE_PAR_ROOT_KEY` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_SAMPLE_END` | `$ZONE_PAR_SAMPLE_END` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_SAMPLE_MOD_RANGE` | `$ZONE_PAR_SAMPLE_MOD_RANGE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_SAMPLE_RATE` | `$ZONE_PAR_SAMPLE_RATE` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_SAMPLE_START` | `$ZONE_PAR_SAMPLE_START` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::ksp_user_zone_bounds_and_fades_cases` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_SELECTED` | `$ZONE_PAR_SELECTED` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_TUNE` | `$ZONE_PAR_TUNE` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.zonepar.ZONE_PAR_VOLUME` | `$ZONE_PAR_VOLUME` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |

</details>

<details><summary><b>native.format.loader</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `native.format.registry_sniff_scan` | `Native Format Sniff, Scan & Container Loader` | — | L2 `crates/app/host/tests/formats.rs::a_native_kontra_instrument_loads_and_sounds` (`ff8ee6eef6`) |

</details>

<details><summary><b>native.format.translation</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `native.format.ir_plan_translation` | `Native IR Zone, Group & Envelope/DSP Translation` | — | L2 `crates/app/host/tests/formats.rs::a_native_kontra_instrument_loads_and_sounds` (`ff8ee6eef6`) |

</details>

<details><summary><b>native.host.runtime</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `native.host.rack_playback` | `Native Host Rack Real-Time Engine Playback` | — | L2 `crates/app/host/tests/formats.rs::a_native_kontra_instrument_loads_and_sounds` (`ff8ee6eef6`) |

</details>

<details><summary><b>sf2.format.loader</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `sf2.format.registry_sniff_scan` | `Sf2 Format Sniff, Scan & Container Loader` | — | L2 `crates/app/host/tests/formats.rs::sf2_presets_and_slot_paths_load_at_expected_pitch` (`ff8ee6eef6`) |

</details>

<details><summary><b>sf2.format.translation</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `sf2.format.ir_plan_translation` | `Sf2 IR Zone, Group & Envelope/DSP Translation` | — | L2 `crates/app/host/tests/formats.rs::sf2_presets_and_slot_paths_load_at_expected_pitch` (`ff8ee6eef6`) |

</details>

<details><summary><b>sf2.host.runtime</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `sf2.host.rack_playback` | `Sf2 Host Rack Real-Time Engine Playback` | — | L2 `crates/app/host/tests/formats.rs::sf2_presets_and_slot_paths_load_at_expected_pitch` (`ff8ee6eef6`) |

</details>

<details><summary><b>sfz.format.loader</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `sfz.format.registry_sniff_scan` | `Sfz Format Sniff, Scan & Container Loader` | — | L2 `crates/app/host/tests/formats.rs::sfz_builtin_saw_oscillator_loads_and_sounds_at_concert_pitch` (`ff8ee6eef6`) |

</details>

<details><summary><b>sfz.format.translation</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `sfz.format.ir_plan_translation` | `Sfz IR Zone, Group & Envelope/DSP Translation` | — | L2 `crates/app/host/tests/formats.rs::sfz_builtin_saw_oscillator_loads_and_sounds_at_concert_pitch` (`ff8ee6eef6`) |

</details>

<details><summary><b>sfz.host.runtime</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `sfz.host.rack_playback` | `Sfz Host Rack Real-Time Engine Playback` | — | L2 `crates/app/host/tests/formats.rs::sfz_builtin_saw_oscillator_loads_and_sounds_at_concert_pitch` (`ff8ee6eef6`) |

</details>

<details><summary><b>toontrack.format.loader</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `toontrack.format.registry_sniff_scan` | `Toontrack Format Sniff, Scan & Container Loader` | — | L2 `crates/app/host/tests/formats.rs::real_avatar_drum_swap_timing_and_mixer_preservation` (`ff8ee6eef6`) |

</details>

<details><summary><b>toontrack.format.translation</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `toontrack.format.ir_plan_translation` | `Toontrack IR Zone, Group & Envelope/DSP Translation` | — | L2 `crates/app/host/tests/formats.rs::real_avatar_drum_swap_timing_and_mixer_preservation` (`ff8ee6eef6`) |

</details>

<details><summary><b>toontrack.host.runtime</b> — 1 symbols (L0:0 · L1:0 · L2:1 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `toontrack.host.rack_playback` | `Toontrack Host Rack Real-Time Engine Playback` | — | L2 `crates/app/host/tests/formats.rs::real_avatar_drum_swap_timing_and_mixer_preservation` (`ff8ee6eef6`) |

</details>

<details><summary><b>uvi.lua.callbacks</b> — 14 symbols (L0:0 · L1:0 · L2:14 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `uvi.lua.cb.onAfterTouch` | `onAfterTouch` | 25/25/25 | L2 `crates/app/host/tests/uvi_lua_core.rs::uvi_hears_transport_pitch_bend_and_aftertouch_in_their_callbacks` (`d4b884578e`) |
| `L2` | `uvi.lua.cb.onController` | `onController` | 26/26/51 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::bidirectional_uvi_lua_sync_edit_tab_updates_lua_watch_and_lua_updates_edit_tab` (`f877594410`) |
| `L2` | `uvi.lua.cb.onEvent` | `onEvent` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_callbacks_on_load_into_slot_on_note_depressed_and_on_event` (`0287fce2c6`) |
| `L2` | `uvi.lua.cb.onInit` | `onInit` | 26/26/26 | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_script_preset_saved_to_disk_loads_after_a_reload` (`3f7d5d6236`) |
| `L2` | `uvi.lua.cb.onLoad` | `onLoad` | 26/26/26 | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_lua_state_restored_after_a_wait_saves_as_restored` (`3f7d5d6236`) |
| `L2` | `uvi.lua.cb.onLoadIntoSlot` | `onLoadIntoSlot` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_callbacks_on_load_into_slot_on_note_depressed_and_on_event` (`0287fce2c6`) |
| `L2` | `uvi.lua.cb.onNote` | `onNote` | 26/26/51 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_switch_to_mono_under_a_held_chord_keeps_only_the_new_note` (`a5546fd367`) |
| `L2` | `uvi.lua.cb.onNoteDepressed` | `onNoteDepressed` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_callbacks_on_load_into_slot_on_note_depressed_and_on_event` (`0287fce2c6`) |
| `L2` | `uvi.lua.cb.onPitchBend` | `onPitchBend` | 25/25/25 | L2 `crates/app/host/tests/uvi_lua_core.rs::uvi_hears_transport_pitch_bend_and_aftertouch_in_their_callbacks` (`d4b884578e`) |
| `L2` | `uvi.lua.cb.onPolyAfterTouch` | `onPolyAfterTouch` | 15/15/15 | L2 `crates/app/host/tests/uvi_lua_core.rs::uvi_hears_transport_pitch_bend_and_aftertouch_in_their_callbacks` (`d4b884578e`) |
| `L2` | `uvi.lua.cb.onProgramChange` | `onProgramChange` | — | L2 `crates/app/host/tests/uvi_lua_core.rs::l2_on_program_change_dispatches_from_real_engine_midi_0xc0` (`d4b884578e`) |
| `L2` | `uvi.lua.cb.onRelease` | `onRelease` | 26/26/51 | L2 `crates/app/host/tests/uvi_lua_core.rs::a_uvi_note_sounds_only_when_the_script_posts_it` (`d4b884578e`) |
| `L2` | `uvi.lua.cb.onSave` | `onSave` | 26/26/26 | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_lua_state_restored_after_a_wait_saves_as_restored` (`3f7d5d6236`) |
| `L2` | `uvi.lua.cb.onTransport` | `onTransport` | 25/25/25 | L2 `crates/app/host/tests/uvi_lua_core.rs::uvi_hears_transport_pitch_bend_and_aftertouch_in_their_callbacks` (`d4b884578e`) |

</details>

<details><summary><b>uvi.lua.classes</b> — 200 symbols (L0:0 · L1:0 · L2:200 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `uvi.lua.class.AsyncBrowseForFileTask.cancel` | `AsyncBrowseForFileTask.cancel` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AsyncDataLoadTask.cancel` | `AsyncDataLoadTask.cancel` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AsyncDataLoadTask.data` | `AsyncDataLoadTask.data` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AsyncDataSaveTask.cancel` | `AsyncDataSaveTask.cancel` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AsyncListFilesTask.cancel` | `AsyncListFilesTask.cancel` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AsyncListFilesTask.result` | `AsyncListFilesTask.result` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AsyncMidiFileLoadTask.cancel` | `AsyncMidiFileLoadTask.cancel` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AsyncMidiFileLoadTask.midi` | `AsyncMidiFileLoadTask.midi` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AsyncTask.cancel` | `AsyncTask.cancel` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AudioMeter.AudioMeter` | `AudioMeter.AudioMeter` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AudioMeter.backgroundColour` | `AudioMeter.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AudioMeter.foregroundColour` | `AudioMeter.foregroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AudioMeter.overColour` | `AudioMeter.overColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AudioMeter.setLottieAnimation` | `AudioMeter.setLottieAnimation` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AudioMeter.setStripImage` | `AudioMeter.setStripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.AudioMeter.textColour` | `AudioMeter.textColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.Button` | `Button.Button` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.backgroundColourOff` | `Button.backgroundColourOff` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.backgroundColourOn` | `Button.backgroundColourOn` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.dragAndDropText` | `Button.dragAndDropText` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.push` | `Button.push` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.setLottieAnimation` | `Button.setLottieAnimation` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.setStripImage` | `Button.setStripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.stripImage` | `Button.stripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.textColourOff` | `Button.textColourOff` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.textColourOn` | `Button.textColourOn` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Button.triggeredOnMouseDown` | `Button.triggeredOnMouseDown` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.DnDArea.DnDArea` | `DnDArea.DnDArea` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.DnDArea.backgroundColour` | `DnDArea.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.DnDArea.droppingColour` | `DnDArea.droppingColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Element.getParameter` | `Element.getParameter` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::bidirectional_uvi_lua_sync_edit_tab_updates_lua_watch_and_lua_updates_edit_tab` (`f877594410`) |
| `L2` | `uvi.lua.class.Element.getParameterConnections` | `Element.getParameterConnections` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Element.hasParameter` | `Element.hasParameter` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Element.insertEffect` | `Element.insertEffect` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Element.moveEffect` | `Element.moveEffect` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Element.parameterDefinitions` | `Element.parameterDefinitions` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Element.removeEffect` | `Element.removeEffect` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Element.setParameter` | `Element.setParameter` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::a_switch_to_mono_under_a_held_chord_keeps_only_the_new_note` (`a5546fd367`) |
| `L2` | `uvi.lua.class.Element.synthChildren` | `Element.synthChildren` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Event.Type` | `Event.Type` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.FileFormat.Type` | `FileFormat.Type` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.FileSelector.FileSelector` | `FileSelector.FileSelector` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.FileSelector.arrowColour` | `FileSelector.arrowColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.FileSelector.backgroundColour` | `FileSelector.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.FileSelector.highlightColour` | `FileSelector.highlightColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.FileSelector.scrollBarBackgroundColour` | `FileSelector.scrollBarBackgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.FileSelector.scrollBarThumbColour` | `FileSelector.scrollBarThumbColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.FileSelector.scrollBarTrackColour` | `FileSelector.scrollBarTrackColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.FileSelector.textColour` | `FileSelector.textColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Image.Image` | `Image.Image` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Keygroup.Parameters` | `Keygroup.Parameters` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Knob.Knob` | `Knob.Knob` | — | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_script_preset_saved_to_disk_loads_after_a_reload` (`3f7d5d6236`) |
| `L2` | `uvi.lua.class.Knob.fillColour` | `Knob.fillColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Knob.outlineColour` | `Knob.outlineColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Knob.setLottieAnimation` | `Knob.setLottieAnimation` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Knob.setRange` | `Knob.setRange` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Knob.setStripImage` | `Knob.setStripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Knob.setValue` | `Knob.setValue` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Label.Label` | `Label.Label` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Label.backgroundColour` | `Label.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Label.backgroundColourWhenEditing` | `Label.backgroundColourWhenEditing` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Label.editable` | `Label.editable` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Label.minimumHorizontalScale` | `Label.minimumHorizontalScale` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Label.textColour` | `Label.textColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Label.textColourWhenEditing` | `Label.textColourWhenEditing` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Mapper.Type` | `Mapper.Type` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.Menu` | `Menu.Menu` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.addItem` | `Menu.addItem` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.arrowColour` | `Menu.arrowColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.backgroundColour` | `Menu.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.getText` | `Menu.getText` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.hierarchical` | `Menu.hierarchical` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.menuHeight` | `Menu.menuHeight` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.minimumHorizontalScale` | `Menu.minimumHorizontalScale` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.outlineColour` | `Menu.outlineColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.popupBackgroundColour` | `Menu.popupBackgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.popupHighlightedBackgroundColour` | `Menu.popupHighlightedBackgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.popupHighlightedTextColour` | `Menu.popupHighlightedTextColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.popupTextColour` | `Menu.popupTextColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.setItem` | `Menu.setItem` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.setValue` | `Menu.setValue` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Menu.textColour` | `Menu.textColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MidiEvent.MidiEvent` | `MidiEvent.MidiEvent` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MidiSequence.findAt` | `MidiSequence.findAt` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MidiSequence.findNextAt` | `MidiSequence.findNextAt` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MidiSequence.findPreviousAt` | `MidiSequence.findPreviousAt` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MidiSequence.getEvent` | `MidiSequence.getEvent` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MidiSequence.getNumEventsForTrack` | `MidiSequence.getNumEventsForTrack` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MidiSequence.insertEvent` | `MidiSequence.insertEvent` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MultiStateButton.MultiStateButton` | `MultiStateButton.MultiStateButton` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MultiStateButton.addItem` | `MultiStateButton.addItem` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MultiStateButton.backgroundColour` | `MultiStateButton.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MultiStateButton.getText` | `MultiStateButton.getText` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MultiStateButton.setItem` | `MultiStateButton.setItem` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MultiStateButton.setValue` | `MultiStateButton.setValue` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.MultiStateButton.textColour` | `MultiStateButton.textColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.NumBox.NumBox` | `NumBox.NumBox` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.NumBox.backgroundColour` | `NumBox.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.NumBox.minimumHorizontalScale` | `NumBox.minimumHorizontalScale` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.NumBox.setRange` | `NumBox.setRange` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.NumBox.setValue` | `NumBox.setValue` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.NumBox.textColour` | `NumBox.textColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.OnOffButton` | `OnOffButton.OnOffButton` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.backgroundColourOff` | `OnOffButton.backgroundColourOff` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.backgroundColourOn` | `OnOffButton.backgroundColourOn` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.setLottieAnimation` | `OnOffButton.setLottieAnimation` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.setStripImage` | `OnOffButton.setStripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.setValue` | `OnOffButton.setValue` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.stripImage` | `OnOffButton.stripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.textColourOff` | `OnOffButton.textColourOff` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.textColourOn` | `OnOffButton.textColourOn` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.OnOffButton.triggeredOnMouseDown` | `OnOffButton.triggeredOnMouseDown` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Oscillator.Parameters` | `Oscillator.Parameters` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Oscillator.getSliceInfo` | `Oscillator.getSliceInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Oscillator.looplabInfo` | `Oscillator.looplabInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Oscillator.sampleInfo` | `Oscillator.sampleInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Panel.Panel` | `Panel.Panel` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Panel.backgroundColour` | `Panel.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamKnob.ParamKnob` | `ParamKnob.ParamKnob` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_parameter_value_string_paths_and_wildcards_drive_multi_layer_audio_and_coalesce_changed` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamKnob.bind` | `ParamKnob.bind` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamKnob.setLottieAnimation` | `ParamKnob.setLottieAnimation` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamKnob.setRange` | `ParamKnob.setRange` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamKnob.setStripImage` | `ParamKnob.setStripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamMenu.ParamMenu` | `ParamMenu.ParamMenu` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamMenu.bind` | `ParamMenu.bind` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamNumBox.ParamNumBox` | `ParamNumBox.ParamNumBox` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamNumBox.bind` | `ParamNumBox.bind` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamOnOffButton.ParamOnOffButton` | `ParamOnOffButton.ParamOnOffButton` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamOnOffButton.bind` | `ParamOnOffButton.bind` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamOnOffButton.setLottieAnimation` | `ParamOnOffButton.setLottieAnimation` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamOnOffButton.setStripImage` | `ParamOnOffButton.setStripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamOnOffButton.stripImage` | `ParamOnOffButton.stripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamSlider.ParamSlider` | `ParamSlider.ParamSlider` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamSlider.bind` | `ParamSlider.bind` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamSlider.setLottieAnimation` | `ParamSlider.setLottieAnimation` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamSlider.setRange` | `ParamSlider.setRange` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParamSlider.setStripImage` | `ParamSlider.setStripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.ParameterValue.ParameterValue` | `ParameterValue.ParameterValue` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::bidirectional_uvi_lua_sync_edit_tab_updates_lua_watch_and_lua_updates_edit_tab` (`f877594410`) |
| `L2` | `uvi.lua.class.ParameterValue.bind` | `ParameterValue.bind` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::bidirectional_uvi_lua_sync_edit_tab_updates_lua_watch_and_lua_updates_edit_tab` (`f877594410`) |
| `L2` | `uvi.lua.class.ParameterValue.toString` | `ParameterValue.toString` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.RectanglePlacement.Type` | `RectanglePlacement.Type` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SVG.SVG` | `SVG.SVG` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleBasedOscillator.Parameters` | `SampleBasedOscillator.Parameters` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleBasedOscillator.getSliceInfo` | `SampleBasedOscillator.getSliceInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleBasedOscillator.looplabInfo` | `SampleBasedOscillator.looplabInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleBasedOscillator.sampleInfo` | `SampleBasedOscillator.sampleInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.Parameters` | `SampleMappingOscillator.Parameters` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.getLoadingStatus` | `SampleMappingOscillator.getLoadingStatus` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.getNumZones` | `SampleMappingOscillator.getNumZones` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.getSliceInfo` | `SampleMappingOscillator.getSliceInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.loadMapping` | `SampleMappingOscillator.loadMapping` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.looplabInfo` | `SampleMappingOscillator.looplabInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.purgeZones` | `SampleMappingOscillator.purgeZones` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.sampleInfo` | `SampleMappingOscillator.sampleInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.unpurgeZones` | `SampleMappingOscillator.unpurgeZones` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampleMappingOscillator.waitForLoading` | `SampleMappingOscillator.waitForLoading` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SamplePlayer.Parameters` | `SamplePlayer.Parameters` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SamplePlayer.getSliceInfo` | `SamplePlayer.getSliceInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SamplePlayer.looplabInfo` | `SamplePlayer.looplabInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SamplePlayer.sampleInfo` | `SamplePlayer.sampleInfo` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.SampledReverb.loadImpulse` | `SampledReverb.loadImpulse` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Slider.Slider` | `Slider.Slider` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Slider.backgroundColour` | `Slider.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Slider.fillColour` | `Slider.fillColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Slider.setLottieAnimation` | `Slider.setLottieAnimation` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Slider.setRange` | `Slider.setRange` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Slider.setStripImage` | `Slider.setStripImage` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Slider.setValue` | `Slider.setValue` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Slider.thumbColour` | `Slider.thumbColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Slider.trackColour` | `Slider.trackColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Table.Table` | `Table.Table` | — | L2 `crates/app/host/tests/uvi_lua_core.rs::l2_table_widget_single_fire_changed_on_ui_edit_and_load_state` (`d4b884578e`) |
| `L2` | `uvi.lua.class.Table.backgroundColour` | `Table.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Table.getValue` | `Table.getValue` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Table.innerEdgeColour` | `Table.innerEdgeColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Table.setRange` | `Table.setRange` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Table.setValue` | `Table.setValue` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Table.sliderColour` | `Table.sliderColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Unit.Type` | `Unit.Type` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Viewport.Viewport` | `Viewport.Viewport` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Viewport.scrollBarBackgroundColour` | `Viewport.scrollBarBackgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Viewport.scrollBarThumbColour` | `Viewport.scrollBarThumbColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Viewport.scrollBarTrackColour` | `Viewport.scrollBarTrackColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.WaveView` | `WaveView.WaveView` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.axisColour` | `WaveView.axisColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.channelSeparatorColour` | `WaveView.channelSeparatorColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.hiWaveColour` | `WaveView.hiWaveColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.lowWaveColour` | `WaveView.lowWaveColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.playbackCursorColour` | `WaveView.playbackCursorColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.sampleNameBackgroundColour` | `WaveView.sampleNameBackgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.sampleNameColour` | `WaveView.sampleNameColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.showPeak` | `WaveView.showPeak` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.WaveView.showRms` | `WaveView.showRms` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Widget.changed` | `Widget.changed` | — | L2 `crates/app/host/tests/uvi_lua_core.rs::l2_table_widget_single_fire_changed_on_ui_edit_and_load_state` (`d4b884578e`) |
| `L2` | `uvi.lua.class.Widget.displayText` | `Widget.displayText` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Widget.interceptsMouseClicks` | `Widget.interceptsMouseClicks` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.Widget.persistent` | `Widget.persistent` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.XY.XY` | `XY.XY` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.XY.backgroundColour` | `XY.backgroundColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.XY.canOnlyDragHandle` | `XY.canOnlyDragHandle` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.class.XY.handleColour` | `XY.handleColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |

</details>

<details><summary><b>uvi.lua.globals</b> — 71 symbols (L0:0 · L1:0 · L2:71 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `uvi.lua.fn.afterTouch` | `afterTouch` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.beat2ms` | `beat2ms` | 1/1/2 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.browseForFile` | `browseForFile` | 25/25/50 | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_script_preset_saved_to_disk_loads_after_a_reload` (`3f7d5d6236`) |
| `L2` | `uvi.lua.fn.changePan` | `changePan` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.changeTune` | `changeTune` | 1/2/3 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.changeVolume` | `changeVolume` | 1/1/3 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.changeVolumedB` | `changeVolumedB` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.controlChange` | `controlChange` | 25/25/311 | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_script_control_change_per_channel_sustain_cc121_and_cc123_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.createMidiFile` | `createMidiFile` | — | L2 `crates/app/host/tests/uvi_lua_core.rs::l2_set_playback_options_8_positional_args_and_create_midi_file_callback` (`d4b884578e`) |
| `L2` | `uvi.lua.fn.enable_data_entry_as_cc` | `enable_data_entry_as_cc` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_midi_flags_data_entry_nrpn_rpn_filter_in_rack_audio` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.enable_nrpn_as_cc` | `enable_nrpn_as_cc` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_midi_flags_data_entry_nrpn_rpn_filter_in_rack_audio` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.enable_rpn_as_cc` | `enable_rpn_as_cc` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_midi_flags_data_entry_nrpn_rpn_filter_in_rack_audio` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.fade` | `fade` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.fade2` | `fade2` | 25/25/223 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.fadein` | `fadein` | 26/26/27 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.fadeout` | `fadeout` | 26/26/977 | L2 `crates/app/host/tests/uvi_lua_core.rs::l2_fade_layer_scoping_and_reset_prevent_cross_layer_bleed_with_real_audio` (`d4b884578e`) |
| `L2` | `uvi.lua.fn.getBarDuration` | `getBarDuration` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.getBeatDuration` | `getBeatDuration` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.getBeatTime` | `getBeatTime` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.getCC` | `getCC` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.getNoteDuration` | `getNoteDuration` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.getRunningBeatTime` | `getRunningBeatTime` | 1/1/2 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.getSamplingRate` | `getSamplingRate` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.getTempo` | `getTempo` | 1/1/1 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.getTime` | `getTime` | 26/26/173 | L2 `crates/app/host/tests/uvi_lua_core.rs::notes_under_a_millisecond_apart_read_different_times` (`d4b884578e`) |
| `L2` | `uvi.lua.fn.getTimeSignature` | `getTimeSignature` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.isKeyDown` | `isKeyDown` | 26/28/90 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.isNoteHeld` | `isNoteHeld` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.isOctaveKeyDown` | `isOctaveKeyDown` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.listFiles` | `listFiles` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.loadData` | `loadData` | 22/23/38 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_async_data_midi_files_and_task_cancellation` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.loadImpulse` | `loadImpulse` | 26/26/226 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::a_time_after_a_load_in_one_callback_keeps_the_new_response` (`fe6f11139b`) |
| `L2` | `uvi.lua.fn.loadMidi` | `loadMidi` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.loadSample` | `loadSample` | 26/26/77 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_callbacks_on_load_into_slot_on_note_depressed_and_on_event` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.loadState` | `loadState` | 25/25/50 | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_script_preset_saved_to_disk_loads_after_a_reload` (`3f7d5d6236`) |
| `L2` | `uvi.lua.fn.loadTextData` | `loadTextData` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.makePerformanceView` | `makePerformanceView` | 26/26/26 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.moveControl` | `moveControl` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.ms2beat` | `ms2beat` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.ms2samples` | `ms2samples` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.pitchBend` | `pitchBend` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.playNote` | `playNote` | 26/26/544 | L2 `crates/app/host/tests/uvi_lua_core.rs::a_uvi_note_on_an_oscillator_starts_only_that_zone_slot` (`d4b884578e`) |
| `L2` | `uvi.lua.fn.polyAfterTouch` | `polyAfterTouch` | — | L2 `crates/app/host/tests/uvi_lua_core.rs::l2_poly_aftertouch_uses_uvi_409_value_first_note_second_order` (`d4b884578e`) |
| `L2` | `uvi.lua.fn.postEvent` | `postEvent` | 26/27/93 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_switch_to_mono_under_a_held_chord_keeps_only_the_new_note` (`a5546fd367`) |
| `L2` | `uvi.lua.fn.postMidiEvent` | `postMidiEvent` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.programChange` | `programChange` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.purge` | `purge` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.releaseVoice` | `releaseVoice` | 1/1/3 | L2 `crates/app/host/tests/uvi_lua_core.rs::a_uvi_scripts_own_note_ending_does_not_run_its_release` (`d4b884578e`) |
| `L2` | `uvi.lua.fn.removeLayerFromActiveIds` | `removeLayerFromActiveIds` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_remove_layer_from_active_ids_and_set_voice_parameter_affect_audio` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.resetKeyColour` | `resetKeyColour` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.run` | `run` | 1/1/1 | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_lua_state_restored_after_a_wait_saves_as_restored` (`3f7d5d6236`) |
| `L2` | `uvi.lua.fn.samples2ms` | `samples2ms` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.saveData` | `saveData` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_async_data_midi_files_and_task_cancellation` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.saveMidi` | `saveMidi` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.saveState` | `saveState` | 25/25/25 | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_script_preset_saved_to_disk_loads_after_a_reload` (`3f7d5d6236`) |
| `L2` | `uvi.lua.fn.saveTextData` | `saveTextData` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.sendScriptModulation` | `sendScriptModulation` | 26/26/1561 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_script_event_modulation_drives_live_pitch` (`4f10c20045`) |
| `L2` | `uvi.lua.fn.sendScriptModulation2` | `sendScriptModulation2` | 25/25/368 | L2 `crates/app/host/tests/uvi_lua_core.rs::a_script_modulation_ramps_to_its_value` (`d4b884578e`) |
| `L2` | `uvi.lua.fn.setBackground` | `setBackground` | 25/25/25 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.setBackgroundColour` | `setBackgroundColour` | 1/1/1 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.setHeight` | `setHeight` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.setKeyColour` | `setKeyColour` | 26/26/103 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.setPlaybackOptions` | `setPlaybackOptions` | — | L2 `crates/app/host/tests/uvi_lua_core.rs::l2_set_playback_options_8_positional_args_and_create_midi_file_callback` (`d4b884578e`) |
| `L2` | `uvi.lua.fn.setSampleOffset` | `setSampleOffset` | 25/25/187 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.setSize` | `setSize` | 26/26/26 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.setVoiceParameter` | `setVoiceParameter` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_remove_layer_from_active_ids_and_set_voice_parameter_affect_audio` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.spawn` | `spawn` | 26/29/1292 | L2 `crates/app/host/tests/uvi_lua_core.rs::a_uvi_script_renders_the_same_at_any_block_size` (`d4b884578e`) |
| `L2` | `uvi.lua.fn.unpurge` | `unpurge` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.wait` | `wait` | 26/31/727 | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_lua_state_restored_after_a_wait_saves_as_restored` (`3f7d5d6236`) |
| `L2` | `uvi.lua.fn.waitBeat` | `waitBeat` | 1/2/3 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_all_remaining_timing_voice_midi_key_and_purge_globals` (`0287fce2c6`) |
| `L2` | `uvi.lua.fn.waitForRelease` | `waitForRelease` | — | L2 `crates/app/host/tests/uvi_lua_core.rs::a_uvi_note_posted_after_a_wait_ends_at_its_key_up` (`d4b884578e`) |

</details>

<details><summary><b>uvi.xml.elements</b> — 182 symbols (L0:0 · L1:0 · L2:182 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `uvi.xml.elem.AHD` | `AHD` | 1/124/496 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ahd_amp_envelope_and_no_double_application` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.ARP4023` | `ARP4023` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Additive` | `Additive` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.AnalogADSR` | `AnalogADSR` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.AnalogChorus` | `AnalogChorus` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.AnalogFlanger` | `AnalogFlanger` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Arpeggiator` | `Arpeggiator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.AttackDecayEnv` | `AttackDecayEnv` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.AutoWah` | `AutoWah` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Autopan` | `Autopan` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.AuxEffect` | `AuxEffect` | 26/164/1700 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.BassDrumOscillator` | `BassDrumOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.BeatRepeat` | `BeatRepeat` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.BigMuffTone` | `BigMuffTone` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.BiquadFilter` | `BiquadFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.BitCrusher` | `BitCrusher` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Bloom` | `Bloom` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.BowedStringOscillatorModal` | `BowedStringOscillatorModal` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.BoxModeler` | `BoxModeler` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.BrickwallFilter` | `BrickwallFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.BrickwallLimiter` | `BrickwallLimiter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.BuchlaOscillator` | `BuchlaOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.BusRouter` | `BusRouter` | 26/164/201652 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Buzz` | `Buzz` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Chorus` | `Chorus` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.ChorusBBD` | `ChorusBBD` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.CombFilter` | `CombFilter` | 1/124/48236 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.CompExp` | `CompExp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Compressor` | `Compressor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.ConstantModulation` | `ConstantModulation` | 26/164/539 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Convolver` | `Convolver` | 25/40/376 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_convolver_real_ir_convolution_echo` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.CrossOverFilter` | `CrossOverFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.CrossPhaser` | `CrossPhaser` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DAHDSR` | `DAHDSR` | 1/124/992 | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang` (`0287fce2c6`) |
| `L2` | `uvi.xml.elem.DataEnvelope` | `DataEnvelope` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.DelayBBD` | `DelayBBD` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DelayedReverb` | `DelayedReverb` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DiffuseDelay` | `DiffuseDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DiffuseDelayNested` | `DiffuseDelayNested` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Diffusion` | `Diffusion` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DigitalEq` | `DigitalEq` | 25/40/80 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.DigitalFilter` | `DigitalFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DiodeClipper` | `DiodeClipper` | 1/124/124 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Dispersor` | `Dispersor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DoubleDrive` | `DoubleDrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Drive` | `Drive` | 1/124/124 | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.DrumOscillator` | `DrumOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Drunk` | `Drunk` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.DualDelay` | `DualDelay` | 1/124/124 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.DualDelayX` | `DualDelayX` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.EffectRack` | `EffectRack` | 25/40/440 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Engine` | `Engine` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Ensemble` | `Ensemble` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Exciter` | `Exciter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FETCompressor` | `FETCompressor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FatDelay` | `FatDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FeedbackCompressor` | `FeedbackCompressor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FeedbackMachine` | `FeedbackMachine` | 1/124/124 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.FeedforwardCompressor` | `FeedforwardCompressor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FilteredReverb` | `FilteredReverb` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Flanger` | `Flanger` | 1/124/496 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.FmExplorerOscillator` | `FmExplorerOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.FmOscillator` | `FmOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.FormantCrusher` | `FormantCrusher` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FreqShifter` | `FreqShifter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FxDelay` | `FxDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FxFilter` | `FxFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Gain` | `Gain` | 26/164/1112 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.GainMatrix` | `GainMatrix` | 25/40/6180 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.GarageFuzz` | `GarageFuzz` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Gate` | `Gate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.GateReverb` | `GateReverb` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.GranularOscillator` | `GranularOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Granulizer` | `Granulizer` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.HarmonicResonators` | `HarmonicResonators` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.HarmonicResonatorsOscillator` | `HarmonicResonatorsOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.Harmonizer` | `Harmonizer` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.HighpassFilterRL` | `HighpassFilterRL` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.HyperSaw` | `HyperSaw` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.IIRLFOFilter` | `IIRLFOFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.InterpolationRandom` | `InterpolationRandom` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.JCMAmp` | `JCMAmp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Keygroup` | `Keygroup` | 26/164/55212 | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L2` | `uvi.xml.elem.LA2A` | `LA2A` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.LFO` | `LFO` | 26/164/235 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Layer` | `Layer` | 26/164/616 | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L2` | `uvi.xml.elem.Limiter` | `Limiter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.LoopLabOscillator` | `LoopLabOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.LoudnessMeter` | `LoudnessMeter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.LowpassGateFX` | `LowpassGateFX` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.MS20` | `MS20` | 1/124/48112 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ms20_cutoff_and_morph_spectral_delta` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MS20Dual` | `MS20Dual` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Maximizer` | `Maximizer` | 1/124/124 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MicroTuner` | `MicroTuner` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MidiOut` | `MidiOut` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MidiPlayer` | `MidiPlayer` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MinBlepGenerator` | `MinBlepGenerator` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.MinBlepGeneratorStack` | `MinBlepGeneratorStack` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MoogFilter` | `MoogFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.MoogLadder` | `MoogLadder` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.MultiEnvelope` | `MultiEnvelope` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MultiGrainOscillator` | `MultiGrainOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MultiLFO` | `MultiLFO` | 1/124/124 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.NewGranularOscillator` | `NewGranularOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.NoiseOscillator` | `NoiseOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_noise_oscillator_color_and_stereo` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.OmegaOscillator` | `OmegaOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.OnePole` | `OnePole` | 26/164/54430 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.OneWayRotarySpeaker` | `OneWayRotarySpeaker` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Organ` | `Organ` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.ParametricEQ` | `ParametricEQ` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.ParametricLFO` | `ParametricLFO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Part` | `Part` | — | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L2` | `uvi.xml.elem.PdOscillator` | `PdOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.PhaseMeter` | `PhaseMeter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.PhaseVocoderOscillator` | `PhaseVocoderOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Phaser` | `Phaser` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Phasor` | `Phasor` | 1/124/496 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.PhasorFilter` | `PhasorFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.PingPongDelay` | `PingPongDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.PlainReverb` | `PlainReverb` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.PluckOscillator` | `PluckOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.Program` | `Program` | 26/164/164 | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L2` | `uvi.xml.elem.Pultec` | `Pultec` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Redux` | `Redux` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Redux2` | `Redux2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Retro` | `Retro` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Rez` | `Rez` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.RingModulator` | `RingModulator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Robotizer` | `Robotizer` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Rotary` | `Rotary` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Rotary2` | `Rotary2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SKF` | `SKF` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SVF` | `SVF` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SampleMappingOscillator` | `SampleMappingOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.SamplePlayer` | `SamplePlayer` | 26/164/880224 | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L2` | `uvi.xml.elem.SampledReverb` | `SampledReverb` | 26/164/364 | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L2` | `uvi.xml.elem.ScriptEventModulation` | `ScriptEventModulation` | 26/164/1524 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_script_event_modulation_drives_live_pitch` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.ScriptProcessor` | `ScriptProcessor` | 26/164/164 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_script_event_modulation_drives_live_pitch` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Shifter` | `Shifter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SimpleDelay` | `SimpleDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SmoothOverdrive` | `SmoothOverdrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SparkVerb` | `SparkVerb` | 1/124/248 | L2 `crates/app/host/tests/uvi_lua_rack.rs::l2_oscillator_mapping_element_and_sample_apis` (`0287fce2c6`) |
| `L2` | `uvi.xml.elem.SpectrogramAnalyzer` | `SpectrogramAnalyzer` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SpectrumAnalyzer` | `SpectrumAnalyzer` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.StdRandom` | `StdRandom` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Steiner` | `Steiner` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.StepEnvelope` | `StepEnvelope` | 1/124/248 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.StereoDelay` | `StereoDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.StraightFuzz` | `StraightFuzz` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SuperVPScrub` | `SuperVPScrub` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.Synth` | `Synth` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.TSDrive` | `TSDrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.TalkBox` | `TalkBox` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.TapeEcho` | `TapeEcho` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.TextureOscillator` | `TextureOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.ThreeBandComp` | `ThreeBandComp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.ThreeBandEq` | `ThreeBandEq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.ThreeBandLimiter` | `ThreeBandLimiter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.ThreeBandShelves` | `ThreeBandShelves` | 26/164/780 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Tilt` | `Tilt` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.TimeAndPitchOscillator` | `TimeAndPitchOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.ToneStack` | `ToneStack` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.TrackDelay` | `TrackDelay` | 25/40/160 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Tremolo` | `Tremolo` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Tuner` | `Tuner` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.TwoBandEq` | `TwoBandEq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.TwoWayRotarySpeaker` | `TwoWayRotarySpeaker` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.UVIMastering` | `UVIMastering` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.UviDrive` | `UviDrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.UviFilter` | `UviFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Vinyl` | `Vinyl` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.VoiceModulator` | `VoiceModulator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.VosimOscillator` | `VosimOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.VowelFilter` | `VowelFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Vowels` | `Vowels` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.WahWah` | `WahWah` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.WaveShaper` | `WaveShaper` | 1/124/496 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.WaveTableOscillator` | `WaveTableOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_wavetable_oscillator_wave_index_and_fm` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.WavefolderFX` | `WavefolderFX` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.WhiteChorus` | `WhiteChorus` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Widener` | `Widener` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.XpanderFilter` | `XpanderFilter` | 1/124/48236 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |

</details>

