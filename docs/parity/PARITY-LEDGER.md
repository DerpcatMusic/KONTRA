# KONTRA Machine-Attested `L0`–`L4` Proof Ledger

Generated automatically by `tools/parity-board.py --ledger` on commit `f8468eeff6`.
**Zero manual checkboxes. Zero comment matches. Zero `MockHost` / `Opaque` / `NeedsIr` / `report: nothing` / denominator-erasure theater.**

## Executive Reality Check (`L2` Unit vs `L3` Binary Oracle vs `L4` Corpus-Clean)

- **`L3` Binary Differential Oracle (Kontakt 8.13 / UVI 4.0.9 audio & UI parity):** **`0 / 5224 (0.0%)`**
- **`L4` Commercial Corpus Clean (0 audible/script/parse drops):** **`0 / 5224 (0.0%)`**
- **`L2` Unit / Real-Engine Behavioral Tests (NOT binary oracle parity):** **`3172 / 5224 (60.7%)`** (Kontakt `95.8%` across `1489` symbols; UVI `46.4%` across `3714` symbols including all `3,065` XML params and `182` DSP oracle slots)

## Proof Tier Definitions

| Tier | Meaning | Strict Machine Requirement |
|---|---|---|
| **`L0`** | Missing / Unwired / Disqualified | Unimplemented, `HeldOnly`/`Opaque`, `NeedsIr`/`Sidechain`, silent `=> ()` no-op, dead-store (`stub_noop`/`held_noop`), `ignored/unsupported` UVI coverage, silent `Gain(0.0)` stub, fabricated XML attr, missing UVI DSP oracle, or wrong Lua signature |
| **`L1`** | Wired (Unproved) | Live VM + Engine/IR wiring passing all anti-theater disqualifiers (includes smoke/sanity-only DSP modules without Kontakt oracle measurements) |
| **`L2`** | Real-Engine Unit Proof (**NOT** Binary Oracle) | Compiled KSP/Lua/XML executed in real `Engine`/`Rack` (never `MockHost`) or measured Kontakt DSP law test, linked to exact `file::test_fn` + SHA-256 |
| **`L3`** | Signed Offline Differential Oracle | Passing `tools/oracle/receipts/*.json` comparing real Kontakt 8.13 / UVI Workstation 4.0.9 vs KONTRA |
| **`L4`** | Commercial Corpus Clean | `L3` + `0` Broken/Audible/Unsupported diagnostics across every commercial corpus patch using the symbol |

## Honest Baseline Scorecard

| Scope | Total | `L0` Missing/Disq | `L1` Wired | `L2` Unit/Engine | `L3` Binary-Oracle | `L4` Corpus-Clean | `% L2+` (Unit) | `% L3+` (Oracle) | `% L4` (Corpus) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **Kontakt 8.13 Total** | 1489 | 16 | 47 | 1426 | 0 | 0 | 95.8% | 0.0% | 0.0% |
|   `kontakt.dsp.fx_modules` | 78 | 1 | 47 | 30 | 0 | 0 | 38.5% | 0.0% | 0.0% |
|   `kontakt.dsp.mod_targets` | 168 | 2 | 0 | 166 | 0 | 0 | 98.8% | 0.0% | 0.0% |
|   `kontakt.host.runtime` | 14 | 0 | 0 | 14 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `kontakt.ksp.callbacks` | 16 | 0 | 0 | 16 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `kontakt.ksp.commands` | 264 | 12 | 0 | 252 | 0 | 0 | 95.5% | 0.0% | 0.0% |
|   `kontakt.ksp.control_pars` | 94 | 0 | 0 | 94 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `kontakt.ksp.engine_pars` | 708 | 0 | 0 | 708 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `kontakt.ksp.event_pars` | 34 | 0 | 0 | 34 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `kontakt.ksp.loop_pars` | 6 | 0 | 0 | 6 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `kontakt.ksp.ui_controls` | 16 | 0 | 0 | 16 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `kontakt.ksp.vars` | 72 | 1 | 0 | 71 | 0 | 0 | 98.6% | 0.0% | 0.0% |
|   `kontakt.ksp.zone_pars` | 19 | 0 | 0 | 19 | 0 | 0 | 100.0% | 0.0% | 0.0% |
| **UVI Workstation 4.0.9 Total** | 3714 | 1581 | 408 | 1725 | 0 | 0 | 46.4% | 0.0% | 0.0% |
|   `uvi.dsp.oracle` | 182 | 182 | 0 | 0 | 0 | 0 | 0.0% | 0.0% | 0.0% |
|   `uvi.lua.callbacks` | 14 | 0 | 0 | 14 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `uvi.lua.classes` | 200 | 0 | 0 | 200 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `uvi.lua.globals` | 71 | 0 | 0 | 71 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `uvi.xml.elements` | 182 | 21 | 0 | 161 | 0 | 0 | 88.5% | 0.0% | 0.0% |
|   `uvi.xml.params` | 3065 | 1378 | 408 | 1279 | 0 | 0 | 41.7% | 0.0% | 0.0% |
| **Ample Sound (.acpf / .ascf) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `ample.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `ample.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `ample.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
| **DecentSampler (.dspreset / .dslibrary) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `decentsampler.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `decentsampler.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `decentsampler.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
| **Hydrogen (.h2drumkit / drumkit.xml) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `hydrogen.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `hydrogen.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `hydrogen.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
| **KONTRA Native (.kontra) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `native.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `native.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `native.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
| **SoundFont 2 (.sf2) Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `sf2.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `sf2.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `sf2.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
| **SFZ v1/v2 / ARIA Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `sfz.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `sfz.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `sfz.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
| **Toontrack SD3 / EZD Total** | 3 | 0 | 0 | 3 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `toontrack.format.loader` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `toontrack.format.translation` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
|   `toontrack.host.runtime` | 1 | 0 | 0 | 1 | 0 | 0 | 100.0% | 0.0% | 0.0% |
| **Grand Total** | 5224 | 1597 | 455 | 3172 | 0 | 0 | 60.7% | 0.0% | 0.0% |

## UVI 4.0.9 Binary Schema Audit (Automated Fabrication Detector)

- **Fabricated XML tags absent from `uvi_abi.toml`:** `0` (none)
- **Fabricated XML attributes absent from `uvi_abi.toml`:** `0`
- **Diagnostic-laundered `report: nothing` FX modules:** `0`

## Top Commercial Corpus `L0` Gaps (Ranked by Real Library Usage)

| Symbol ID | Format | Category | Libs | Patches | Calls | Disqualifier / Gap |
|---|---|---|---:|---:|---:|---|
| `uvi.xml.elem.OnePole` | uvi | `xml.elements` | 26 | 164 | 54430 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.AuxEffect` | uvi | `xml.elements` | 26 | 164 | 1700 | uvi-elements.tsv coverage='mapped;mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.Gain` | uvi | `xml.elements` | 26 | 164 | 1112 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.ThreeBandShelves` | uvi | `xml.elements` | 26 | 164 | 780 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.SampledReverb` | uvi | `xml.elements` | 26 | 164 | 364 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.LFO` | uvi | `xml.elements` | 26 | 164 | 235 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.GainMatrix` | uvi | `xml.elements` | 25 | 40 | 6180 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.EffectRack` | uvi | `xml.elements` | 25 | 40 | 440 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.Convolver` | uvi | `xml.elements` | 25 | 40 | 376 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.TrackDelay` | uvi | `xml.elements` | 25 | 40 | 160 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.DigitalEq` | uvi | `xml.elements` | 25 | 40 | 80 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `kontakt.ksp.cmd.disable_logging` | kontakt | `ksp.commands` | 3 | 75 | 225 | ksp_status reports stub_noop |
| `uvi.xml.elem.Phasor` | uvi | `xml.elements` | 1 | 124 | 496 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.WaveShaper` | uvi | `xml.elements` | 1 | 124 | 496 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.SparkVerb` | uvi | `xml.elements` | 1 | 124 | 248 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.StepEnvelope` | uvi | `xml.elements` | 1 | 124 | 248 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.Drive` | uvi | `xml.elements` | 1 | 124 | 124 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.DualDelay` | uvi | `xml.elements` | 1 | 124 | 124 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.FeedbackMachine` | uvi | `xml.elements` | 1 | 124 | 124 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.Maximizer` | uvi | `xml.elements` | 1 | 124 | 124 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `uvi.xml.elem.MultiLFO` | uvi | `xml.elements` | 1 | 124 | 124 | uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `kontakt.ksp.cmd.set_nks_nav_par` | kontakt | `ksp.commands` | 1 | 25 | 5549 | ksp_status reports held_noop |
| `kontakt.ksp.cmd.set_nks_nav_name` | kontakt | `ksp.commands` | 1 | 25 | 1298 | ksp_status reports held_noop |
| `kontakt.ksp.cmd.load_native_ui` | kontakt | `ksp.commands` | 1 | 25 | 49 | ksp_status reports held_noop |
| `kontakt.ksp.cmd.reset_nks_nav` | kontakt | `ksp.commands` | 1 | 25 | 49 | ksp_status reports held_noop |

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

<details><summary><b>kontakt.dsp.fx_modules</b> — 78 symbols (L0:1 · L1:47 · L2:30 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.dsp.delay` | `Delay (legacy)` | — | L2 `crates/engine/effects/tests/legacy_delay_measured.rs::the_legacy_delay_matches_the_reference_render` (`67fdb85330`) |
| `L2` | `kontakt.dsp.chorus` | `Chorus (legacy)` | — | L2 `crates/dsp/delay/tests/delay.rs::legacy_chorus_and_flanger_land_near_the_native_vectors` (`265a948c44`) |
| `L2` | `kontakt.dsp.flanger` | `Flanger (legacy)` | — | L2 `crates/dsp/delay/tests/delay.rs::legacy_chorus_and_flanger_land_near_the_native_vectors` (`265a948c44`) |
| `L2` | `kontakt.dsp.gainer` | `Gainer` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::dynamics_rotator_phaser_utility_and_convolution_match_oracle_laws` (`c5ae853777`) |
| `L1` | `kontakt.dsp.phaser` | `Phaser (legacy)` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.reverb` | `Reverb (legacy)` | — | L2 `crates/engine/effects/tests/legacy_reverb_measured.rs::the_legacy_reverb_matches_the_reference_render` (`d1a3b965e6`) |
| `L1` | `kontakt.dsp.convolution` | `Convolution` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.send_levels` | `Send Levels` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.filter` | `Filter` | — | L2 `crates/dsp/filter/tests/formant.rs::the_formant_matches_kontakt_within_a_tenth_of_a_db` (`555ff65301`) |
| `L2` | `kontakt.dsp.compressor` | `Compressor` | — | L2 `crates/format/kontakt/src/effects.rs::enhanced_compressor_matches_kontakt_oracle_golden_vectors` (`c55493ab48`) |
| `L2` | `kontakt.dsp.inverter` | `Inverter` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::dynamics_rotator_phaser_utility_and_convolution_match_oracle_laws` (`c5ae853777`) |
| `L1` | `kontakt.dsp.dyx` | `DYX` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.limiter` | `Limiter` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.saturation` | `Saturation` | — | L2 `crates/dsp/drive/tests/drive.rs::the_curves_match_v1s_measured_transfer_vectors` (`b453cfe9a0`) |
| `L2` | `kontakt.dsp.distortion` | `Distortion` | — | L2 `crates/format/kontakt/src/effects.rs::distortion_matches_kontakt_oracle_tube_and_dc_blocker` (`c55493ab48`) |
| `L2` | `kontakt.dsp.stereo_modeller` | `Stereo Modeller` | — | L2 `crates/format/kontakt/src/effects.rs::stereo_modeller_matches_kontakt_oracle_width_pan_and_pseudo_haas` (`c55493ab48`) |
| `L1` | `kontakt.dsp.lo_fi` | `Lo-Fi` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.skreamer` | `Skreamer` | — | L2 `crates/dsp/drive/src/overdrive.rs::a_sine_matches_the_native_core` (`32530389d2`) |
| `L1` | `kontakt.dsp.rotator` | `Rotator` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.twang` | `Twang` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.cabinet` | `Cabinet` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.tape_saturator` | `Tape Saturator` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::tape_saturator_matches_kontakt_oracle_curve_and_hf_rolloff` (`c5ae853777`) |
| `L2` | `kontakt.dsp.transient_master` | `Transient Master` | — | L2 `crates/dsp/dynamics/tests/dynamics.rs::the_transient_shaper_matches_the_native_core` (`addc7ac636`) |
| `L2` | `kontakt.dsp.solid_g_eq` | `Solid G-EQ` | — | L2 `crates/format/kontakt/src/effects.rs::solid_g_eq_matches_kontakt_oracle_bands` (`c55493ab48`) |
| `L2` | `kontakt.dsp.solid_bus_comp` | `Solid Bus Comp` | — | L2 `crates/format/kontakt/src/effects.rs::solid_bus_comp_matches_kontakt_oracle_auto_release_and_ratio` (`c55493ab48`) |
| `L1` | `kontakt.dsp.feedback_compressor` | `Feedback Compressor` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.jump` | `Jump` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.van51` | `Van51` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.ac_box` | `AC Box` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.hot_solo` | `Hot Solo` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.bass_invader` | `Bass Invader` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.cat` | `Cat` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.dstortion` | `DStortion` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.plate_reverb` | `Plate Reverb` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.cry_wah` | `Cry Wah` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::cry_wah_matches_kontakt_oracle_frequency_response_across_pedal_sweep` (`c5ae853777`) |
| `L1` | `kontakt.dsp.reverb2` | `Reverb` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.replika` | `Replika` | — | L2 `crates/format/kontakt/src/effects.rs::replika_matches_kontakt_oracle_echo_gains_and_bodies` (`c55493ab48`) |
| `L2` | `kontakt.dsp.phasis` | `Phasis` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::phasis_matches_kontakt_oracle_notches_mix_and_feedback` (`c5ae853777`) |
| `L2` | `kontakt.dsp.flair` | `Flair` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::flair_and_choral_match_kontakt_oracle_comb_and_ensemble_laws` (`c5ae853777`) |
| `L2` | `kontakt.dsp.choral` | `Choral` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::flair_and_choral_match_kontakt_oracle_comb_and_ensemble_laws` (`c5ae853777`) |
| `L0` | `kontakt.dsp.core_cell` | `Core Cell` | — | DISQUALIFIED: silent stub: ir::EffectKind::Gain(0.0) placeholder in crates/format/kontakt-effects/src/core_cell.rs |
| `L2` | `kontakt.dsp.hilbert_limiter` | `Hilbert Limiter` | — | L2 `crates/format/kontakt/src/effects.rs::limiters_lofi_raum_wowflutter_and_bus_comp_match_oracle_laws` (`c55493ab48`) |
| `L2` | `kontakt.dsp.supercharger` | `Supercharger` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::supercharger_gt_matches_kontakt_oracle_saturator_ceilings_and_compressor` (`c5ae853777`) |
| `L1` | `kontakt.dsp.bass_pro` | `Bass Pro` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.psyche_delay` | `Psyche Delay` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::psyche_delay_matches_kontakt_oracle_echo_times_feedback_and_pitch` (`c5ae853777`) |
| `L2` | `kontakt.dsp.ring_modulator` | `Ring Modulator` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::ring_modulator_matches_kontakt_oracle_carrier_ring_edge_and_fm` (`c5ae853777`) |
| `L1` | `kontakt.dsp.raum` | `Raum` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.bite` | `Bite` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::bite_matches_kontakt_oracle_sinc2_hpf_and_filter_rolloff` (`c5ae853777`) |
| `L2` | `kontakt.dsp.freak` | `Freak` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::freak_matches_kontakt_oracle_ssb_frequency_shift_and_am_envelope` (`c5ae853777`) |
| `L1` | `kontakt.dsp.vibrato_chorus` | `Vibrato Chorus` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.wow_flutter` | `Wow / Flutter` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.twin_delay` | `Twin Delay` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::twin_delay_matches_kontakt_oracle_timing_feedback_cross_and_width` (`c5ae853777`) |
| `L2` | `kontakt.dsp.stereo_tune` | `Stereo Tune` | — | L2 `crates/engine/effects/tests/oracle_dsp_measured.rs::stereo_tune_matches_kontakt_oracle_detune_ratio_split_spread_and_mix` (`c5ae853777`) |
| `L1` | `kontakt.dsp.beat_masher` | `Beat Masher` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.gater` | `Gater` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.beat_slicer` | `Beat Slicer` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.reverse_grain` | `Reverse Grain` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.transpose_stretch` | `Transpose Stretch` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.skreamer_deluxe` | `Skreamer Deluxe` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.dirt` | `Dirt` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.kolor` | `Kolor` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.superfast_100` | `SuperFast 100` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.chainsaw` | `Chainsaw` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.ep_preamps` | `EP Preamps` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.fuzz` | `Fuzz` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.big_fuzz` | `Big Fuzz` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.reverb_delight` | `Reverb Delight` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.surround_panner` | `Surround Panner` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.lfo` | `BParLFO` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.arp` | `BParArp` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.envf` | `BParEnvF` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.glide` | `BParGlide` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.externalmod` | `BParExternalMod` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.internalmod` | `BParInternalMod` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.zonelevelenv` | `BZoneLevelEnv` | — | wired (no L2 receipt) |
| `L2` | `kontakt.dsp.ahdsr` | `BParEnv_AHDSR` | — | L2 `crates/engine/engine/src/voice_gain.rs::kt01_ahdsr_time_route_and_sustain_match_binary_fcubic_values` (`81ca846172`) |
| `L1` | `kontakt.dsp.fm7` | `BParEnv_FM7` | — | wired (no L2 receipt) |
| `L1` | `kontakt.dsp.dbd` | `BParEnv_DBD` | — | wired (no L2 receipt) |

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
| `L2` | `kontakt.host.bmp_pictures` | `BMP Artwork Decoder (Legacy Skins)` | — | L2 `crates/app/ui-pictures/src/lib.rs::bmp_decodes_24bit_32bit_8bit_and_multiframe_strips` (`2c9a3a1175`) |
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

<details><summary><b>kontakt.ksp.commands</b> — 264 symbols (L0:12 · L1:0 · L2:252 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.ksp.cmd.abs` | `abs` | 11/157/21834 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.acos` | `acos` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.add_menu_item` | `add_menu_item` | 11/163/7866 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.add_text_line` | `add_text_line` | 5/95/16150 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.allow_group` | `allow_group` | 10/158/12953 | L2 `crates/app/host/tests/ksp_callbacks.rs::and_or_skip_their_right_side_once_the_left_decides` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.array_equal` | `array_equal` | 1/4/16 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.asin` | `asin` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.atan` | `atan` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.attach_level_meter` | `attach_level_meter` | 4/28/173 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::an_attached_level_meter_shows_its_channel` (`051eb59ecf`) |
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
| `L2` | `kontakt.ksp.cmd.detect_drum_type` | `detect_drum_type` | — | L2 `crates/engine/engine/tests/ksp.rs::detect_sample_drum_and_instrument_types_classify_audio` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.detect_instrument_type` | `detect_instrument_type` | — | L2 `crates/engine/engine/tests/ksp.rs::detect_sample_drum_and_instrument_types_classify_audio` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.detect_key` | `detect_key` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_measure_a_zones_sample_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_loudness` | `detect_loudness` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_read_what_kontakt_reads_of_a_tone` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_peak` | `detect_peak` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_measure_a_zones_sample_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_pitch` | `detect_pitch` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_measure_a_zones_sample_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_rms` | `detect_rms` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_read_what_kontakt_reads_of_a_tone` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_sample_type` | `detect_sample_type` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_measure_a_zones_sample_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.detect_tempo` | `detect_tempo` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::detections_read_what_kontakt_reads_of_a_tone` (`688d7d8e2d`) |
| `L0` | `kontakt.ksp.cmd.disable_logging` | `disable_logging` | 3/75/225 | DISQUALIFIED: ksp_status reports stub_noop |
| `L2` | `kontakt.ksp.cmd.disallow_group` | `disallow_group` | 11/159/977 | L2 `crates/app/host/tests/ksp_callbacks.rs::and_or_skip_their_right_side_once_the_left_decides` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.dont_use_machine_mode` | `dont_use_machine_mode` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.event_status` | `event_status` | 5/31/287 | L2 `crates/app/host/tests/ksp_callbacks.rs::event_status_reports_midi_queue_and_inactive_on_ignored` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.exit` | `exit` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.exp` | `exp` | 2/46/92 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.exp2` | `exp2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L0` | `kontakt.ksp.cmd.expose_controls` | `expose_controls` | — | DISQUALIFIED: ksp_status reports stub_noop |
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
| `L2` | `kontakt.ksp.cmd.get_engine_par_disp_m` | `get_engine_par_disp_m` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_multi_engine_par_m_changes_rendered_audio_and_reads_back` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.get_engine_par_m` | `get_engine_par_m` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_multi_engine_par_m_changes_rendered_audio_and_reads_back` (`1d56c3d76e`) |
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
| `L2` | `kontakt.ksp.cmd.get_scale` | `get_scale` | 1/11/48 | L2 `crates/engine/engine/tests/ksp.rs::ksp_scales_global_key_and_subscribe_async_mutate_real_state` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.get_scale_name` | `get_scale_name` | 1/11/22 | L2 `crates/engine/engine/tests/ksp.rs::ksp_scales_global_key_and_subscribe_async_mutate_real_state` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.get_sel_zones_idx` | `get_sel_zones_idx` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::group_names_selected_zones_and_the_event_par_array` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.get_target_idx` | `get_target_idx` | 2/26/398 | L2 `crates/app/host/tests/ksp_params.rs::ksp_engine_par_init_readback_cases` (`423b91c058`) |
| `L2` | `kontakt.ksp.cmd.get_ui_id` | `get_ui_id` | 11/163/3732577 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.get_ui_wf_property` | `get_ui_wf_property` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::a_waveform_property_reads_back_as_set` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.get_voice_limit` | `get_voice_limit` | — | L2 `crates/engine/engine/tests/ksp.rs::set_voice_limit_enforces_real_simultaneous_voice_cap` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.get_zone_id` | `get_zone_id` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_maps_zone_indices_to_ids_and_reads_lengths` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.get_zone_par` | `get_zone_par` | 1/25/25 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.get_zone_status` | `get_zone_status` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_script_reads_a_zones_sample_status_and_loop` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.group_name` | `group_name` | 6/102/9687 | L2 `crates/app/host/tests/ksp_callbacks.rs::group_names_selected_zones_and_the_event_par_array` (`a5546fd367`) |
| `L0` | `kontakt.ksp.cmd.hide_inst_icon` | `hide_inst_icon` | — | DISQUALIFIED: ksp_status reports stub_noop |
| `L2` | `kontakt.ksp.cmd.hide_part` | `hide_part` | 1/25/212 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.ignore_controller` | `ignore_controller` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::the_controller_callback_sees_and_can_swallow_a_controller` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.ignore_event` | `ignore_event` | 10/158/1048 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.ignore_midi` | `ignore_midi` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::wildcard_note_off_ends_note_on_port_b` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.in_range` | `in_range` | 10/162/2954 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.inc` | `inc` | 11/163/886686 | L2 `crates/app/host/tests/ksp_callbacks.rs::pedal_up_runs_on_release_again_for_the_notes_it_held` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.instpers` | `instpers` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.int` | `int` | 2/26/1189 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.int_to_real` | `int_to_real` | 7/99/591734 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_real_zero_over_zero_converts_as_kontakt_does` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.load_array` | `load_array` | 3/29/634 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_missing_data_folder_array_leaves_it_and_completes_with_failure` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.load_array_str` | `load_array_str` | 3/31/95 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_array_file_named_by_path_loads_in_init` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.load_ir_sample` | `load_ir_sample` | 6/56/115 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L0` | `kontakt.ksp.cmd.load_komplete_ui` | `load_komplete_ui` | — | DISQUALIFIED: ksp_status reports held_noop |
| `L2` | `kontakt.ksp.cmd.load_midi_file` | `load_midi_file` | — | L2 `crates/app/host/tests/rack_state_and_presets.rs::a_midi_object_saves_and_a_midi_file_loads_after_init` (`3f7d5d6236`) |
| `L0` | `kontakt.ksp.cmd.load_native_ui` | `load_native_ui` | 1/25/49 | DISQUALIFIED: ksp_status reports held_noop |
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
| `L2` | `kontakt.ksp.cmd.move_control_px` | `move_control_px` | 8/158/19127 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.ms_to_ticks` | `ms_to_ticks` | 1/1/1 | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.msb` | `msb` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.note_off` | `note_off` | 11/149/3246 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_child_whose_own_release_is_ignored_rings_until_its_note_off` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.num_elements` | `num_elements` | 9/159/69430 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.num_slices_zone` | `num_slices_zone` | — | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_zone_slice_queries_match_kontakt_8_13_1` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.output_channel_name` | `output_channel_name` | 7/133/716 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_init_and_callback_message_cases` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.pers` | `pers` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`1d56c3d76e`) |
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
| `L0` | `kontakt.ksp.cmd.reset_nks_nav` | `reset_nks_nav` | 1/25/49 | DISQUALIFIED: ksp_status reports held_noop |
| `L2` | `kontakt.ksp.cmd.reset_rls_trig_counter` | `reset_rls_trig_counter` | 5/84/184 | L2 `crates/app/host/tests/ksp_callbacks.rs::reset_rls_trig_counter_restarts_the_release_triggers_decay` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.round` | `round` | 7/103/43638 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.save_array` | `save_array` | 6/84/143 | L2 `crates/app/host/tests/rack_state_and_presets.rs::an_array_saved_by_dialog_loads_back_from_the_file_picked` (`3f7d5d6236`) |
| `L2` | `kontakt.ksp.cmd.save_array_str` | `save_array_str` | 2/7/61 | L2 `crates/app/host/tests/rack_state_and_presets.rs::an_array_saved_by_path_loads_back_and_a_file_of_another_array_does_not` (`3f7d5d6236`) |
| `L2` | `kontakt.ksp.cmd.save_midi_file` | `save_midi_file` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_object_rescales_ticks_to_960_ppq_honors_export_area_idx_and_keeps_mf_get_mark_zero` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.search` | `search` | 10/151/58646 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_control_help` | `set_control_help` | 3/51/1611 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.set_control_par` | `set_control_par` | 11/163/4192547 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_arr` | `set_control_par_arr` | 4/28/175 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_draws_a_table_step_by_step` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_real` | `set_control_par_real` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_real_arr` | `set_control_par_real_arr` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::const_real_mod_and_comparisons_fold_and_finite_guard_sanitizes_nan_inf` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_str` | `set_control_par_str` | 11/163/469875 | L2 `crates/app/host/tests/formats.rs::nks2_nav_ksp_and_control_par_live_mapping` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_control_par_str_arr` | `set_control_par_str_arr` | 2/26/1226 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_controller` | `set_controller` | 9/145/2698 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_scripts_own_controller_moves_a_view_switch_linked_to_it` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_engine_par` | `set_engine_par` | 11/163/232156 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_engine_par_m` | `set_engine_par_m` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_multi_engine_par_m_changes_rendered_audio_and_reads_back` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.set_event_mark` | `set_event_mark` | 2/25/60 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_event_par` | `set_event_par` | 8/124/1321 | L2 `crates/app/host/tests/ksp_callbacks.rs::group_names_selected_zones_and_the_event_par_array` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_event_par_arr` | `set_event_par_arr` | 8/131/8721 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_sends_a_note_its_modulation_value` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_global_key` | `set_global_key` | 1/11/33 | L2 `crates/app/host/tests/formats.rs::microtuning_scala_19tet_and_just_intonation_shift_audio_pitch` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_global_scale` | `set_global_scale` | 1/11/33 | L2 `crates/app/host/tests/formats.rs::microtuning_scala_19tet_and_just_intonation_shift_audio_pitch` (`ff8ee6eef6`) |
| `L2` | `kontakt.ksp.cmd.set_key_color` | `set_key_color` | 11/163/314323 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_key_name` | `set_key_name` | 6/112/124343 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_key_pressed` | `set_key_pressed` | 7/127/55664 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::script_key_colours_reach_the_keybed` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.set_key_pressed_support` | `set_key_pressed_support` | 6/126/150 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::script_key_colours_reach_the_keybed` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.set_key_type` | `set_key_type` | 8/130/295340 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_keyrange` | `set_keyrange` | 5/87/158295 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_knob_defval` | `set_knob_defval` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_knob_label` | `set_knob_label` | 4/58/1247 | L2 `crates/app/host/tests/oracle_probes.rs::tools/kontakt-oracle/probes/ksp/control_pars_7.kspp` (`90ac94d104`) |
| `L2` | `kontakt.ksp.cmd.set_knob_unit` | `set_knob_unit` | 4/58/307 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.set_listener` | `set_listener` | 10/136/380 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_listener_timer_runs_its_callback` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_loop_par` | `set_loop_par` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L0` | `kontakt.ksp.cmd.set_map_editor_event_color` | `set_map_editor_event_color` | — | DISQUALIFIED: ksp_status reports stub_noop |
| `L2` | `kontakt.ksp.cmd.set_menu_item_str` | `set_menu_item_str` | 7/105/46605 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_menu_item_value` | `set_menu_item_value` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_menu_item_visibility` | `set_menu_item_visibility` | 7/105/185066 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_back_its_menus_texts_and_keys` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.set_midi` | `set_midi` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::wildcard_note_off_ends_note_on_port_b` (`a5546fd367`) |
| `L0` | `kontakt.ksp.cmd.set_nks_nav_name` | `set_nks_nav_name` | 1/25/1298 | DISQUALIFIED: ksp_status reports held_noop |
| `L0` | `kontakt.ksp.cmd.set_nks_nav_par` | `set_nks_nav_par` | 1/25/5549 | DISQUALIFIED: ksp_status reports held_noop |
| `L2` | `kontakt.ksp.cmd.set_note_controller` | `set_note_controller` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::note_controller_reaches_the_other_slots_only` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_nrpn` | `set_nrpn` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_set_rpn_and_set_nrpn_emit_real_14bit_midi_cc_sequences` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.set_num_user_zones` | `set_num_user_zones` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_poly_at` | `set_poly_at` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_on_poly_at_change_velo_find_group_and_find_target` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_rpn` | `set_rpn` | 1/11/77 | L2 `crates/engine/engine/tests/ksp.rs::ksp_set_rpn_and_set_nrpn_emit_real_14bit_midi_cc_sequences` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.set_sample` | `set_sample` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::a_user_zone_takes_parameters_a_sample_and_a_loop_in_init` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_script_title` | `set_script_title` | 11/163/307 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.set_skin_offset` | `set_skin_offset` | 5/31/49 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::a_page_the_script_moves_after_init_refreshes_without_rebuilding_widgets` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.set_snapshot_type` | `set_snapshot_type` | 4/30/30 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::snapshot_recall_uses_unmutated_base_plan_applies_snapshot_state_and_resolves_nksn_skins` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.cmd.set_table_steps_shown` | `set_table_steps_shown` | 2/26/398 | L2 `crates/app/host/tests/oracle_probes.rs::tools/ksp-ui/probes/hiding.ksp` (`dcc933a451`) |
| `L2` | `kontakt.ksp.cmd.set_text` | `set_text` | 6/78/9730 | L2 `crates/app/host/tests/rack_routing_and_audio.rs::lifecycle_zero_idle_look_and_capture_across_100_blocks` (`ec1ac53524`) |
| `L2` | `kontakt.ksp.cmd.set_ui_color` | `set_ui_color` | 2/50/50 | L2 `crates/engine/engine/tests/ksp.rs::ksp_control_par_real_and_page_look_round_trip_in_ui_store` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.set_ui_height` | `set_ui_height` | 2/14/28 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.set_ui_height_px` | `set_ui_height_px` | 11/163/224 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.set_ui_wf_property` | `set_ui_wf_property` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::waveform_text_lines_custom_ids_and_messages_reach_the_tree` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.set_ui_width_px` | `set_ui_width_px` | 8/128/153 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::the_tree_carries_what_init_set` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.cmd.set_voice_limit` | `set_voice_limit` | 1/1/2 | L2 `crates/engine/engine/tests/ksp.rs::ksp_scales_global_key_and_subscribe_async_mutate_real_state` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.set_zone_par` | `set_zone_par` | 1/25/150 | L2 `crates/app/host/tests/ksp_dsp_parity.rs::ksp_partial_commands_and_will_never_terminate` (`fe6f11139b`) |
| `L2` | `kontakt.ksp.cmd.sgn` | `sgn` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sh_left` | `sh_left` | 7/113/1070 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sh_right` | `sh_right` | 7/127/6796 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L0` | `kontakt.ksp.cmd.show_library_tab` | `show_library_tab` | — | DISQUALIFIED: ksp_status reports stub_noop |
| `L2` | `kontakt.ksp.cmd.signbit` | `signbit` | 1/25/175 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sin` | `sin` | 5/101/105 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sort` | `sort` | 3/26/118 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.sqrt` | `sqrt` | 2/26/151 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_all_math_bitwise_array_and_control_flow_builtins` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.stop_wait` | `stop_wait` | 3/75/1028 | L2 `crates/app/host/tests/ksp_callbacks.rs::stop_wait_ends_the_current_wait_or_every_wait` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.subscribe_async` | `subscribe_async` | 1/11/22 | L2 `crates/engine/engine/tests/ksp.rs::ksp_scales_global_key_and_subscribe_async_mutate_real_state` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.cmd.tan` | `tan` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_remaining_7_ksp_commands_to_100_percent` (`4f10c20045`) |
| `L2` | `kontakt.ksp.cmd.ticks_to_ms` | `ticks_to_ms` | 3/50/168 | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.wait` | `wait` | 11/145/5360 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_callback_knows_its_event_after_a_wait` (`a5546fd367`) |
| `L2` | `kontakt.ksp.cmd.wait_async` | `wait_async` | 3/32/156 | L2 `crates/app/host/tests/ksp_params.rs::wait_async_holds_until_the_effect_type_is_installed` (`423b91c058`) |
| `L2` | `kontakt.ksp.cmd.wait_ticks` | `wait_ticks` | — | L2 `crates/engine/engine/tests/ksp.rs::multi_script_player_routing_channel_gate_and_sample_offset_waits` (`1d56c3d76e`) |
| `L0` | `kontakt.ksp.cmd.watch_array_idx` | `watch_array_idx` | — | DISQUALIFIED: ksp_status reports stub_noop |
| `L0` | `kontakt.ksp.cmd.watch_var` | `watch_var` | — | DISQUALIFIED: ksp_status reports stub_noop |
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
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_KEY` | `$CONTROL_PAR_KEY` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_control_pars_key_wavetable_identifier_and_none` (`1d56c3d76e`) |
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
| `L2` | `kontakt.ctrlpar.CONTROL_PAR_WAVETABLE` | `$CONTROL_PAR_WAVETABLE` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_control_pars_key_wavetable_identifier_and_none` (`1d56c3d76e`) |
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
| `L2` | `kontakt.par.ENGINE_PAR_AUX_LEVEL_0` | `$ENGINE_PAR_AUX_LEVEL_0` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_AUX_LEVEL_1` | `$ENGINE_PAR_AUX_LEVEL_1` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_AUX_LEVEL_2` | `$ENGINE_PAR_AUX_LEVEL_2` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_AUX_LEVEL_3` | `$ENGINE_PAR_AUX_LEVEL_3` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`1d56c3d76e`) |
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
| `L2` | `kontakt.par.ENGINE_PAR_COMP_LINK` | `$ENGINE_PAR_COMP_LINK` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_COMP_TYPE` | `$ENGINE_PAR_COMP_TYPE` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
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
| `L2` | `kontakt.par.ENGINE_PAR_FILTER_LADDER_HQ` | `$ENGINE_PAR_FILTER_LADDER_HQ` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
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
| `L2` | `kontakt.par.ENGINE_PAR_GROUP_DYNAMICS` | `$ENGINE_PAR_GROUP_DYNAMICS` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`1d56c3d76e`) |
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
| `L2` | `kontakt.par.ENGINE_PAR_MIDI_CHANNEL` | `$ENGINE_PAR_MIDI_CHANNEL` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_live_start_criteria_aux_levels_post_fx_midi_ch_vg_envf_and_group_dynamics_audio_proof` (`1d56c3d76e`) |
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
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_CC_MAX` | `$ENGINE_PAR_START_CRITERIA_CC_MAX` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_CC_MIN` | `$ENGINE_PAR_START_CRITERIA_CC_MIN` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_CONTROLLER` | `$ENGINE_PAR_START_CRITERIA_CONTROLLER` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_CYCLE_CLASS` | `$ENGINE_PAR_START_CRITERIA_CYCLE_CLASS` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_KEY_MAX` | `$ENGINE_PAR_START_CRITERIA_KEY_MAX` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_KEY_MIN` | `$ENGINE_PAR_START_CRITERIA_KEY_MIN` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_MODE` | `$ENGINE_PAR_START_CRITERIA_MODE` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group` (`a5546fd367`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_NEXT_CRIT` | `$ENGINE_PAR_START_CRITERIA_NEXT_CRIT` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_SEQ_ONLY` | `$ENGINE_PAR_START_CRITERIA_SEQ_ONLY` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_SLICE_IDX` | `$ENGINE_PAR_START_CRITERIA_SLICE_IDX` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
| `L2` | `kontakt.par.ENGINE_PAR_START_CRITERIA_ZONE_IDX` | `$ENGINE_PAR_START_CRITERIA_ZONE_IDX` | — | L2 `crates/engine/engine/tests/ksp.rs::start_criteria_voice_group_comp_and_filter_ladder_hq_dispatch` (`1d56c3d76e`) |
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
| `L2` | `kontakt.evpar.EVENT_PAR_MIDI_CHANNNEL` | `$EVENT_PAR_MIDI_CHANNNEL` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_event_pars_output_mpe_and_vol` (`1d56c3d76e`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MIDI_COMMAND` | `$EVENT_PAR_MIDI_COMMAND` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MOD_VALUE_EX_ID` | `$EVENT_PAR_MOD_VALUE_EX_ID` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::event_parameter_arrays_hold_group_custom_and_modulation_values` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MOD_VALUE_ID` | `$EVENT_PAR_MOD_VALUE_ID` | 4/96/2580 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_script_sends_a_note_its_modulation_value` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MPE_PITCH` | `$EVENT_PAR_MPE_PITCH` | — | L2 `crates/engine/engine/tests/ksp.rs::mpe_event_pars_and_load_komplete_ui_work_cleanly` (`1d56c3d76e`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MPE_PRESSURE` | `$EVENT_PAR_MPE_PRESSURE` | — | L2 `crates/engine/engine/tests/ksp.rs::mpe_event_pars_and_load_komplete_ui_work_cleanly` (`1d56c3d76e`) |
| `L2` | `kontakt.evpar.EVENT_PAR_MPE_SLIDE` | `$EVENT_PAR_MPE_SLIDE` | — | L2 `crates/engine/engine/tests/ksp.rs::mpe_event_pars_and_load_komplete_ui_work_cleanly` (`1d56c3d76e`) |
| `L2` | `kontakt.evpar.EVENT_PAR_NOTE` | `$EVENT_PAR_NOTE` | 5/101/477 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_NOTE_LENGTH` | `$EVENT_PAR_NOTE_LENGTH` | 1/11/77 | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::midi_events_are_addressed_by_track_and_by_mark` (`688d7d8e2d`) |
| `L2` | `kontakt.evpar.EVENT_PAR_OUTPUT_INDEX` | `$EVENT_PAR_OUTPUT_INDEX` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp6_event_par_output_type_index_and_writable_midi_channel` (`1d56c3d76e`) |
| `L2` | `kontakt.evpar.EVENT_PAR_OUTPUT_TYPE` | `$EVENT_PAR_OUTPUT_TYPE` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp6_event_par_output_type_index_and_writable_midi_channel` (`1d56c3d76e`) |
| `L2` | `kontakt.evpar.EVENT_PAR_PAN` | `$EVENT_PAR_PAN` | 3/27/112 | L2 `crates/app/host/tests/ksp_callbacks.rs::change_vol_tune_pan_mode_two_and_clamps_across_slots` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_PLAY_POS` | `$EVENT_PAR_PLAY_POS` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_POS` | `$EVENT_PAR_POS` | 1/11/22 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_REL_VELOCITY` | `$EVENT_PAR_REL_VELOCITY` | 1/25/207 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_SOURCE` | `$EVENT_PAR_SOURCE` | 5/101/383 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_note_played_in_one_slot_passes_the_slots_after_it` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_TRACK_NR` | `$EVENT_PAR_TRACK_NR` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_TUNE` | `$EVENT_PAR_TUNE` | 6/102/926 | L2 `crates/app/host/tests/ksp_callbacks.rs::change_vol_tune_pan_mode_two_and_clamps_across_slots` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_VELOCITY` | `$EVENT_PAR_VELOCITY` | 3/75/219 | L2 `crates/app/host/tests/ksp_callbacks.rs::ksp_event_pars_marks_and_status` (`a5546fd367`) |
| `L2` | `kontakt.evpar.EVENT_PAR_VOL` | `$EVENT_PAR_VOL` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_event_pars_output_mpe_and_vol` (`1d56c3d76e`) |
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

<details><summary><b>kontakt.ksp.vars</b> — 72 symbols (L0:1 · L1:0 · L2:71 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `kontakt.ksp.var.NI_DND_ITEMS_ARRAY` | `!NI_DND_ITEMS_ARRAY` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dnd_items_array_and_midi_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.NI_DND_ITEMS_AUDIO` | `!NI_DND_ITEMS_AUDIO` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::a_file_dropped_on_a_mouse_area_reaches_its_callback` (`051eb59ecf`) |
| `L2` | `kontakt.ksp.var.NI_DND_ITEMS_MIDI` | `!NI_DND_ITEMS_MIDI` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dnd_items_array_and_midi_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.CC_NUM` | `$CC_NUM` | 10/146/1516 | L2 `crates/app/host/tests/ksp_callbacks.rs::at_pedal_up_a_script_sees_the_keys_it_held_as_up` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.CURRENT_SCRIPT_SLOT` | `$CURRENT_SCRIPT_SLOT` | 5/101/384 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_note_played_in_one_slot_passes_the_slots_after_it` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.DISTANCE_BAR_START` | `$DISTANCE_BAR_START` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_live_runtime_vars_reflect_real_midi_transport_and_group_state` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.var.DURATION_BAR` | `$DURATION_BAR` | — | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.DURATION_EIGHTH` | `$DURATION_EIGHTH` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_EIGHTH_TRIPLET` | `$DURATION_EIGHTH_TRIPLET` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_QUARTER` | `$DURATION_QUARTER` | 3/5/38 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_QUARTER_TRIPLET` | `$DURATION_QUARTER_TRIPLET` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_SIXTEENTH` | `$DURATION_SIXTEENTH` | 1/3/3 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.DURATION_SIXTEENTH_TRIPLET` | `$DURATION_SIXTEENTH_TRIPLET` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.ENGINE_UPTIME` | `$ENGINE_UPTIME` | 10/142/1773 | L2 `crates/engine/engine/tests/ksp.rs::wait_ticks_tracks_live_bpm_changes_and_wait_zero_does_not_sleep` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.var.EVENT_ID` | `$EVENT_ID` | 10/158/4190 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.EVENT_NOTE` | `$EVENT_NOTE` | 10/158/31296 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.EVENT_VELOCITY` | `$EVENT_VELOCITY` | 10/155/3738 | L2 `crates/app/host/tests/ksp_callbacks.rs::an_ignored_note_plays_its_child_until_released` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.INST_PERFVIEW_ID` | `$INST_PERFVIEW_ID` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_vars_perfview_async_str_db3_root_panel_sqlite` (`1d56c3d76e`) |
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
| `L2` | `kontakt.ksp.var.NI_ASYNC_STR_VALUE` | `$NI_ASYNC_STR_VALUE` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_commands_math_menu_pers_watch_zones_and_runtime_flags` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.var.NI_BAR_START_POSITION` | `$NI_BAR_START_POSITION` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp5_mir_key_constants_and_dynamic_bar_start_position` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.var.NI_BPM` | `$NI_BPM` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.NI_CALLBACK_ID` | `$NI_CALLBACK_ID` | 6/102/10149 | L2 `crates/app/host/tests/ksp_callbacks.rs::stop_wait_ends_the_current_wait_or_every_wait` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_CALLBACK_TYPE` | `$NI_CALLBACK_TYPE` | 2/26/169 | L2 `crates/app/host/tests/ksp_callbacks.rs::moving_a_control_runs_ui_controls_then_its_ui_control` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_CONTROL_PAR_IDX` | `$NI_CONTROL_PAR_IDX` | 1/25/2979 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_table_click_sets_its_cell_and_names_it` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_DATE_DAY` | `$NI_DATE_DAY` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_DATE_MONTH` | `$NI_DATE_MONTH` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_DATE_YEAR` | `$NI_DATE_YEAR` | — | L2 `crates/app/host/tests/ksp_objects_and_recall.rs::the_date_and_time_variables_read_the_clock` (`688d7d8e2d`) |
| `L2` | `kontakt.ksp.var.NI_DB3_DATABASE_DIR` | `$NI_DB3_DATABASE_DIR` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_vars_perfview_async_str_db3_root_panel_sqlite` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.var.NI_MOUSE_EVENT_TYPE` | `$NI_MOUSE_EVENT_TYPE` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_dnd_items_array_and_midi_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.NI_MOUSE_OVER_CONTROL` | `$NI_MOUSE_OVER_CONTROL` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::a_file_dropped_on_a_mouse_area_reaches_its_callback` (`051eb59ecf`) |
| `L0` | `kontakt.ksp.var.NI_ROOT_PANEL` | `$NI_ROOT_PANEL` | — | DISQUALIFIED: ksp_status reports stub_noop |
| `L2` | `kontakt.ksp.var.NI_SIGNAL_TYPE` | `$NI_SIGNAL_TYPE` | 7/127/310 | L2 `crates/app/host/tests/ksp_callbacks.rs::a_listener_timer_runs_its_callback` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_SONG_POSITION` | `$NI_SONG_POSITION` | 3/50/82 | L2 `crates/app/host/tests/ksp_callbacks.rs::the_transport_starts_the_listener_and_answers_its_queries` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.NI_SQLITE_PATH` | `$NI_SQLITE_PATH` | — | L2 `crates/engine/engine/tests/ksp.rs::w4_ksp_vars_perfview_async_str_db3_root_panel_sqlite` (`1d56c3d76e`) |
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
| `L2` | `kontakt.ksp.var.PITCH_BEND` | `$PITCH_BEND` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_live_runtime_vars_reflect_real_midi_transport_and_group_state` (`1d56c3d76e`) |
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
| `L2` | `kontakt.ksp.var.GROUPS_AFFECTED` | `%GROUPS_AFFECTED` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_live_runtime_vars_reflect_real_midi_transport_and_group_state` (`1d56c3d76e`) |
| `L2` | `kontakt.ksp.var.GROUPS_SELECTED` | `%GROUPS_SELECTED` | 3/75/1229 | L2 `crates/app/host/tests/parity_l2_proofs.rs::kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars` (`4f10c20045`) |
| `L2` | `kontakt.ksp.var.KEY_DOWN` | `%KEY_DOWN` | 8/122/6991 | L2 `crates/app/host/tests/ksp_callbacks.rs::at_pedal_up_a_script_sees_the_keys_it_held_as_up` (`a5546fd367`) |
| `L2` | `kontakt.ksp.var.KEY_DOWN_OCT` | `%KEY_DOWN_OCT` | — | L2 `crates/engine/engine/tests/ksp.rs::ksp_live_runtime_vars_reflect_real_midi_transport_and_group_state` (`1d56c3d76e`) |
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

<details><summary><b>uvi.dsp.oracle</b> — 182 symbols (L0:182 · L1:0 · L2:0 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L0` | `uvi.dsp.AHD.measured` | `AHD: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ARP4023.measured` | `ARP4023: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Additive.measured` | `Additive: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.AnalogADSR.measured` | `AnalogADSR: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.AnalogChorus.measured` | `AnalogChorus: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.AnalogFlanger.measured` | `AnalogFlanger: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Arpeggiator.measured` | `Arpeggiator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.AttackDecayEnv.measured` | `AttackDecayEnv: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.AutoWah.measured` | `AutoWah: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Autopan.measured` | `Autopan: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.AuxEffect.measured` | `AuxEffect: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BassDrumOscillator.measured` | `BassDrumOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BeatRepeat.measured` | `BeatRepeat: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BigMuffTone.measured` | `BigMuffTone: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BiquadFilter.measured` | `BiquadFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BitCrusher.measured` | `BitCrusher: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Bloom.measured` | `Bloom: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BowedStringOscillatorModal.measured` | `BowedStringOscillatorModal: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BoxModeler.measured` | `BoxModeler: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BrickwallFilter.measured` | `BrickwallFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BrickwallLimiter.measured` | `BrickwallLimiter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BuchlaOscillator.measured` | `BuchlaOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.BusRouter.measured` | `BusRouter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Buzz.measured` | `Buzz: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Chorus.measured` | `Chorus: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ChorusBBD.measured` | `ChorusBBD: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.CombFilter.measured` | `CombFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.CompExp.measured` | `CompExp: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Compressor.measured` | `Compressor: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ConstantModulation.measured` | `ConstantModulation: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Convolver.measured` | `Convolver: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.CrossOverFilter.measured` | `CrossOverFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.CrossPhaser.measured` | `CrossPhaser: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DAHDSR.measured` | `DAHDSR: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DataEnvelope.measured` | `DataEnvelope: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DelayBBD.measured` | `DelayBBD: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DelayedReverb.measured` | `DelayedReverb: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DiffuseDelay.measured` | `DiffuseDelay: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DiffuseDelayNested.measured` | `DiffuseDelayNested: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Diffusion.measured` | `Diffusion: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DigitalEq.measured` | `DigitalEq: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DigitalFilter.measured` | `DigitalFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DiodeClipper.measured` | `DiodeClipper: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Dispersor.measured` | `Dispersor: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DoubleDrive.measured` | `DoubleDrive: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Drive.measured` | `Drive: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DrumOscillator.measured` | `DrumOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Drunk.measured` | `Drunk: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DualDelay.measured` | `DualDelay: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.DualDelayX.measured` | `DualDelayX: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.EffectRack.measured` | `EffectRack: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Engine.measured` | `Engine: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Ensemble.measured` | `Ensemble: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Exciter.measured` | `Exciter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FETCompressor.measured` | `FETCompressor: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FatDelay.measured` | `FatDelay: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FeedbackCompressor.measured` | `FeedbackCompressor: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FeedbackMachine.measured` | `FeedbackMachine: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FeedforwardCompressor.measured` | `FeedforwardCompressor: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FilteredReverb.measured` | `FilteredReverb: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Flanger.measured` | `Flanger: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FmExplorerOscillator.measured` | `FmExplorerOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FmOscillator.measured` | `FmOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FormantCrusher.measured` | `FormantCrusher: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FreqShifter.measured` | `FreqShifter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FxDelay.measured` | `FxDelay: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.FxFilter.measured` | `FxFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Gain.measured` | `Gain: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.GainMatrix.measured` | `GainMatrix: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.GarageFuzz.measured` | `GarageFuzz: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Gate.measured` | `Gate: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.GateReverb.measured` | `GateReverb: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.GranularOscillator.measured` | `GranularOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Granulizer.measured` | `Granulizer: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.HarmonicResonators.measured` | `HarmonicResonators: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.HarmonicResonatorsOscillator.measured` | `HarmonicResonatorsOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Harmonizer.measured` | `Harmonizer: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.HighpassFilterRL.measured` | `HighpassFilterRL: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.HyperSaw.measured` | `HyperSaw: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.IIRLFOFilter.measured` | `IIRLFOFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.InterpolationRandom.measured` | `InterpolationRandom: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.JCMAmp.measured` | `JCMAmp: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Keygroup.measured` | `Keygroup: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.LA2A.measured` | `LA2A: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.LFO.measured` | `LFO: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Layer.measured` | `Layer: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Limiter.measured` | `Limiter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.LoopLabOscillator.measured` | `LoopLabOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.LoudnessMeter.measured` | `LoudnessMeter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.LowpassGateFX.measured` | `LowpassGateFX: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MS20.measured` | `MS20: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MS20Dual.measured` | `MS20Dual: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Maximizer.measured` | `Maximizer: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MicroTuner.measured` | `MicroTuner: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MidiOut.measured` | `MidiOut: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MidiPlayer.measured` | `MidiPlayer: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MinBlepGenerator.measured` | `MinBlepGenerator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MinBlepGeneratorStack.measured` | `MinBlepGeneratorStack: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MoogFilter.measured` | `MoogFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MoogLadder.measured` | `MoogLadder: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MultiEnvelope.measured` | `MultiEnvelope: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MultiGrainOscillator.measured` | `MultiGrainOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.MultiLFO.measured` | `MultiLFO: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.NewGranularOscillator.measured` | `NewGranularOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.NoiseOscillator.measured` | `NoiseOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.OmegaOscillator.measured` | `OmegaOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.OnePole.measured` | `OnePole: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.OneWayRotarySpeaker.measured` | `OneWayRotarySpeaker: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Organ.measured` | `Organ: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ParametricEQ.measured` | `ParametricEQ: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ParametricLFO.measured` | `ParametricLFO: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Part.measured` | `Part: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.PdOscillator.measured` | `PdOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.PhaseMeter.measured` | `PhaseMeter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.PhaseVocoderOscillator.measured` | `PhaseVocoderOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Phaser.measured` | `Phaser: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Phasor.measured` | `Phasor: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.PhasorFilter.measured` | `PhasorFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.PingPongDelay.measured` | `PingPongDelay: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.PlainReverb.measured` | `PlainReverb: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.PluckOscillator.measured` | `PluckOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Program.measured` | `Program: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Pultec.measured` | `Pultec: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Redux.measured` | `Redux: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Redux2.measured` | `Redux2: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Retro.measured` | `Retro: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Rez.measured` | `Rez: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.RingModulator.measured` | `RingModulator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Robotizer.measured` | `Robotizer: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Rotary.measured` | `Rotary: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Rotary2.measured` | `Rotary2: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SKF.measured` | `SKF: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SVF.measured` | `SVF: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SampleMappingOscillator.measured` | `SampleMappingOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SamplePlayer.measured` | `SamplePlayer: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SampledReverb.measured` | `SampledReverb: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ScriptEventModulation.measured` | `ScriptEventModulation: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ScriptProcessor.measured` | `ScriptProcessor: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Shifter.measured` | `Shifter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SimpleDelay.measured` | `SimpleDelay: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SmoothOverdrive.measured` | `SmoothOverdrive: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SparkVerb.measured` | `SparkVerb: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SpectrogramAnalyzer.measured` | `SpectrogramAnalyzer: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SpectrumAnalyzer.measured` | `SpectrumAnalyzer: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.StdRandom.measured` | `StdRandom: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Steiner.measured` | `Steiner: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.StepEnvelope.measured` | `StepEnvelope: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.StereoDelay.measured` | `StereoDelay: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.StraightFuzz.measured` | `StraightFuzz: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.SuperVPScrub.measured` | `SuperVPScrub: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Synth.measured` | `Synth: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.TSDrive.measured` | `TSDrive: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.TalkBox.measured` | `TalkBox: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.TapeEcho.measured` | `TapeEcho: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.TextureOscillator.measured` | `TextureOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ThreeBandComp.measured` | `ThreeBandComp: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ThreeBandEq.measured` | `ThreeBandEq: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ThreeBandLimiter.measured` | `ThreeBandLimiter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ThreeBandShelves.measured` | `ThreeBandShelves: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Tilt.measured` | `Tilt: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.TimeAndPitchOscillator.measured` | `TimeAndPitchOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.ToneStack.measured` | `ToneStack: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.TrackDelay.measured` | `TrackDelay: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Tremolo.measured` | `Tremolo: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Tuner.measured` | `Tuner: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.TwoBandEq.measured` | `TwoBandEq: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.TwoWayRotarySpeaker.measured` | `TwoWayRotarySpeaker: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.UVIMastering.measured` | `UVIMastering: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.UviDrive.measured` | `UviDrive: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.UviFilter.measured` | `UviFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Vinyl.measured` | `Vinyl: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.VoiceModulator.measured` | `VoiceModulator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.VosimOscillator.measured` | `VosimOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.VowelFilter.measured` | `VowelFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Vowels.measured` | `Vowels: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.WahWah.measured` | `WahWah: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.WaveShaper.measured` | `WaveShaper: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.WaveTableOscillator.measured` | `WaveTableOscillator: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.WavefolderFX.measured` | `WavefolderFX: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.WhiteChorus.measured` | `WhiteChorus: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.Widener.measured` | `Widener: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |
| `L0` | `uvi.dsp.XpanderFilter.measured` | `XpanderFilter: output vs oracle` | — | DISQUALIFIED: no UVI Workstation 4.0.9 DSP audio oracle in repo |

</details>

<details><summary><b>uvi.lua.callbacks</b> — 14 symbols (L0:0 · L1:0 · L2:14 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `uvi.lua.cb.onAfterTouch` | `onAfterTouch` | 25/25/25 | L2 `crates/app/host/tests/uvi_lua_core.rs::uvi_hears_transport_pitch_bend_and_aftertouch_in_their_callbacks` (`d4b884578e`) |
| `L2` | `uvi.lua.cb.onController` | `onController` | 26/26/51 | L2 `crates/app/host/tests/ui_and_edit_tab.rs::bidirectional_uvi_lua_sync_edit_tab_updates_lua_watch_and_lua_updates_edit_tab` (`051eb59ecf`) |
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
| `L2` | `uvi.lua.class.Element.getParameter` | `Element.getParameter` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::bidirectional_uvi_lua_sync_edit_tab_updates_lua_watch_and_lua_updates_edit_tab` (`051eb59ecf`) |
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
| `L2` | `uvi.lua.class.ParameterValue.ParameterValue` | `ParameterValue.ParameterValue` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::bidirectional_uvi_lua_sync_edit_tab_updates_lua_watch_and_lua_updates_edit_tab` (`051eb59ecf`) |
| `L2` | `uvi.lua.class.ParameterValue.bind` | `ParameterValue.bind` | — | L2 `crates/app/host/tests/ui_and_edit_tab.rs::bidirectional_uvi_lua_sync_edit_tab_updates_lua_watch_and_lua_updates_edit_tab` (`051eb59ecf`) |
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

<details><summary><b>uvi.xml.elements</b> — 182 symbols (L0:21 · L1:0 · L2:161 · L3:0 · L4:0)</summary>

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
| `L0` | `uvi.xml.elem.AuxEffect` | `AuxEffect` | 26/164/1700 | DISQUALIFIED: uvi-elements.tsv coverage='mapped;mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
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
| `L0` | `uvi.xml.elem.CompExp` | `CompExp` | — | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.Compressor` | `Compressor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.ConstantModulation` | `ConstantModulation` | 26/164/539 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L0` | `uvi.xml.elem.Convolver` | `Convolver` | 25/40/376 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.CrossOverFilter` | `CrossOverFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.CrossPhaser` | `CrossPhaser` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DAHDSR` | `DAHDSR` | 1/124/992 | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang` (`0287fce2c6`) |
| `L2` | `uvi.xml.elem.DataEnvelope` | `DataEnvelope` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.DelayBBD` | `DelayBBD` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DelayedReverb` | `DelayedReverb` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DiffuseDelay` | `DiffuseDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DiffuseDelayNested` | `DiffuseDelayNested` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Diffusion` | `Diffusion` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.DigitalEq` | `DigitalEq` | 25/40/80 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.DigitalFilter` | `DigitalFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DiodeClipper` | `DiodeClipper` | 1/124/124 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Dispersor` | `Dispersor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.DoubleDrive` | `DoubleDrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.Drive` | `Drive` | 1/124/124 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.DrumOscillator` | `DrumOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Drunk` | `Drunk` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L0` | `uvi.xml.elem.DualDelay` | `DualDelay` | 1/124/124 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.DualDelayX` | `DualDelayX` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.EffectRack` | `EffectRack` | 25/40/440 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.Engine` | `Engine` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Ensemble` | `Ensemble` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Exciter` | `Exciter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FETCompressor` | `FETCompressor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FatDelay` | `FatDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FeedbackCompressor` | `FeedbackCompressor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.FeedbackMachine` | `FeedbackMachine` | 1/124/124 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.FeedforwardCompressor` | `FeedforwardCompressor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FilteredReverb` | `FilteredReverb` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Flanger` | `Flanger` | 1/124/496 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.FmExplorerOscillator` | `FmExplorerOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.FmOscillator` | `FmOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.FormantCrusher` | `FormantCrusher` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FreqShifter` | `FreqShifter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FxDelay` | `FxDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.FxFilter` | `FxFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.Gain` | `Gain` | 26/164/1112 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L0` | `uvi.xml.elem.GainMatrix` | `GainMatrix` | 25/40/6180 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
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
| `L0` | `uvi.xml.elem.LFO` | `LFO` | 26/164/235 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.Layer` | `Layer` | 26/164/616 | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L2` | `uvi.xml.elem.Limiter` | `Limiter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.LoopLabOscillator` | `LoopLabOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.LoudnessMeter` | `LoudnessMeter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.LowpassGateFX` | `LowpassGateFX` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.MS20` | `MS20` | 1/124/48112 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ms20_cutoff_and_morph_spectral_delta` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MS20Dual` | `MS20Dual` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.Maximizer` | `Maximizer` | 1/124/124 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.MicroTuner` | `MicroTuner` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MidiOut` | `MidiOut` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MidiPlayer` | `MidiPlayer` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MinBlepGenerator` | `MinBlepGenerator` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.MinBlepGeneratorStack` | `MinBlepGeneratorStack` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MoogFilter` | `MoogFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.MoogLadder` | `MoogLadder` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.MultiEnvelope` | `MultiEnvelope` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.MultiGrainOscillator` | `MultiGrainOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L0` | `uvi.xml.elem.MultiLFO` | `MultiLFO` | 1/124/124 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.NewGranularOscillator` | `NewGranularOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.NoiseOscillator` | `NoiseOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_noise_oscillator_color_and_stereo` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.OmegaOscillator` | `OmegaOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.elem.OnePole` | `OnePole` | 26/164/54430 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.OneWayRotarySpeaker` | `OneWayRotarySpeaker` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Organ` | `Organ` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.ParametricEQ` | `ParametricEQ` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.ParametricLFO` | `ParametricLFO` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Part` | `Part` | — | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L2` | `uvi.xml.elem.PdOscillator` | `PdOscillator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.elem.PhaseMeter` | `PhaseMeter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.PhaseVocoderOscillator` | `PhaseVocoderOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Phaser` | `Phaser` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.Phasor` | `Phasor` | 1/124/496 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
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
| `L0` | `uvi.xml.elem.SampledReverb` | `SampledReverb` | 26/164/364 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.ScriptEventModulation` | `ScriptEventModulation` | 26/164/1524 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_script_event_modulation_drives_live_pitch` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.ScriptProcessor` | `ScriptProcessor` | 26/164/164 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_script_event_modulation_drives_live_pitch` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Shifter` | `Shifter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SimpleDelay` | `SimpleDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SmoothOverdrive` | `SmoothOverdrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.SparkVerb` | `SparkVerb` | 1/124/248 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.SpectrogramAnalyzer` | `SpectrogramAnalyzer` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.SpectrumAnalyzer` | `SpectrumAnalyzer` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.StdRandom` | `StdRandom` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.Steiner` | `Steiner` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.StepEnvelope` | `StepEnvelope` | 1/124/248 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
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
| `L0` | `uvi.xml.elem.ThreeBandShelves` | `ThreeBandShelves` | 26/164/780 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.Tilt` | `Tilt` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.TimeAndPitchOscillator` | `TimeAndPitchOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.ToneStack` | `ToneStack` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.elem.TrackDelay` | `TrackDelay` | 25/40/160 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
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
| `L0` | `uvi.xml.elem.WaveShaper` | `WaveShaper` | 1/124/496 | DISQUALIFIED: uvi-elements.tsv coverage='mapped + ignored/unsupported' (contains ignored/unsupported parameters) |
| `L2` | `uvi.xml.elem.WaveTableOscillator` | `WaveTableOscillator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_wavetable_oscillator_wave_index_and_fm` (`4f10c20045`) |
| `L2` | `uvi.xml.elem.WavefolderFX` | `WavefolderFX` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.WhiteChorus` | `WhiteChorus` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.Widener` | `Widener` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.elem.XpanderFilter` | `XpanderFilter` | 1/124/48236 | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |

</details>

<details><summary><b>uvi.xml.params</b> — 3065 symbols (L0:1378 · L1:408 · L2:1279 · L3:0 · L4:0)</summary>

| Tier | ID | Name | Corpus (libs/patches/calls) | Proof Receipt / Disqualifier |
|---|---|---|---|---|
| `L2` | `uvi.xml.param.AHD.AttackCurve` | `AHD.AttackCurve` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ahd_amp_envelope_and_no_double_application` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AHD.AttackTime` | `AHD.AttackTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ahd_amp_envelope_and_no_double_application` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AHD.Bypass` | `AHD.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ahd_amp_envelope_and_no_double_application` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AHD.DecayCurve` | `AHD.DecayCurve` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ahd_amp_envelope_and_no_double_application` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AHD.DecayTime` | `AHD.DecayTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ahd_amp_envelope_and_no_double_application` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AHD.HoldTime` | `AHD.HoldTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ahd_amp_envelope_and_no_double_application` (`4f10c20045`) |
| `L0` | `uvi.xml.param.AHD.NoteOffRetrigger` | `AHD.NoteOffRetrigger` | — | missing |
| `L2` | `uvi.xml.param.AHD.Retrigger` | `AHD.Retrigger` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ahd_amp_envelope_and_no_double_application` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AHD.VelocityAmount` | `AHD.VelocityAmount` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ahd_amp_envelope_and_no_double_application` (`4f10c20045`) |
| `L1` | `uvi.xml.param.AHD.VelocitySens` | `AHD.VelocitySens` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.ARP4023.AltOutput` | `ARP4023.AltOutput` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ARP4023.Bypass` | `ARP4023.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ARP4023.Freq` | `ARP4023.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ARP4023.HighPassCutoff` | `ARP4023.HighPassCutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ARP4023.KeyTracking` | `ARP4023.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ARP4023.OPA_Saturation` | `ARP4023.OPA_Saturation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ARP4023.OTA_Saturation` | `ARP4023.OTA_Saturation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ARP4023.Oversampling` | `ARP4023.Oversampling` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ARP4023.Q` | `ARP4023.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ARP4023.VoltageReference` | `ARP4023.VoltageReference` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.Additive.BaseNote` | `Additive.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Additive.Beating` | `Additive.Beating` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.Bypass` | `Additive.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.Additive.CoarseTune` | `Additive.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Additive.CombDepth` | `Additive.CombDepth` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.CombFreq` | `Additive.CombFreq` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.Cutoff` | `Additive.Cutoff` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.Detune` | `Additive.Detune` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.Dissonance` | `Additive.Dissonance` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.EvenOdd` | `Additive.EvenOdd` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.FilterOrder` | `Additive.FilterOrder` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.FilterType` | `Additive.FilterType` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.Additive.FineTune` | `Additive.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Additive.FreqShift` | `Additive.FreqShift` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.Gain` | `Additive.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.HarmShift` | `Additive.HarmShift` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Additive.MaxHarmonics` | `Additive.MaxHarmonics` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.Additive.NoteTracking` | `Additive.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Additive.NumVoices` | `Additive.NumVoices` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Additive.PhaseSpread` | `Additive.PhaseSpread` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Additive.Pitch` | `Additive.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Additive.Q` | `Additive.Q` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.Additive.QuantizeDissonance` | `Additive.QuantizeDissonance` | — | missing |
| `L0` | `uvi.xml.param.Additive.RampTime` | `Additive.RampTime` | — | missing |
| `L1` | `uvi.xml.param.Additive.SafeBass` | `Additive.SafeBass` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Additive.Slope` | `Additive.Slope` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.Additive.StartPhase` | `Additive.StartPhase` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Additive.Stretch` | `Additive.Stretch` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.AnalogADSR.AttackDecayMode` | `AnalogADSR.AttackDecayMode` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AnalogADSR.AttackTime` | `AnalogADSR.AttackTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AnalogADSR.Bypass` | `AnalogADSR.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AnalogADSR.DecayTime` | `AnalogADSR.DecayTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L1` | `uvi.xml.param.AnalogADSR.DynamicRange` | `AnalogADSR.DynamicRange` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.AnalogADSR.InvertVelocity` | `AnalogADSR.InvertVelocity` | — | missing |
| `L1` | `uvi.xml.param.AnalogADSR.KeyToAttack` | `AnalogADSR.KeyToAttack` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.AnalogADSR.KeyToDecay` | `AnalogADSR.KeyToDecay` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.AnalogADSR.ManualTrigger` | `AnalogADSR.ManualTrigger` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.AnalogADSR.Punch` | `AnalogADSR.Punch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.AnalogADSR.ReleaseTime` | `AnalogADSR.ReleaseTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AnalogADSR.SustainLevel` | `AnalogADSR.SustainLevel` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L1` | `uvi.xml.param.AnalogADSR.TriggerMode` | `AnalogADSR.TriggerMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.AnalogADSR.VelToAttack` | `AnalogADSR.VelToAttack` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.AnalogADSR.VelToDecay` | `AnalogADSR.VelToDecay` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.AnalogChorus.Bypass` | `AnalogChorus.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AnalogChorus.Intensity` | `AnalogChorus.Intensity` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AnalogChorus.Speed` | `AnalogChorus.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AnalogChorus.TransientEnhancement` | `AnalogChorus.TransientEnhancement` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AnalogChorus.Width` | `AnalogChorus.Width` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AnalogFlanger.Bypass` | `AnalogFlanger.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AnalogFlanger.Intensity` | `AnalogFlanger.Intensity` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AnalogFlanger.Speed` | `AnalogFlanger.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AnalogFlanger.TransientEnhancement` | `AnalogFlanger.TransientEnhancement` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AnalogFlanger.Width` | `AnalogFlanger.Width` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Arpeggiator.ArpVelocityBlend` | `Arpeggiator.ArpVelocityBlend` | — | missing |
| `L2` | `uvi.xml.param.Arpeggiator.Bypass` | `Arpeggiator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Arpeggiator.GrooveAmount` | `Arpeggiator.GrooveAmount` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Arpeggiator.Hold` | `Arpeggiator.Hold` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Arpeggiator.Mode` | `Arpeggiator.Mode` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Arpeggiator.NumSteps` | `Arpeggiator.NumSteps` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L0` | `uvi.xml.param.Arpeggiator.NumStrike` | `Arpeggiator.NumStrike` | — | missing |
| `L2` | `uvi.xml.param.Arpeggiator.Octave` | `Arpeggiator.Octave` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Arpeggiator.OctaveMode` | `Arpeggiator.OctaveMode` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.Arpeggiator.Record` | `Arpeggiator.Record` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.RecordIndex` | `Arpeggiator.RecordIndex` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.RepeatBottomNote` | `Arpeggiator.RepeatBottomNote` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.RepeatTopNote` | `Arpeggiator.RepeatTopNote` | — | missing |
| `L2` | `uvi.xml.param.Arpeggiator.Resolution` | `Arpeggiator.Resolution` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L0` | `uvi.xml.param.Arpeggiator.Step0CC` | `Arpeggiator.Step0CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step0Level` | `Arpeggiator.Step0Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step0Offset` | `Arpeggiator.Step0Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step0Size` | `Arpeggiator.Step0Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step0State` | `Arpeggiator.Step0State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step100CC` | `Arpeggiator.Step100CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step100Level` | `Arpeggiator.Step100Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step100Offset` | `Arpeggiator.Step100Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step100Size` | `Arpeggiator.Step100Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step100State` | `Arpeggiator.Step100State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step101CC` | `Arpeggiator.Step101CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step101Level` | `Arpeggiator.Step101Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step101Offset` | `Arpeggiator.Step101Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step101Size` | `Arpeggiator.Step101Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step101State` | `Arpeggiator.Step101State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step102CC` | `Arpeggiator.Step102CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step102Level` | `Arpeggiator.Step102Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step102Offset` | `Arpeggiator.Step102Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step102Size` | `Arpeggiator.Step102Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step102State` | `Arpeggiator.Step102State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step103CC` | `Arpeggiator.Step103CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step103Level` | `Arpeggiator.Step103Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step103Offset` | `Arpeggiator.Step103Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step103Size` | `Arpeggiator.Step103Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step103State` | `Arpeggiator.Step103State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step104CC` | `Arpeggiator.Step104CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step104Level` | `Arpeggiator.Step104Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step104Offset` | `Arpeggiator.Step104Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step104Size` | `Arpeggiator.Step104Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step104State` | `Arpeggiator.Step104State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step105CC` | `Arpeggiator.Step105CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step105Level` | `Arpeggiator.Step105Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step105Offset` | `Arpeggiator.Step105Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step105Size` | `Arpeggiator.Step105Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step105State` | `Arpeggiator.Step105State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step106CC` | `Arpeggiator.Step106CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step106Level` | `Arpeggiator.Step106Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step106Offset` | `Arpeggiator.Step106Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step106Size` | `Arpeggiator.Step106Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step106State` | `Arpeggiator.Step106State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step107CC` | `Arpeggiator.Step107CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step107Level` | `Arpeggiator.Step107Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step107Offset` | `Arpeggiator.Step107Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step107Size` | `Arpeggiator.Step107Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step107State` | `Arpeggiator.Step107State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step108CC` | `Arpeggiator.Step108CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step108Level` | `Arpeggiator.Step108Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step108Offset` | `Arpeggiator.Step108Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step108Size` | `Arpeggiator.Step108Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step108State` | `Arpeggiator.Step108State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step109CC` | `Arpeggiator.Step109CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step109Level` | `Arpeggiator.Step109Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step109Offset` | `Arpeggiator.Step109Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step109Size` | `Arpeggiator.Step109Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step109State` | `Arpeggiator.Step109State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step10CC` | `Arpeggiator.Step10CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step10Level` | `Arpeggiator.Step10Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step10Offset` | `Arpeggiator.Step10Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step10Size` | `Arpeggiator.Step10Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step10State` | `Arpeggiator.Step10State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step110CC` | `Arpeggiator.Step110CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step110Level` | `Arpeggiator.Step110Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step110Offset` | `Arpeggiator.Step110Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step110Size` | `Arpeggiator.Step110Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step110State` | `Arpeggiator.Step110State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step111CC` | `Arpeggiator.Step111CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step111Level` | `Arpeggiator.Step111Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step111Offset` | `Arpeggiator.Step111Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step111Size` | `Arpeggiator.Step111Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step111State` | `Arpeggiator.Step111State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step112CC` | `Arpeggiator.Step112CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step112Level` | `Arpeggiator.Step112Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step112Offset` | `Arpeggiator.Step112Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step112Size` | `Arpeggiator.Step112Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step112State` | `Arpeggiator.Step112State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step113CC` | `Arpeggiator.Step113CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step113Level` | `Arpeggiator.Step113Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step113Offset` | `Arpeggiator.Step113Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step113Size` | `Arpeggiator.Step113Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step113State` | `Arpeggiator.Step113State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step114CC` | `Arpeggiator.Step114CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step114Level` | `Arpeggiator.Step114Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step114Offset` | `Arpeggiator.Step114Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step114Size` | `Arpeggiator.Step114Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step114State` | `Arpeggiator.Step114State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step115CC` | `Arpeggiator.Step115CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step115Level` | `Arpeggiator.Step115Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step115Offset` | `Arpeggiator.Step115Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step115Size` | `Arpeggiator.Step115Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step115State` | `Arpeggiator.Step115State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step116CC` | `Arpeggiator.Step116CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step116Level` | `Arpeggiator.Step116Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step116Offset` | `Arpeggiator.Step116Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step116Size` | `Arpeggiator.Step116Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step116State` | `Arpeggiator.Step116State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step117CC` | `Arpeggiator.Step117CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step117Level` | `Arpeggiator.Step117Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step117Offset` | `Arpeggiator.Step117Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step117Size` | `Arpeggiator.Step117Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step117State` | `Arpeggiator.Step117State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step118CC` | `Arpeggiator.Step118CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step118Level` | `Arpeggiator.Step118Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step118Offset` | `Arpeggiator.Step118Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step118Size` | `Arpeggiator.Step118Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step118State` | `Arpeggiator.Step118State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step119CC` | `Arpeggiator.Step119CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step119Level` | `Arpeggiator.Step119Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step119Offset` | `Arpeggiator.Step119Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step119Size` | `Arpeggiator.Step119Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step119State` | `Arpeggiator.Step119State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step11CC` | `Arpeggiator.Step11CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step11Level` | `Arpeggiator.Step11Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step11Offset` | `Arpeggiator.Step11Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step11Size` | `Arpeggiator.Step11Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step11State` | `Arpeggiator.Step11State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step120CC` | `Arpeggiator.Step120CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step120Level` | `Arpeggiator.Step120Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step120Offset` | `Arpeggiator.Step120Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step120Size` | `Arpeggiator.Step120Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step120State` | `Arpeggiator.Step120State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step121CC` | `Arpeggiator.Step121CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step121Level` | `Arpeggiator.Step121Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step121Offset` | `Arpeggiator.Step121Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step121Size` | `Arpeggiator.Step121Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step121State` | `Arpeggiator.Step121State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step122CC` | `Arpeggiator.Step122CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step122Level` | `Arpeggiator.Step122Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step122Offset` | `Arpeggiator.Step122Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step122Size` | `Arpeggiator.Step122Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step122State` | `Arpeggiator.Step122State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step123CC` | `Arpeggiator.Step123CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step123Level` | `Arpeggiator.Step123Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step123Offset` | `Arpeggiator.Step123Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step123Size` | `Arpeggiator.Step123Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step123State` | `Arpeggiator.Step123State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step124CC` | `Arpeggiator.Step124CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step124Level` | `Arpeggiator.Step124Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step124Offset` | `Arpeggiator.Step124Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step124Size` | `Arpeggiator.Step124Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step124State` | `Arpeggiator.Step124State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step125CC` | `Arpeggiator.Step125CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step125Level` | `Arpeggiator.Step125Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step125Offset` | `Arpeggiator.Step125Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step125Size` | `Arpeggiator.Step125Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step125State` | `Arpeggiator.Step125State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step126CC` | `Arpeggiator.Step126CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step126Level` | `Arpeggiator.Step126Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step126Offset` | `Arpeggiator.Step126Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step126Size` | `Arpeggiator.Step126Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step126State` | `Arpeggiator.Step126State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step127CC` | `Arpeggiator.Step127CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step127Level` | `Arpeggiator.Step127Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step127Offset` | `Arpeggiator.Step127Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step127Size` | `Arpeggiator.Step127Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step127State` | `Arpeggiator.Step127State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step12CC` | `Arpeggiator.Step12CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step12Level` | `Arpeggiator.Step12Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step12Offset` | `Arpeggiator.Step12Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step12Size` | `Arpeggiator.Step12Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step12State` | `Arpeggiator.Step12State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step13CC` | `Arpeggiator.Step13CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step13Level` | `Arpeggiator.Step13Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step13Offset` | `Arpeggiator.Step13Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step13Size` | `Arpeggiator.Step13Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step13State` | `Arpeggiator.Step13State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step14CC` | `Arpeggiator.Step14CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step14Level` | `Arpeggiator.Step14Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step14Offset` | `Arpeggiator.Step14Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step14Size` | `Arpeggiator.Step14Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step14State` | `Arpeggiator.Step14State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step15CC` | `Arpeggiator.Step15CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step15Level` | `Arpeggiator.Step15Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step15Offset` | `Arpeggiator.Step15Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step15Size` | `Arpeggiator.Step15Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step15State` | `Arpeggiator.Step15State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step16CC` | `Arpeggiator.Step16CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step16Level` | `Arpeggiator.Step16Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step16Offset` | `Arpeggiator.Step16Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step16Size` | `Arpeggiator.Step16Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step16State` | `Arpeggiator.Step16State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step17CC` | `Arpeggiator.Step17CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step17Level` | `Arpeggiator.Step17Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step17Offset` | `Arpeggiator.Step17Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step17Size` | `Arpeggiator.Step17Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step17State` | `Arpeggiator.Step17State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step18CC` | `Arpeggiator.Step18CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step18Level` | `Arpeggiator.Step18Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step18Offset` | `Arpeggiator.Step18Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step18Size` | `Arpeggiator.Step18Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step18State` | `Arpeggiator.Step18State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step19CC` | `Arpeggiator.Step19CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step19Level` | `Arpeggiator.Step19Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step19Offset` | `Arpeggiator.Step19Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step19Size` | `Arpeggiator.Step19Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step19State` | `Arpeggiator.Step19State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step1CC` | `Arpeggiator.Step1CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step1Level` | `Arpeggiator.Step1Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step1Offset` | `Arpeggiator.Step1Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step1Size` | `Arpeggiator.Step1Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step1State` | `Arpeggiator.Step1State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step20CC` | `Arpeggiator.Step20CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step20Level` | `Arpeggiator.Step20Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step20Offset` | `Arpeggiator.Step20Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step20Size` | `Arpeggiator.Step20Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step20State` | `Arpeggiator.Step20State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step21CC` | `Arpeggiator.Step21CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step21Level` | `Arpeggiator.Step21Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step21Offset` | `Arpeggiator.Step21Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step21Size` | `Arpeggiator.Step21Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step21State` | `Arpeggiator.Step21State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step22CC` | `Arpeggiator.Step22CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step22Level` | `Arpeggiator.Step22Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step22Offset` | `Arpeggiator.Step22Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step22Size` | `Arpeggiator.Step22Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step22State` | `Arpeggiator.Step22State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step23CC` | `Arpeggiator.Step23CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step23Level` | `Arpeggiator.Step23Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step23Offset` | `Arpeggiator.Step23Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step23Size` | `Arpeggiator.Step23Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step23State` | `Arpeggiator.Step23State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step24CC` | `Arpeggiator.Step24CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step24Level` | `Arpeggiator.Step24Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step24Offset` | `Arpeggiator.Step24Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step24Size` | `Arpeggiator.Step24Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step24State` | `Arpeggiator.Step24State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step25CC` | `Arpeggiator.Step25CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step25Level` | `Arpeggiator.Step25Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step25Offset` | `Arpeggiator.Step25Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step25Size` | `Arpeggiator.Step25Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step25State` | `Arpeggiator.Step25State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step26CC` | `Arpeggiator.Step26CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step26Level` | `Arpeggiator.Step26Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step26Offset` | `Arpeggiator.Step26Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step26Size` | `Arpeggiator.Step26Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step26State` | `Arpeggiator.Step26State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step27CC` | `Arpeggiator.Step27CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step27Level` | `Arpeggiator.Step27Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step27Offset` | `Arpeggiator.Step27Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step27Size` | `Arpeggiator.Step27Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step27State` | `Arpeggiator.Step27State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step28CC` | `Arpeggiator.Step28CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step28Level` | `Arpeggiator.Step28Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step28Offset` | `Arpeggiator.Step28Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step28Size` | `Arpeggiator.Step28Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step28State` | `Arpeggiator.Step28State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step29CC` | `Arpeggiator.Step29CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step29Level` | `Arpeggiator.Step29Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step29Offset` | `Arpeggiator.Step29Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step29Size` | `Arpeggiator.Step29Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step29State` | `Arpeggiator.Step29State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step2CC` | `Arpeggiator.Step2CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step2Level` | `Arpeggiator.Step2Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step2Offset` | `Arpeggiator.Step2Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step2Size` | `Arpeggiator.Step2Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step2State` | `Arpeggiator.Step2State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step30CC` | `Arpeggiator.Step30CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step30Level` | `Arpeggiator.Step30Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step30Offset` | `Arpeggiator.Step30Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step30Size` | `Arpeggiator.Step30Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step30State` | `Arpeggiator.Step30State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step31CC` | `Arpeggiator.Step31CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step31Level` | `Arpeggiator.Step31Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step31Offset` | `Arpeggiator.Step31Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step31Size` | `Arpeggiator.Step31Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step31State` | `Arpeggiator.Step31State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step32CC` | `Arpeggiator.Step32CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step32Level` | `Arpeggiator.Step32Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step32Offset` | `Arpeggiator.Step32Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step32Size` | `Arpeggiator.Step32Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step32State` | `Arpeggiator.Step32State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step33CC` | `Arpeggiator.Step33CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step33Level` | `Arpeggiator.Step33Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step33Offset` | `Arpeggiator.Step33Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step33Size` | `Arpeggiator.Step33Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step33State` | `Arpeggiator.Step33State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step34CC` | `Arpeggiator.Step34CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step34Level` | `Arpeggiator.Step34Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step34Offset` | `Arpeggiator.Step34Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step34Size` | `Arpeggiator.Step34Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step34State` | `Arpeggiator.Step34State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step35CC` | `Arpeggiator.Step35CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step35Level` | `Arpeggiator.Step35Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step35Offset` | `Arpeggiator.Step35Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step35Size` | `Arpeggiator.Step35Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step35State` | `Arpeggiator.Step35State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step36CC` | `Arpeggiator.Step36CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step36Level` | `Arpeggiator.Step36Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step36Offset` | `Arpeggiator.Step36Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step36Size` | `Arpeggiator.Step36Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step36State` | `Arpeggiator.Step36State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step37CC` | `Arpeggiator.Step37CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step37Level` | `Arpeggiator.Step37Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step37Offset` | `Arpeggiator.Step37Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step37Size` | `Arpeggiator.Step37Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step37State` | `Arpeggiator.Step37State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step38CC` | `Arpeggiator.Step38CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step38Level` | `Arpeggiator.Step38Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step38Offset` | `Arpeggiator.Step38Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step38Size` | `Arpeggiator.Step38Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step38State` | `Arpeggiator.Step38State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step39CC` | `Arpeggiator.Step39CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step39Level` | `Arpeggiator.Step39Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step39Offset` | `Arpeggiator.Step39Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step39Size` | `Arpeggiator.Step39Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step39State` | `Arpeggiator.Step39State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step3CC` | `Arpeggiator.Step3CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step3Level` | `Arpeggiator.Step3Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step3Offset` | `Arpeggiator.Step3Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step3Size` | `Arpeggiator.Step3Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step3State` | `Arpeggiator.Step3State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step40CC` | `Arpeggiator.Step40CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step40Level` | `Arpeggiator.Step40Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step40Offset` | `Arpeggiator.Step40Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step40Size` | `Arpeggiator.Step40Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step40State` | `Arpeggiator.Step40State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step41CC` | `Arpeggiator.Step41CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step41Level` | `Arpeggiator.Step41Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step41Offset` | `Arpeggiator.Step41Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step41Size` | `Arpeggiator.Step41Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step41State` | `Arpeggiator.Step41State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step42CC` | `Arpeggiator.Step42CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step42Level` | `Arpeggiator.Step42Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step42Offset` | `Arpeggiator.Step42Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step42Size` | `Arpeggiator.Step42Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step42State` | `Arpeggiator.Step42State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step43CC` | `Arpeggiator.Step43CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step43Level` | `Arpeggiator.Step43Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step43Offset` | `Arpeggiator.Step43Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step43Size` | `Arpeggiator.Step43Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step43State` | `Arpeggiator.Step43State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step44CC` | `Arpeggiator.Step44CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step44Level` | `Arpeggiator.Step44Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step44Offset` | `Arpeggiator.Step44Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step44Size` | `Arpeggiator.Step44Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step44State` | `Arpeggiator.Step44State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step45CC` | `Arpeggiator.Step45CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step45Level` | `Arpeggiator.Step45Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step45Offset` | `Arpeggiator.Step45Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step45Size` | `Arpeggiator.Step45Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step45State` | `Arpeggiator.Step45State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step46CC` | `Arpeggiator.Step46CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step46Level` | `Arpeggiator.Step46Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step46Offset` | `Arpeggiator.Step46Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step46Size` | `Arpeggiator.Step46Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step46State` | `Arpeggiator.Step46State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step47CC` | `Arpeggiator.Step47CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step47Level` | `Arpeggiator.Step47Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step47Offset` | `Arpeggiator.Step47Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step47Size` | `Arpeggiator.Step47Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step47State` | `Arpeggiator.Step47State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step48CC` | `Arpeggiator.Step48CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step48Level` | `Arpeggiator.Step48Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step48Offset` | `Arpeggiator.Step48Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step48Size` | `Arpeggiator.Step48Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step48State` | `Arpeggiator.Step48State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step49CC` | `Arpeggiator.Step49CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step49Level` | `Arpeggiator.Step49Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step49Offset` | `Arpeggiator.Step49Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step49Size` | `Arpeggiator.Step49Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step49State` | `Arpeggiator.Step49State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step4CC` | `Arpeggiator.Step4CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step4Level` | `Arpeggiator.Step4Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step4Offset` | `Arpeggiator.Step4Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step4Size` | `Arpeggiator.Step4Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step4State` | `Arpeggiator.Step4State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step50CC` | `Arpeggiator.Step50CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step50Level` | `Arpeggiator.Step50Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step50Offset` | `Arpeggiator.Step50Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step50Size` | `Arpeggiator.Step50Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step50State` | `Arpeggiator.Step50State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step51CC` | `Arpeggiator.Step51CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step51Level` | `Arpeggiator.Step51Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step51Offset` | `Arpeggiator.Step51Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step51Size` | `Arpeggiator.Step51Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step51State` | `Arpeggiator.Step51State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step52CC` | `Arpeggiator.Step52CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step52Level` | `Arpeggiator.Step52Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step52Offset` | `Arpeggiator.Step52Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step52Size` | `Arpeggiator.Step52Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step52State` | `Arpeggiator.Step52State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step53CC` | `Arpeggiator.Step53CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step53Level` | `Arpeggiator.Step53Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step53Offset` | `Arpeggiator.Step53Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step53Size` | `Arpeggiator.Step53Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step53State` | `Arpeggiator.Step53State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step54CC` | `Arpeggiator.Step54CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step54Level` | `Arpeggiator.Step54Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step54Offset` | `Arpeggiator.Step54Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step54Size` | `Arpeggiator.Step54Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step54State` | `Arpeggiator.Step54State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step55CC` | `Arpeggiator.Step55CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step55Level` | `Arpeggiator.Step55Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step55Offset` | `Arpeggiator.Step55Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step55Size` | `Arpeggiator.Step55Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step55State` | `Arpeggiator.Step55State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step56CC` | `Arpeggiator.Step56CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step56Level` | `Arpeggiator.Step56Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step56Offset` | `Arpeggiator.Step56Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step56Size` | `Arpeggiator.Step56Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step56State` | `Arpeggiator.Step56State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step57CC` | `Arpeggiator.Step57CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step57Level` | `Arpeggiator.Step57Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step57Offset` | `Arpeggiator.Step57Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step57Size` | `Arpeggiator.Step57Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step57State` | `Arpeggiator.Step57State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step58CC` | `Arpeggiator.Step58CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step58Level` | `Arpeggiator.Step58Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step58Offset` | `Arpeggiator.Step58Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step58Size` | `Arpeggiator.Step58Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step58State` | `Arpeggiator.Step58State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step59CC` | `Arpeggiator.Step59CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step59Level` | `Arpeggiator.Step59Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step59Offset` | `Arpeggiator.Step59Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step59Size` | `Arpeggiator.Step59Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step59State` | `Arpeggiator.Step59State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step5CC` | `Arpeggiator.Step5CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step5Level` | `Arpeggiator.Step5Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step5Offset` | `Arpeggiator.Step5Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step5Size` | `Arpeggiator.Step5Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step5State` | `Arpeggiator.Step5State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step60CC` | `Arpeggiator.Step60CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step60Level` | `Arpeggiator.Step60Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step60Offset` | `Arpeggiator.Step60Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step60Size` | `Arpeggiator.Step60Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step60State` | `Arpeggiator.Step60State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step61CC` | `Arpeggiator.Step61CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step61Level` | `Arpeggiator.Step61Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step61Offset` | `Arpeggiator.Step61Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step61Size` | `Arpeggiator.Step61Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step61State` | `Arpeggiator.Step61State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step62CC` | `Arpeggiator.Step62CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step62Level` | `Arpeggiator.Step62Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step62Offset` | `Arpeggiator.Step62Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step62Size` | `Arpeggiator.Step62Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step62State` | `Arpeggiator.Step62State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step63CC` | `Arpeggiator.Step63CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step63Level` | `Arpeggiator.Step63Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step63Offset` | `Arpeggiator.Step63Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step63Size` | `Arpeggiator.Step63Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step63State` | `Arpeggiator.Step63State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step64CC` | `Arpeggiator.Step64CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step64Level` | `Arpeggiator.Step64Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step64Offset` | `Arpeggiator.Step64Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step64Size` | `Arpeggiator.Step64Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step64State` | `Arpeggiator.Step64State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step65CC` | `Arpeggiator.Step65CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step65Level` | `Arpeggiator.Step65Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step65Offset` | `Arpeggiator.Step65Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step65Size` | `Arpeggiator.Step65Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step65State` | `Arpeggiator.Step65State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step66CC` | `Arpeggiator.Step66CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step66Level` | `Arpeggiator.Step66Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step66Offset` | `Arpeggiator.Step66Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step66Size` | `Arpeggiator.Step66Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step66State` | `Arpeggiator.Step66State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step67CC` | `Arpeggiator.Step67CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step67Level` | `Arpeggiator.Step67Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step67Offset` | `Arpeggiator.Step67Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step67Size` | `Arpeggiator.Step67Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step67State` | `Arpeggiator.Step67State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step68CC` | `Arpeggiator.Step68CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step68Level` | `Arpeggiator.Step68Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step68Offset` | `Arpeggiator.Step68Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step68Size` | `Arpeggiator.Step68Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step68State` | `Arpeggiator.Step68State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step69CC` | `Arpeggiator.Step69CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step69Level` | `Arpeggiator.Step69Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step69Offset` | `Arpeggiator.Step69Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step69Size` | `Arpeggiator.Step69Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step69State` | `Arpeggiator.Step69State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step6CC` | `Arpeggiator.Step6CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step6Level` | `Arpeggiator.Step6Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step6Offset` | `Arpeggiator.Step6Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step6Size` | `Arpeggiator.Step6Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step6State` | `Arpeggiator.Step6State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step70CC` | `Arpeggiator.Step70CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step70Level` | `Arpeggiator.Step70Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step70Offset` | `Arpeggiator.Step70Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step70Size` | `Arpeggiator.Step70Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step70State` | `Arpeggiator.Step70State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step71CC` | `Arpeggiator.Step71CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step71Level` | `Arpeggiator.Step71Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step71Offset` | `Arpeggiator.Step71Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step71Size` | `Arpeggiator.Step71Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step71State` | `Arpeggiator.Step71State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step72CC` | `Arpeggiator.Step72CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step72Level` | `Arpeggiator.Step72Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step72Offset` | `Arpeggiator.Step72Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step72Size` | `Arpeggiator.Step72Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step72State` | `Arpeggiator.Step72State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step73CC` | `Arpeggiator.Step73CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step73Level` | `Arpeggiator.Step73Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step73Offset` | `Arpeggiator.Step73Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step73Size` | `Arpeggiator.Step73Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step73State` | `Arpeggiator.Step73State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step74CC` | `Arpeggiator.Step74CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step74Level` | `Arpeggiator.Step74Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step74Offset` | `Arpeggiator.Step74Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step74Size` | `Arpeggiator.Step74Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step74State` | `Arpeggiator.Step74State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step75CC` | `Arpeggiator.Step75CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step75Level` | `Arpeggiator.Step75Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step75Offset` | `Arpeggiator.Step75Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step75Size` | `Arpeggiator.Step75Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step75State` | `Arpeggiator.Step75State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step76CC` | `Arpeggiator.Step76CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step76Level` | `Arpeggiator.Step76Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step76Offset` | `Arpeggiator.Step76Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step76Size` | `Arpeggiator.Step76Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step76State` | `Arpeggiator.Step76State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step77CC` | `Arpeggiator.Step77CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step77Level` | `Arpeggiator.Step77Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step77Offset` | `Arpeggiator.Step77Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step77Size` | `Arpeggiator.Step77Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step77State` | `Arpeggiator.Step77State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step78CC` | `Arpeggiator.Step78CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step78Level` | `Arpeggiator.Step78Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step78Offset` | `Arpeggiator.Step78Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step78Size` | `Arpeggiator.Step78Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step78State` | `Arpeggiator.Step78State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step79CC` | `Arpeggiator.Step79CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step79Level` | `Arpeggiator.Step79Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step79Offset` | `Arpeggiator.Step79Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step79Size` | `Arpeggiator.Step79Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step79State` | `Arpeggiator.Step79State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step7CC` | `Arpeggiator.Step7CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step7Level` | `Arpeggiator.Step7Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step7Offset` | `Arpeggiator.Step7Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step7Size` | `Arpeggiator.Step7Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step7State` | `Arpeggiator.Step7State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step80CC` | `Arpeggiator.Step80CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step80Level` | `Arpeggiator.Step80Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step80Offset` | `Arpeggiator.Step80Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step80Size` | `Arpeggiator.Step80Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step80State` | `Arpeggiator.Step80State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step81CC` | `Arpeggiator.Step81CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step81Level` | `Arpeggiator.Step81Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step81Offset` | `Arpeggiator.Step81Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step81Size` | `Arpeggiator.Step81Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step81State` | `Arpeggiator.Step81State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step82CC` | `Arpeggiator.Step82CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step82Level` | `Arpeggiator.Step82Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step82Offset` | `Arpeggiator.Step82Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step82Size` | `Arpeggiator.Step82Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step82State` | `Arpeggiator.Step82State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step83CC` | `Arpeggiator.Step83CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step83Level` | `Arpeggiator.Step83Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step83Offset` | `Arpeggiator.Step83Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step83Size` | `Arpeggiator.Step83Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step83State` | `Arpeggiator.Step83State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step84CC` | `Arpeggiator.Step84CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step84Level` | `Arpeggiator.Step84Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step84Offset` | `Arpeggiator.Step84Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step84Size` | `Arpeggiator.Step84Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step84State` | `Arpeggiator.Step84State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step85CC` | `Arpeggiator.Step85CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step85Level` | `Arpeggiator.Step85Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step85Offset` | `Arpeggiator.Step85Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step85Size` | `Arpeggiator.Step85Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step85State` | `Arpeggiator.Step85State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step86CC` | `Arpeggiator.Step86CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step86Level` | `Arpeggiator.Step86Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step86Offset` | `Arpeggiator.Step86Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step86Size` | `Arpeggiator.Step86Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step86State` | `Arpeggiator.Step86State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step87CC` | `Arpeggiator.Step87CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step87Level` | `Arpeggiator.Step87Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step87Offset` | `Arpeggiator.Step87Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step87Size` | `Arpeggiator.Step87Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step87State` | `Arpeggiator.Step87State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step88CC` | `Arpeggiator.Step88CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step88Level` | `Arpeggiator.Step88Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step88Offset` | `Arpeggiator.Step88Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step88Size` | `Arpeggiator.Step88Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step88State` | `Arpeggiator.Step88State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step89CC` | `Arpeggiator.Step89CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step89Level` | `Arpeggiator.Step89Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step89Offset` | `Arpeggiator.Step89Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step89Size` | `Arpeggiator.Step89Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step89State` | `Arpeggiator.Step89State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step8CC` | `Arpeggiator.Step8CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step8Level` | `Arpeggiator.Step8Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step8Offset` | `Arpeggiator.Step8Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step8Size` | `Arpeggiator.Step8Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step8State` | `Arpeggiator.Step8State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step90CC` | `Arpeggiator.Step90CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step90Level` | `Arpeggiator.Step90Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step90Offset` | `Arpeggiator.Step90Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step90Size` | `Arpeggiator.Step90Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step90State` | `Arpeggiator.Step90State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step91CC` | `Arpeggiator.Step91CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step91Level` | `Arpeggiator.Step91Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step91Offset` | `Arpeggiator.Step91Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step91Size` | `Arpeggiator.Step91Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step91State` | `Arpeggiator.Step91State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step92CC` | `Arpeggiator.Step92CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step92Level` | `Arpeggiator.Step92Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step92Offset` | `Arpeggiator.Step92Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step92Size` | `Arpeggiator.Step92Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step92State` | `Arpeggiator.Step92State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step93CC` | `Arpeggiator.Step93CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step93Level` | `Arpeggiator.Step93Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step93Offset` | `Arpeggiator.Step93Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step93Size` | `Arpeggiator.Step93Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step93State` | `Arpeggiator.Step93State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step94CC` | `Arpeggiator.Step94CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step94Level` | `Arpeggiator.Step94Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step94Offset` | `Arpeggiator.Step94Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step94Size` | `Arpeggiator.Step94Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step94State` | `Arpeggiator.Step94State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step95CC` | `Arpeggiator.Step95CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step95Level` | `Arpeggiator.Step95Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step95Offset` | `Arpeggiator.Step95Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step95Size` | `Arpeggiator.Step95Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step95State` | `Arpeggiator.Step95State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step96CC` | `Arpeggiator.Step96CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step96Level` | `Arpeggiator.Step96Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step96Offset` | `Arpeggiator.Step96Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step96Size` | `Arpeggiator.Step96Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step96State` | `Arpeggiator.Step96State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step97CC` | `Arpeggiator.Step97CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step97Level` | `Arpeggiator.Step97Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step97Offset` | `Arpeggiator.Step97Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step97Size` | `Arpeggiator.Step97Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step97State` | `Arpeggiator.Step97State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step98CC` | `Arpeggiator.Step98CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step98Level` | `Arpeggiator.Step98Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step98Offset` | `Arpeggiator.Step98Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step98Size` | `Arpeggiator.Step98Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step98State` | `Arpeggiator.Step98State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step99CC` | `Arpeggiator.Step99CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step99Level` | `Arpeggiator.Step99Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step99Offset` | `Arpeggiator.Step99Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step99Size` | `Arpeggiator.Step99Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step99State` | `Arpeggiator.Step99State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step9CC` | `Arpeggiator.Step9CC` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step9Level` | `Arpeggiator.Step9Level` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step9Offset` | `Arpeggiator.Step9Offset` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step9Size` | `Arpeggiator.Step9Size` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.Step9State` | `Arpeggiator.Step9State` | — | missing |
| `L0` | `uvi.xml.param.Arpeggiator.StepCCId` | `Arpeggiator.StepCCId` | — | missing |
| `L2` | `uvi.xml.param.Arpeggiator.StepLength` | `Arpeggiator.StepLength` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Arpeggiator.TriggerMode` | `Arpeggiator.TriggerMode` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.AttackDecayEnv.Attack` | `AttackDecayEnv.Attack` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AttackDecayEnv.Bypass` | `AttackDecayEnv.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AttackDecayEnv.DecayTime` | `AttackDecayEnv.DecayTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AutoWah.Bypass` | `AutoWah.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AutoWah.Drive` | `AutoWah.Drive` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AutoWah.Gain` | `AutoWah.Gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AutoWah.Q` | `AutoWah.Q` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AutoWah.Sensitivity` | `AutoWah.Sensitivity` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Autopan.Bypass` | `Autopan.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Autopan.Depth` | `Autopan.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Autopan.Mode` | `Autopan.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Autopan.Speed` | `Autopan.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Autopan.SyncToHost` | `Autopan.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.AuxEffect.Bypass` | `AuxEffect.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AuxEffect.Gain` | `AuxEffect.Gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AuxEffect.Pan` | `AuxEffect.Pan` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.AuxEffect.PreInsert` | `AuxEffect.PreInsert` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.BassDrumOscillator.BaseNote` | `BassDrumOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.BassDrumOscillator.Bypass` | `BassDrumOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L1` | `uvi.xml.param.BassDrumOscillator.CoarseTune` | `BassDrumOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BassDrumOscillator.Decay` | `BassDrumOscillator.Decay` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L1` | `uvi.xml.param.BassDrumOscillator.FineTune` | `BassDrumOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BassDrumOscillator.Gain` | `BassDrumOscillator.Gain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BassDrumOscillator.Legato` | `BassDrumOscillator.Legato` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BassDrumOscillator.Mode` | `BassDrumOscillator.Mode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BassDrumOscillator.NoteTracking` | `BassDrumOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BassDrumOscillator.Pitch` | `BassDrumOscillator.Pitch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.BassDrumOscillator.Play` | `BassDrumOscillator.Play` | — | missing |
| `L2` | `uvi.xml.param.BassDrumOscillator.Tone` | `BassDrumOscillator.Tone` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.BeatRepeat.Active` | `BeatRepeat.Active` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BeatRepeat.Bypass` | `BeatRepeat.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BeatRepeat.FadeTime` | `BeatRepeat.FadeTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BeatRepeat.Mix` | `BeatRepeat.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BeatRepeat.SyncToHost` | `BeatRepeat.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BeatRepeat.Time` | `BeatRepeat.Time` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BigMuffTone.Bypass` | `BigMuffTone.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BigMuffTone.Gain` | `BigMuffTone.Gain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BigMuffTone.Tone` | `BigMuffTone.Tone` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BiquadFilter.Bypass` | `BiquadFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BiquadFilter.Freq` | `BiquadFilter.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BiquadFilter.KeyTracking` | `BiquadFilter.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BiquadFilter.Mode` | `BiquadFilter.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BiquadFilter.Q` | `BiquadFilter.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BitCrusher.BitSize` | `BitCrusher.BitSize` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BitCrusher.Bypass` | `BitCrusher.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BitCrusher.Cutoff` | `BitCrusher.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BitCrusher.Drive` | `BitCrusher.Drive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BitCrusher.EffectiveSampleRate` | `BitCrusher.EffectiveSampleRate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BitCrusher.Mix` | `BitCrusher.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.Bypass` | `Bloom.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.DecayHigh` | `Bloom.DecayHigh` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.DecayLow` | `Bloom.DecayLow` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.DecayTime` | `Bloom.DecayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.Diffusion` | `Bloom.Diffusion` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.Freeze` | `Bloom.Freeze` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.FreqHigh` | `Bloom.FreqHigh` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.FreqLow` | `Bloom.FreqLow` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.Mix` | `Bloom.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.ModDepth` | `Bloom.ModDepth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.ModRate` | `Bloom.ModRate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.PreDelay` | `Bloom.PreDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.ReverbGain` | `Bloom.ReverbGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.Rise` | `Bloom.Rise` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.Rolloff` | `Bloom.Rolloff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.RoomSize` | `Bloom.RoomSize` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.Shape` | `Bloom.Shape` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.StructuralMode` | `Bloom.StructuralMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.SyncToHost` | `Bloom.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.TapAmount` | `Bloom.TapAmount` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.TapoutMode` | `Bloom.TapoutMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Bloom.Width` | `Bloom.Width` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.Absorbtion` | `BowedStringOscillatorModal.Absorbtion` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.AirAbsorbtion` | `BowedStringOscillatorModal.AirAbsorbtion` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BowedStringOscillatorModal.BaseNote` | `BowedStringOscillatorModal.BaseNote` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.BouncingDamp` | `BowedStringOscillatorModal.BouncingDamp` | — | missing |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.BowForce` | `BowedStringOscillatorModal.BowForce` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.BowPosition` | `BowedStringOscillatorModal.BowPosition` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.BowVelocity` | `BowedStringOscillatorModal.BowVelocity` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.BowVolume` | `BowedStringOscillatorModal.BowVolume` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.BridgeVolume` | `BowedStringOscillatorModal.BridgeVolume` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.Bypass` | `BowedStringOscillatorModal.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BowedStringOscillatorModal.CoarseTune` | `BowedStringOscillatorModal.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.Decay` | `BowedStringOscillatorModal.Decay` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.DynamicFriction` | `BowedStringOscillatorModal.DynamicFriction` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BowedStringOscillatorModal.FineTune` | `BowedStringOscillatorModal.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.Gain` | `BowedStringOscillatorModal.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.Hysteresis` | `BowedStringOscillatorModal.Hysteresis` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.Inharmonicity` | `BowedStringOscillatorModal.Inharmonicity` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BowedStringOscillatorModal.Instrument` | `BowedStringOscillatorModal.Instrument` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.ManualBowPosition` | `BowedStringOscillatorModal.ManualBowPosition` | — | missing |
| `L1` | `uvi.xml.param.BowedStringOscillatorModal.NoteTracking` | `BowedStringOscillatorModal.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BowedStringOscillatorModal.Pitch` | `BowedStringOscillatorModal.Pitch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.PlayingMode` | `BowedStringOscillatorModal.PlayingMode` | — | missing |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.StringNumber` | `BowedStringOscillatorModal.StringNumber` | — | missing |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.StrokeAttackSlope` | `BowedStringOscillatorModal.StrokeAttackSlope` | — | missing |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.StrokeDuration` | `BowedStringOscillatorModal.StrokeDuration` | — | missing |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.StrokeFreq` | `BowedStringOscillatorModal.StrokeFreq` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.StrokePhaseOffset` | `BowedStringOscillatorModal.StrokePhaseOffset` | — | missing |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.StrokePulseWidth` | `BowedStringOscillatorModal.StrokePulseWidth` | — | missing |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.StrokeReleaseSlope` | `BowedStringOscillatorModal.StrokeReleaseSlope` | — | missing |
| `L1` | `uvi.xml.param.BowedStringOscillatorModal.SyncToHost` | `BowedStringOscillatorModal.SyncToHost` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BowedStringOscillatorModal.TensionMult` | `BowedStringOscillatorModal.TensionMult` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.VelToForce` | `BowedStringOscillatorModal.VelToForce` | — | missing |
| `L0` | `uvi.xml.param.BowedStringOscillatorModal.VelToVelocity` | `BowedStringOscillatorModal.VelToVelocity` | — | missing |
| `L2` | `uvi.xml.param.BoxModeler.Bypass` | `BoxModeler.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BoxModeler.MicType` | `BoxModeler.MicType` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BoxModeler.Mix` | `BoxModeler.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BoxModeler.Model` | `BoxModeler.Model` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BoxModeler.Separation` | `BoxModeler.Separation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BoxModeler.Spread` | `BoxModeler.Spread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BrickwallFilter.Bypass` | `BrickwallFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BrickwallFilter.Freq` | `BrickwallFilter.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BrickwallFilter.Slope` | `BrickwallFilter.Slope` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BrickwallFilter.SoftBypass` | `BrickwallFilter.SoftBypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BrickwallLimiter.Bypass` | `BrickwallLimiter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BrickwallLimiter.Margin` | `BrickwallLimiter.Margin` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BrickwallLimiter.Mix` | `BrickwallLimiter.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BrickwallLimiter.Release` | `BrickwallLimiter.Release` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BrickwallLimiter.Threshold` | `BrickwallLimiter.Threshold` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.BuchlaOscillator.AutoGate` | `BuchlaOscillator.AutoGate` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BuchlaOscillator.BaseNote` | `BuchlaOscillator.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Bypass` | `BuchlaOscillator.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BuchlaOscillator.CoarseTune` | `BuchlaOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BuchlaOscillator.DepthMod` | `BuchlaOscillator.DepthMod` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BuchlaOscillator.FilterMode` | `BuchlaOscillator.FilterMode` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BuchlaOscillator.FineTune` | `BuchlaOscillator.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BuchlaOscillator.FreqMod` | `BuchlaOscillator.FreqMod` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Gain` | `BuchlaOscillator.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Gate` | `BuchlaOscillator.Gate` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Harmonic` | `BuchlaOscillator.Harmonic` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BuchlaOscillator.NoteTracking` | `BuchlaOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Order` | `BuchlaOscillator.Order` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BuchlaOscillator.PhaseMod` | `BuchlaOscillator.PhaseMod` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BuchlaOscillator.Pitch` | `BuchlaOscillator.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Ratio` | `BuchlaOscillator.Ratio` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Resonance` | `BuchlaOscillator.Resonance` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Rounding` | `BuchlaOscillator.Rounding` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BuchlaOscillator.Sensitivity` | `BuchlaOscillator.Sensitivity` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BuchlaOscillator.SineType` | `BuchlaOscillator.SineType` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Symmetry` | `BuchlaOscillator.Symmetry` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.BuchlaOscillator.Timbre` | `BuchlaOscillator.Timbre` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.BuchlaOscillator.TypeMod` | `BuchlaOscillator.TypeMod` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BuchlaOscillator.VelocityToGate` | `BuchlaOscillator.VelocityToGate` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.BuchlaOscillator.WavMod` | `BuchlaOscillator.WavMod` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.BusRouter.Bypass` | `BusRouter.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.BusRouter.Gain` | `BusRouter.Gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.BusRouter.PreFader` | `BusRouter.PreFader` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Buzz.Bypass` | `Buzz.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Buzz.Delay` | `Buzz.Delay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Buzz.DistortionMode` | `Buzz.DistortionMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Buzz.Dry` | `Buzz.Dry` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Buzz.Feedback` | `Buzz.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Buzz.InterpolationTime` | `Buzz.InterpolationTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Buzz.Spread` | `Buzz.Spread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Buzz.SyncToHost` | `Buzz.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Buzz.Trash` | `Buzz.Trash` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Buzz.Wet` | `Buzz.Wet` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Chorus.Bypass` | `Chorus.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Chorus.DelayTime` | `Chorus.DelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Chorus.Depth` | `Chorus.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Chorus.Mix` | `Chorus.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Chorus.Speed` | `Chorus.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Chorus.SyncToHost` | `Chorus.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Bypass` | `ChorusBBD.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.CompandRatio` | `ChorusBBD.CompandRatio` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Cross` | `ChorusBBD.Cross` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Delay` | `ChorusBBD.Delay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Depth` | `ChorusBBD.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Emphasis` | `ChorusBBD.Emphasis` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Mix` | `ChorusBBD.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Noise` | `ChorusBBD.Noise` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Quality` | `ChorusBBD.Quality` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Reactivity` | `ChorusBBD.Reactivity` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Rejection` | `ChorusBBD.Rejection` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ChorusBBD.Speed` | `ChorusBBD.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CombFilter.Algorithm` | `CombFilter.Algorithm` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L2` | `uvi.xml.param.CombFilter.Bypass` | `CombFilter.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L2` | `uvi.xml.param.CombFilter.Freq` | `CombFilter.Freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L2` | `uvi.xml.param.CombFilter.KeyTracking` | `CombFilter.KeyTracking` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L2` | `uvi.xml.param.CombFilter.Mode` | `CombFilter.Mode` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L2` | `uvi.xml.param.CombFilter.Q` | `CombFilter.Q` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L2` | `uvi.xml.param.CompExp.AutoMakeUp` | `CompExp.AutoMakeUp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CompExp.Bypass` | `CompExp.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CompExp.CompAttack` | `CompExp.CompAttack` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CompExp.CompRatio` | `CompExp.CompRatio` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CompExp.CompRelease` | `CompExp.CompRelease` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CompExp.CompThreshold` | `CompExp.CompThreshold` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.CompExp.GateAttack` | `CompExp.GateAttack` | — | missing |
| `L0` | `uvi.xml.param.CompExp.GateRatio` | `CompExp.GateRatio` | — | missing |
| `L0` | `uvi.xml.param.CompExp.GateRelease` | `CompExp.GateRelease` | — | missing |
| `L0` | `uvi.xml.param.CompExp.GateThreshold` | `CompExp.GateThreshold` | — | missing |
| `L2` | `uvi.xml.param.CompExp.MakeUpGain` | `CompExp.MakeUpGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CompExp.Mix` | `CompExp.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Compressor.Attack` | `Compressor.Attack` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Compressor.Bypass` | `Compressor.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Compressor.MakeUp` | `Compressor.MakeUp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Compressor.Mix` | `Compressor.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Compressor.Ratio` | `Compressor.Ratio` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Compressor.Release` | `Compressor.Release` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Compressor.Threshold` | `Compressor.Threshold` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ConstantModulation.Bipolar` | `ConstantModulation.Bipolar` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ConstantModulation.Bypass` | `ConstantModulation.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ConstantModulation.Style` | `ConstantModulation.Style` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ConstantModulation.Value` | `ConstantModulation.Value` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Convolver.Bypass` | `Convolver.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_convolver_real_ir_convolution_echo` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Convolver.Dry` | `Convolver.Dry` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_convolver_real_ir_convolution_echo` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Convolver.NormalizePower` | `Convolver.NormalizePower` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_convolver_real_ir_convolution_echo` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Convolver.Wet` | `Convolver.Wet` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_convolver_real_ir_convolution_echo` (`4f10c20045`) |
| `L2` | `uvi.xml.param.CrossOverFilter.Bypass` | `CrossOverFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CrossOverFilter.HighFrequency` | `CrossOverFilter.HighFrequency` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CrossOverFilter.LowFrequency` | `CrossOverFilter.LowFrequency` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CrossPhaser.Bypass` | `CrossPhaser.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CrossPhaser.Depth` | `CrossPhaser.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CrossPhaser.Feedback` | `CrossPhaser.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CrossPhaser.MaxFreq` | `CrossPhaser.MaxFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CrossPhaser.MinFreq` | `CrossPhaser.MinFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CrossPhaser.Speed` | `CrossPhaser.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.CrossPhaser.SyncToHost` | `CrossPhaser.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.DAHDSR.AttackCurve` | `DAHDSR.AttackCurve` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DAHDSR.AttackTime` | `DAHDSR.AttackTime` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang` (`0287fce2c6`) |
| `L2` | `uvi.xml.param.DAHDSR.Bypass` | `DAHDSR.Bypass` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.DAHDSR.DecayCurve` | `DAHDSR.DecayCurve` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DAHDSR.DecayTime` | `DAHDSR.DecayTime` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.DAHDSR.DelayTime` | `DAHDSR.DelayTime` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DAHDSR.HoldTime` | `DAHDSR.HoldTime` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang` (`0287fce2c6`) |
| `L0` | `uvi.xml.param.DAHDSR.NoteOffRetrigger` | `DAHDSR.NoteOffRetrigger` | — | missing |
| `L1` | `uvi.xml.param.DAHDSR.ReleaseCurve` | `DAHDSR.ReleaseCurve` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DAHDSR.ReleaseTime` | `DAHDSR.ReleaseTime` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.DAHDSR.Retrigger` | `DAHDSR.Retrigger` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DAHDSR.SustainLevel` | `DAHDSR.SustainLevel` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_run_spawned_coroutines_wake_on_note_release_without_10_minute_hang` (`0287fce2c6`) |
| `L2` | `uvi.xml.param.DAHDSR.VelocityAmount` | `DAHDSR.VelocityAmount` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_per_channel_sustain_cc121_cc123_and_engine_reset_proof` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.DAHDSR.VelocitySens` | `DAHDSR.VelocitySens` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DataEnvelope.Bypass` | `DataEnvelope.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DataEnvelope.Depth` | `DataEnvelope.Depth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L1` | `uvi.xml.param.DataEnvelope.LoopEnd` | `DataEnvelope.LoopEnd` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DataEnvelope.LoopMode` | `DataEnvelope.LoopMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DataEnvelope.LoopStart` | `DataEnvelope.LoopStart` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.DataEnvelope.Range` | `DataEnvelope.Range` | — | missing |
| `L0` | `uvi.xml.param.DataEnvelope.SmoothTime` | `DataEnvelope.SmoothTime` | — | missing |
| `L2` | `uvi.xml.param.DataEnvelope.Speed` | `DataEnvelope.Speed` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L0` | `uvi.xml.param.DelayBBD.BBDSize` | `DelayBBD.BBDSize` | — | missing |
| `L2` | `uvi.xml.param.DelayBBD.Blend` | `DelayBBD.Blend` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayBBD.Bypass` | `DelayBBD.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DelayBBD.CompandRatio` | `DelayBBD.CompandRatio` | — | missing |
| `L2` | `uvi.xml.param.DelayBBD.Delay` | `DelayBBD.Delay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayBBD.Drive` | `DelayBBD.Drive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayBBD.Feedback` | `DelayBBD.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayBBD.FilterCutoff` | `DelayBBD.FilterCutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayBBD.Mix` | `DelayBBD.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayBBD.Noise` | `DelayBBD.Noise` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayBBD.Q` | `DelayBBD.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DelayBBD.Reactivity` | `DelayBBD.Reactivity` | — | missing |
| `L2` | `uvi.xml.param.DelayBBD.SyncToHost` | `DelayBBD.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayedReverb.Bypass` | `DelayedReverb.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayedReverb.DecayTime` | `DelayedReverb.DecayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayedReverb.HighDamp` | `DelayedReverb.HighDamp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayedReverb.Mix` | `DelayedReverb.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayedReverb.PreDelay` | `DelayedReverb.PreDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DelayedReverb.SyncToHost` | `DelayedReverb.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.Bypass` | `DiffuseDelay.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.CrossTalk` | `DiffuseDelay.CrossTalk` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.Damp` | `DiffuseDelay.Damp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.DelayTime` | `DiffuseDelay.DelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.Diffusion` | `DiffuseDelay.Diffusion` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.Feedback` | `DiffuseDelay.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.Mix` | `DiffuseDelay.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.ModDepth` | `DiffuseDelay.ModDepth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.ModRate` | `DiffuseDelay.ModRate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.Randomness` | `DiffuseDelay.Randomness` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.SyncToHost` | `DiffuseDelay.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelay.TimeSpread` | `DiffuseDelay.TimeSpread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelayNested.Bypass` | `DiffuseDelayNested.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelayNested.DelayTime` | `DiffuseDelayNested.DelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelayNested.Diffusion` | `DiffuseDelayNested.Diffusion` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelayNested.Mix` | `DiffuseDelayNested.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelayNested.Seed` | `DiffuseDelayNested.Seed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelayNested.Shape` | `DiffuseDelayNested.Shape` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelayNested.ShapeCurve` | `DiffuseDelayNested.ShapeCurve` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelayNested.SyncToHost` | `DiffuseDelayNested.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiffuseDelayNested.TimeSpread` | `DiffuseDelayNested.TimeSpread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Diffusion.Bypass` | `Diffusion.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Diffusion.Diffusion` | `Diffusion.Diffusion` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Diffusion.DiffusionStart` | `Diffusion.DiffusionStart` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Diffusion.Mix` | `Diffusion.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth1` | `DigitalEq.Bandwidth1` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth10` | `DigitalEq.Bandwidth10` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth11` | `DigitalEq.Bandwidth11` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth12` | `DigitalEq.Bandwidth12` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth13` | `DigitalEq.Bandwidth13` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth14` | `DigitalEq.Bandwidth14` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth15` | `DigitalEq.Bandwidth15` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth16` | `DigitalEq.Bandwidth16` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth2` | `DigitalEq.Bandwidth2` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth3` | `DigitalEq.Bandwidth3` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth4` | `DigitalEq.Bandwidth4` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth5` | `DigitalEq.Bandwidth5` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth6` | `DigitalEq.Bandwidth6` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth7` | `DigitalEq.Bandwidth7` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth8` | `DigitalEq.Bandwidth8` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Bandwidth9` | `DigitalEq.Bandwidth9` | — | missing |
| `L2` | `uvi.xml.param.DigitalEq.Bypass` | `DigitalEq.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.DigitalEq.Channels1` | `DigitalEq.Channels1` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels10` | `DigitalEq.Channels10` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels11` | `DigitalEq.Channels11` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels12` | `DigitalEq.Channels12` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels13` | `DigitalEq.Channels13` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels14` | `DigitalEq.Channels14` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels15` | `DigitalEq.Channels15` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels16` | `DigitalEq.Channels16` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels2` | `DigitalEq.Channels2` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels3` | `DigitalEq.Channels3` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels4` | `DigitalEq.Channels4` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels5` | `DigitalEq.Channels5` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels6` | `DigitalEq.Channels6` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels7` | `DigitalEq.Channels7` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels8` | `DigitalEq.Channels8` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Channels9` | `DigitalEq.Channels9` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled1` | `DigitalEq.Enabled1` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled10` | `DigitalEq.Enabled10` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled11` | `DigitalEq.Enabled11` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled12` | `DigitalEq.Enabled12` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled13` | `DigitalEq.Enabled13` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled14` | `DigitalEq.Enabled14` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled15` | `DigitalEq.Enabled15` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled16` | `DigitalEq.Enabled16` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled2` | `DigitalEq.Enabled2` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled3` | `DigitalEq.Enabled3` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled4` | `DigitalEq.Enabled4` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled5` | `DigitalEq.Enabled5` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled6` | `DigitalEq.Enabled6` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled7` | `DigitalEq.Enabled7` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled8` | `DigitalEq.Enabled8` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Enabled9` | `DigitalEq.Enabled9` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq1` | `DigitalEq.Freq1` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq10` | `DigitalEq.Freq10` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq11` | `DigitalEq.Freq11` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq12` | `DigitalEq.Freq12` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq13` | `DigitalEq.Freq13` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq14` | `DigitalEq.Freq14` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq15` | `DigitalEq.Freq15` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq16` | `DigitalEq.Freq16` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq2` | `DigitalEq.Freq2` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq3` | `DigitalEq.Freq3` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq4` | `DigitalEq.Freq4` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq5` | `DigitalEq.Freq5` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq6` | `DigitalEq.Freq6` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq7` | `DigitalEq.Freq7` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq8` | `DigitalEq.Freq8` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Freq9` | `DigitalEq.Freq9` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain1` | `DigitalEq.Gain1` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain10` | `DigitalEq.Gain10` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain11` | `DigitalEq.Gain11` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain12` | `DigitalEq.Gain12` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain13` | `DigitalEq.Gain13` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain14` | `DigitalEq.Gain14` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain15` | `DigitalEq.Gain15` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain16` | `DigitalEq.Gain16` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain2` | `DigitalEq.Gain2` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain3` | `DigitalEq.Gain3` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain4` | `DigitalEq.Gain4` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain5` | `DigitalEq.Gain5` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain6` | `DigitalEq.Gain6` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain7` | `DigitalEq.Gain7` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain8` | `DigitalEq.Gain8` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Gain9` | `DigitalEq.Gain9` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.GainScale` | `DigitalEq.GainScale` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.KeyTracking` | `DigitalEq.KeyTracking` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.OverallGain` | `DigitalEq.OverallGain` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q1` | `DigitalEq.Q1` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q10` | `DigitalEq.Q10` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q11` | `DigitalEq.Q11` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q12` | `DigitalEq.Q12` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q13` | `DigitalEq.Q13` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q14` | `DigitalEq.Q14` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q15` | `DigitalEq.Q15` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q16` | `DigitalEq.Q16` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q2` | `DigitalEq.Q2` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q3` | `DigitalEq.Q3` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q4` | `DigitalEq.Q4` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q5` | `DigitalEq.Q5` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q6` | `DigitalEq.Q6` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q7` | `DigitalEq.Q7` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q8` | `DigitalEq.Q8` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Q9` | `DigitalEq.Q9` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope1` | `DigitalEq.Slope1` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope10` | `DigitalEq.Slope10` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope11` | `DigitalEq.Slope11` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope12` | `DigitalEq.Slope12` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope13` | `DigitalEq.Slope13` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope14` | `DigitalEq.Slope14` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope15` | `DigitalEq.Slope15` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope16` | `DigitalEq.Slope16` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope2` | `DigitalEq.Slope2` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope3` | `DigitalEq.Slope3` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope4` | `DigitalEq.Slope4` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope5` | `DigitalEq.Slope5` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope6` | `DigitalEq.Slope6` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope7` | `DigitalEq.Slope7` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope8` | `DigitalEq.Slope8` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Slope9` | `DigitalEq.Slope9` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.StereoMode` | `DigitalEq.StereoMode` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Transpose` | `DigitalEq.Transpose` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type1` | `DigitalEq.Type1` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type10` | `DigitalEq.Type10` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type11` | `DigitalEq.Type11` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type12` | `DigitalEq.Type12` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type13` | `DigitalEq.Type13` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type14` | `DigitalEq.Type14` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type15` | `DigitalEq.Type15` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type16` | `DigitalEq.Type16` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type2` | `DigitalEq.Type2` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type3` | `DigitalEq.Type3` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type4` | `DigitalEq.Type4` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type5` | `DigitalEq.Type5` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type6` | `DigitalEq.Type6` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type7` | `DigitalEq.Type7` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type8` | `DigitalEq.Type8` | — | missing |
| `L0` | `uvi.xml.param.DigitalEq.Type9` | `DigitalEq.Type9` | — | missing |
| `L2` | `uvi.xml.param.DigitalFilter.Bandwidth` | `DigitalFilter.Bandwidth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DigitalFilter.Bypass` | `DigitalFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DigitalFilter.Freq` | `DigitalFilter.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DigitalFilter.Gain` | `DigitalFilter.Gain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DigitalFilter.KeyTracking` | `DigitalFilter.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DigitalFilter.Q` | `DigitalFilter.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DigitalFilter.Slope` | `DigitalFilter.Slope` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DigitalFilter.Spread` | `DigitalFilter.Spread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DiodeClipper.Asymmetry` | `DiodeClipper.Asymmetry` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DiodeClipper.Bypass` | `DiodeClipper.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DiodeClipper.Drive` | `DiodeClipper.Drive` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DiodeClipper.HighPass` | `DiodeClipper.HighPass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DiodeClipper.OutputGain` | `DiodeClipper.OutputGain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DiodeClipper.Tone` | `DiodeClipper.Tone` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Dispersor.Bypass` | `Dispersor.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Dispersor.Freq` | `Dispersor.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Dispersor.Order` | `Dispersor.Order` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Dispersor.Spread` | `Dispersor.Spread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Dispersor.Stages` | `Dispersor.Stages` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DoubleDrive.Bypass` | `DoubleDrive.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DoubleDrive.Gain` | `DoubleDrive.Gain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DoubleDrive.HighFreq` | `DoubleDrive.HighFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DoubleDrive.LowFreq` | `DoubleDrive.LowFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DoubleDrive.PostDrive` | `DoubleDrive.PostDrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DoubleDrive.PreDrive` | `DoubleDrive.PreDrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Drive.Bypass` | `Drive.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.Drive.DriveAmount` | `Drive.DriveAmount` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Drive.Mode` | `Drive.Mode` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.Drive.Oversampling` | `Drive.Oversampling` | — | missing |
| `L2` | `uvi.xml.param.DrumOscillator.BaseNote` | `DrumOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DrumOscillator.Bypass` | `DrumOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L1` | `uvi.xml.param.DrumOscillator.CoarseTune` | `DrumOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.DrumOscillator.Distortion` | `DrumOscillator.Distortion` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.EqFreq` | `DrumOscillator.EqFreq` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.EqGain` | `DrumOscillator.EqGain` | — | missing |
| `L1` | `uvi.xml.param.DrumOscillator.FineTune` | `DrumOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DrumOscillator.Gain` | `DrumOscillator.Gain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DrumOscillator.Mix` | `DrumOscillator.Mix` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.DrumOscillator.ModVelSens` | `DrumOscillator.ModVelSens` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.NoiseAttack` | `DrumOscillator.NoiseAttack` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.NoiseDecay` | `DrumOscillator.NoiseDecay` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.NoiseEnvType` | `DrumOscillator.NoiseEnvType` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.NoiseFilterFreq` | `DrumOscillator.NoiseFilterFreq` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.NoiseFilterMode` | `DrumOscillator.NoiseFilterMode` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.NoiseFilterQ` | `DrumOscillator.NoiseFilterQ` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.NoiseVelSens` | `DrumOscillator.NoiseVelSens` | — | missing |
| `L1` | `uvi.xml.param.DrumOscillator.NoteTracking` | `DrumOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.DrumOscillator.OscAttack` | `DrumOscillator.OscAttack` | — | missing |
| `L2` | `uvi.xml.param.DrumOscillator.OscDecay` | `DrumOscillator.OscDecay` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L0` | `uvi.xml.param.DrumOscillator.OscFreq` | `DrumOscillator.OscFreq` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.OscVelSens` | `DrumOscillator.OscVelSens` | — | missing |
| `L1` | `uvi.xml.param.DrumOscillator.Pitch` | `DrumOscillator.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DrumOscillator.PitchModAmount` | `DrumOscillator.PitchModAmount` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L0` | `uvi.xml.param.DrumOscillator.PitchModRate` | `DrumOscillator.PitchModRate` | — | missing |
| `L0` | `uvi.xml.param.DrumOscillator.PitchModType` | `DrumOscillator.PitchModType` | — | missing |
| `L1` | `uvi.xml.param.DrumOscillator.Volume` | `DrumOscillator.Volume` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DrumOscillator.Waveform` | `DrumOscillator.Waveform` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L0` | `uvi.xml.param.Drunk.Bias` | `Drunk.Bias` | — | missing |
| `L2` | `uvi.xml.param.Drunk.Bipolar` | `Drunk.Bipolar` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Drunk.Bypass` | `Drunk.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L0` | `uvi.xml.param.Drunk.InitialValue` | `Drunk.InitialValue` | — | missing |
| `L2` | `uvi.xml.param.Drunk.Rate` | `Drunk.Rate` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Drunk.Step` | `Drunk.Step` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Drunk.TriggerMode` | `Drunk.TriggerMode` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DualDelay.Bypass` | `DualDelay.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L1` | `uvi.xml.param.DualDelay.DelayRatio` | `DualDelay.DelayRatio` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DualDelay.DelayTime` | `DualDelay.DelayTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DualDelay.Feedback` | `DualDelay.Feedback` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L1` | `uvi.xml.param.DualDelay.FeedbackRatio` | `DualDelay.FeedbackRatio` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DualDelay.HighCut` | `DualDelay.HighCut` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L1` | `uvi.xml.param.DualDelay.InputRotation` | `DualDelay.InputRotation` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.InputWidth` | `DualDelay.InputWidth` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.Interpolation` | `DualDelay.Interpolation` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DualDelay.LowCut` | `DualDelay.LowCut` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DualDelay.Mix` | `DualDelay.Mix` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L1` | `uvi.xml.param.DualDelay.ModChannelOffset` | `DualDelay.ModChannelOffset` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.ModDepth` | `DualDelay.ModDepth` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.ModRate` | `DualDelay.ModRate` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.OutputRotation` | `DualDelay.OutputRotation` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.OutputWidth` | `DualDelay.OutputWidth` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.PeakFreq` | `DualDelay.PeakFreq` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.PeakGain` | `DualDelay.PeakGain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.PeakQ` | `DualDelay.PeakQ` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.DualDelay.Rotation` | `DualDelay.Rotation` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.DualDelay.SyncToHost` | `DualDelay.SyncToHost` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.DualDelayX.Bypass` | `DualDelayX.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DualDelayX.Crusher` | `DualDelayX.Crusher` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.CrusherBits` | `DualDelayX.CrusherBits` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.CrusherFreq` | `DualDelayX.CrusherFreq` | — | missing |
| `L2` | `uvi.xml.param.DualDelayX.DelayRatio` | `DualDelayX.DelayRatio` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.DelayTime` | `DualDelayX.DelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.Diffusion` | `DualDelayX.Diffusion` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.DiffusionAmount` | `DualDelayX.DiffusionAmount` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.DiffusionSpread` | `DualDelayX.DiffusionSpread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.Dispersion` | `DualDelayX.Dispersion` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DualDelayX.DispersionFreq` | `DualDelayX.DispersionFreq` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.DispersionSpread` | `DualDelayX.DispersionSpread` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.DuckerAttack` | `DualDelayX.DuckerAttack` | — | missing |
| `L2` | `uvi.xml.param.DualDelayX.DuckerAttenuation` | `DualDelayX.DuckerAttenuation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.DuckerBypass` | `DualDelayX.DuckerBypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.DuckerDecay` | `DualDelayX.DuckerDecay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DualDelayX.DuckerHold` | `DualDelayX.DuckerHold` | — | missing |
| `L2` | `uvi.xml.param.DualDelayX.DuckerThreshold` | `DualDelayX.DuckerThreshold` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.Feedback` | `DualDelayX.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DualDelayX.FeedbackRatio` | `DualDelayX.FeedbackRatio` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.Filtering` | `DualDelayX.Filtering` | — | missing |
| `L2` | `uvi.xml.param.DualDelayX.HighCut` | `DualDelayX.HighCut` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.InputRotation` | `DualDelayX.InputRotation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DualDelayX.InputWidth` | `DualDelayX.InputWidth` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.Interpolation` | `DualDelayX.Interpolation` | — | missing |
| `L2` | `uvi.xml.param.DualDelayX.LowCut` | `DualDelayX.LowCut` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.Mix` | `DualDelayX.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.ModChannelOffset` | `DualDelayX.ModChannelOffset` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.ModDepth` | `DualDelayX.ModDepth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.ModRate` | `DualDelayX.ModRate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.Modulation` | `DualDelayX.Modulation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.OutputRotation` | `DualDelayX.OutputRotation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DualDelayX.OutputWidth` | `DualDelayX.OutputWidth` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.PeakCompensation` | `DualDelayX.PeakCompensation` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.PeakFreq` | `DualDelayX.PeakFreq` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.PeakGain` | `DualDelayX.PeakGain` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.PeakQ` | `DualDelayX.PeakQ` | — | missing |
| `L0` | `uvi.xml.param.DualDelayX.Reflection` | `DualDelayX.Reflection` | — | missing |
| `L2` | `uvi.xml.param.DualDelayX.Rotation` | `DualDelayX.Rotation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.DualDelayX.SyncToHost` | `DualDelayX.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DualDelayX.TapeDrive` | `DualDelayX.TapeDrive` | — | missing |
| `L2` | `uvi.xml.param.DualDelayX.TapeSaturation` | `DualDelayX.TapeSaturation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.DualDelayX.TapeWarmth` | `DualDelayX.TapeWarmth` | — | missing |
| `L2` | `uvi.xml.param.EffectRack.Bypass` | `EffectRack.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Engine.AutoPlay` | `Engine.AutoPlay` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Engine.Bypass` | `Engine.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Engine.GlobalTune` | `Engine.GlobalTune` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Engine.MemorySize` | `Engine.MemorySize` | — | missing |
| `L0` | `uvi.xml.param.Engine.MeterDenominator` | `Engine.MeterDenominator` | — | missing |
| `L0` | `uvi.xml.param.Engine.MeterNumerator` | `Engine.MeterNumerator` | — | missing |
| `L0` | `uvi.xml.param.Engine.Playing` | `Engine.Playing` | — | missing |
| `L0` | `uvi.xml.param.Engine.Recording` | `Engine.Recording` | — | missing |
| `L1` | `uvi.xml.param.Engine.SyncToHost` | `Engine.SyncToHost` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.Engine.Tempo` | `Engine.Tempo` | — | missing |
| `L2` | `uvi.xml.param.Ensemble.Bypass` | `Ensemble.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Ensemble.Mix` | `Ensemble.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Ensemble.Mode` | `Ensemble.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Ensemble.Tone` | `Ensemble.Tone` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Exciter.Amount` | `Exciter.Amount` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Exciter.Bypass` | `Exciter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Exciter.InputGain` | `Exciter.InputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Exciter.Mix` | `Exciter.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Exciter.Mode` | `Exciter.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Exciter.OutputGain` | `Exciter.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Exciter.Oversampling` | `Exciter.Oversampling` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FETCompressor.Attack` | `FETCompressor.Attack` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FETCompressor.Bypass` | `FETCompressor.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FETCompressor.Drive` | `FETCompressor.Drive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FETCompressor.InputGain` | `FETCompressor.InputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FETCompressor.Mix` | `FETCompressor.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FETCompressor.OutputGain` | `FETCompressor.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FETCompressor.Ratio` | `FETCompressor.Ratio` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FETCompressor.Release` | `FETCompressor.Release` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FatDelay.Bypass` | `FatDelay.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FatDelay.Cutoff` | `FatDelay.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FatDelay.DelayTime` | `FatDelay.DelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FatDelay.Diffusion` | `FatDelay.Diffusion` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FatDelay.Feedback` | `FatDelay.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FatDelay.Mix` | `FatDelay.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FatDelay.SyncToHost` | `FatDelay.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.Attack` | `FeedbackCompressor.Attack` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.Bypass` | `FeedbackCompressor.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.DynamicRange` | `FeedbackCompressor.DynamicRange` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.InputGain` | `FeedbackCompressor.InputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.Knee` | `FeedbackCompressor.Knee` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.Makeup` | `FeedbackCompressor.Makeup` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.Mix` | `FeedbackCompressor.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.OutputGain` | `FeedbackCompressor.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.Ratio` | `FeedbackCompressor.Ratio` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.Release` | `FeedbackCompressor.Release` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackCompressor.Threshold` | `FeedbackCompressor.Threshold` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedbackMachine.Bypass` | `FeedbackMachine.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.FeedbackMachine.DelayTime` | `FeedbackMachine.DelayTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.FeedbackMachine.Feedback` | `FeedbackMachine.Feedback` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.FeedbackMachine.Mix` | `FeedbackMachine.Mix` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.Attack` | `FeedforwardCompressor.Attack` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.AutoMakeup` | `FeedforwardCompressor.AutoMakeup` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.Bypass` | `FeedforwardCompressor.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.DetectionMode` | `FeedforwardCompressor.DetectionMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.DownwardKnee` | `FeedforwardCompressor.DownwardKnee` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.DownwardMode` | `FeedforwardCompressor.DownwardMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.DownwardRatio` | `FeedforwardCompressor.DownwardRatio` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.DownwardThreshold` | `FeedforwardCompressor.DownwardThreshold` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.Mix` | `FeedforwardCompressor.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.Release` | `FeedforwardCompressor.Release` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.UpwardKnee` | `FeedforwardCompressor.UpwardKnee` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.UpwardMode` | `FeedforwardCompressor.UpwardMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.UpwardRatio` | `FeedforwardCompressor.UpwardRatio` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FeedforwardCompressor.UpwardThreshold` | `FeedforwardCompressor.UpwardThreshold` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FilteredReverb.Bypass` | `FilteredReverb.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FilteredReverb.Cutoff` | `FilteredReverb.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FilteredReverb.DecayTime` | `FilteredReverb.DecayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FilteredReverb.HighDamp` | `FilteredReverb.HighDamp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FilteredReverb.Mix` | `FilteredReverb.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Flanger.Bypass` | `Flanger.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Flanger.DelayTime` | `Flanger.DelayTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Flanger.Depth` | `Flanger.Depth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Flanger.Feedback` | `Flanger.Feedback` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Flanger.Mix` | `Flanger.Mix` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Flanger.Speed` | `Flanger.Speed` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Flanger.SyncToHost` | `Flanger.SyncToHost` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.Balance` | `FmExplorerOscillator.Balance` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.FmExplorerOscillator.BaseNote` | `FmExplorerOscillator.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.Bypass` | `FmExplorerOscillator.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.FmExplorerOscillator.CoarseTune` | `FmExplorerOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.Depth` | `FmExplorerOscillator.Depth` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.FeedbackB` | `FmExplorerOscillator.FeedbackB` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.FeedbackC` | `FmExplorerOscillator.FeedbackC` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.FmExplorerOscillator.FineTune` | `FmExplorerOscillator.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.Gain` | `FmExplorerOscillator.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.Morph` | `FmExplorerOscillator.Morph` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.FmExplorerOscillator.NoteTracking` | `FmExplorerOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.Oversampling` | `FmExplorerOscillator.Oversampling` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.FmExplorerOscillator.Pitch` | `FmExplorerOscillator.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.RingMod` | `FmExplorerOscillator.RingMod` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.FmExplorerOscillator.Shape` | `FmExplorerOscillator.Shape` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.ShiftB` | `FmExplorerOscillator.ShiftB` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.ShiftC` | `FmExplorerOscillator.ShiftC` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.Transient` | `FmExplorerOscillator.Transient` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.WarpB` | `FmExplorerOscillator.WarpB` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.FmExplorerOscillator.WarpC` | `FmExplorerOscillator.WarpC` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.FmOscillator.BaseNote` | `FmOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.param.FmOscillator.Bypass` | `FmOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L1` | `uvi.xml.param.FmOscillator.CoarseTune` | `FmOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.FmOscillator.Feedback` | `FmOscillator.Feedback` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L1` | `uvi.xml.param.FmOscillator.FineTune` | `FmOscillator.FineTune` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.FmOscillator.FixedFreqA` | `FmOscillator.FixedFreqA` | — | missing |
| `L1` | `uvi.xml.param.FmOscillator.FixedFreqB` | `FmOscillator.FixedFreqB` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.FmOscillator.FixedFreqC` | `FmOscillator.FixedFreqC` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.FixedFreqD` | `FmOscillator.FixedFreqD` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.FreqA` | `FmOscillator.FreqA` | — | missing |
| `L1` | `uvi.xml.param.FmOscillator.FreqB` | `FmOscillator.FreqB` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.FmOscillator.FreqC` | `FmOscillator.FreqC` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.FreqD` | `FmOscillator.FreqD` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.FreqMultiplierA` | `FmOscillator.FreqMultiplierA` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.FreqMultiplierB` | `FmOscillator.FreqMultiplierB` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.FreqMultiplierC` | `FmOscillator.FreqMultiplierC` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.FreqMultiplierD` | `FmOscillator.FreqMultiplierD` | — | missing |
| `L1` | `uvi.xml.param.FmOscillator.Gain` | `FmOscillator.Gain` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.FmOscillator.LevelA` | `FmOscillator.LevelA` | — | missing |
| `L2` | `uvi.xml.param.FmOscillator.LevelB` | `FmOscillator.LevelB` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L1` | `uvi.xml.param.FmOscillator.LevelC` | `FmOscillator.LevelC` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.FmOscillator.LevelD` | `FmOscillator.LevelD` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.FmOscillator.NoteTracking` | `FmOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.FmOscillator.PhaseA` | `FmOscillator.PhaseA` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.FmOscillator.PhaseB` | `FmOscillator.PhaseB` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.PhaseC` | `FmOscillator.PhaseC` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.PhaseD` | `FmOscillator.PhaseD` | — | missing |
| `L1` | `uvi.xml.param.FmOscillator.Pitch` | `FmOscillator.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.FmOscillator.RatioA` | `FmOscillator.RatioA` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.param.FmOscillator.RatioB` | `FmOscillator.RatioB` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L0` | `uvi.xml.param.FmOscillator.RatioC` | `FmOscillator.RatioC` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.RatioD` | `FmOscillator.RatioD` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.RatioFineA` | `FmOscillator.RatioFineA` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.RatioFineB` | `FmOscillator.RatioFineB` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.RatioFineC` | `FmOscillator.RatioFineC` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.RatioFineD` | `FmOscillator.RatioFineD` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.SnapRatioA` | `FmOscillator.SnapRatioA` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.SnapRatioB` | `FmOscillator.SnapRatioB` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.SnapRatioC` | `FmOscillator.SnapRatioC` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.SnapRatioD` | `FmOscillator.SnapRatioD` | — | missing |
| `L0` | `uvi.xml.param.FmOscillator.Topology` | `FmOscillator.Topology` | — | missing |
| `L2` | `uvi.xml.param.FormantCrusher.Bite` | `FormantCrusher.Bite` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FormantCrusher.Bypass` | `FormantCrusher.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FormantCrusher.FilterA` | `FormantCrusher.FilterA` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FormantCrusher.FilterB` | `FormantCrusher.FilterB` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FormantCrusher.Formant` | `FormantCrusher.Formant` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FormantCrusher.Mix` | `FormantCrusher.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FormantCrusher.Morph` | `FormantCrusher.Morph` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FormantCrusher.Q` | `FormantCrusher.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.Bypass` | `FreqShifter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.ChannelSpread` | `FreqShifter.ChannelSpread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.CoarseFreq` | `FreqShifter.CoarseFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.CrossoverEnabled` | `FreqShifter.CrossoverEnabled` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.CrossoverFreq` | `FreqShifter.CrossoverFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.FineFreq` | `FreqShifter.FineFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.Mirror` | `FreqShifter.Mirror` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.Mix` | `FreqShifter.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.PreHighPassEnabled` | `FreqShifter.PreHighPassEnabled` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.PreHighPassFreq` | `FreqShifter.PreHighPassFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FreqShifter.WetGain` | `FreqShifter.WetGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxDelay.Bypass` | `FxDelay.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxDelay.BypassDrive` | `FxDelay.BypassDrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxDelay.Cutoff` | `FxDelay.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxDelay.DelayTime` | `FxDelay.DelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxDelay.Feedback` | `FxDelay.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxDelay.Mix` | `FxDelay.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxDelay.Speed` | `FxDelay.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxDelay.SyncToHost` | `FxDelay.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxFilter.Bypass` | `FxFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxFilter.HighFreq` | `FxFilter.HighFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxFilter.HighQ` | `FxFilter.HighQ` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxFilter.LowFreq` | `FxFilter.LowFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.FxFilter.LowQ` | `FxFilter.LowQ` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Gain.Bypass` | `Gain.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Gain.Volume` | `Gain.Volume` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.GainMatrix.Bypass` | `GainMatrix.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_1` | `GainMatrix.Gain_10_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_10` | `GainMatrix.Gain_10_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_11` | `GainMatrix.Gain_10_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_12` | `GainMatrix.Gain_10_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_2` | `GainMatrix.Gain_10_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_3` | `GainMatrix.Gain_10_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_4` | `GainMatrix.Gain_10_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_5` | `GainMatrix.Gain_10_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_6` | `GainMatrix.Gain_10_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_7` | `GainMatrix.Gain_10_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_8` | `GainMatrix.Gain_10_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_10_9` | `GainMatrix.Gain_10_9` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_1` | `GainMatrix.Gain_11_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_10` | `GainMatrix.Gain_11_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_11` | `GainMatrix.Gain_11_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_12` | `GainMatrix.Gain_11_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_2` | `GainMatrix.Gain_11_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_3` | `GainMatrix.Gain_11_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_4` | `GainMatrix.Gain_11_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_5` | `GainMatrix.Gain_11_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_6` | `GainMatrix.Gain_11_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_7` | `GainMatrix.Gain_11_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_8` | `GainMatrix.Gain_11_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_11_9` | `GainMatrix.Gain_11_9` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_1` | `GainMatrix.Gain_12_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_10` | `GainMatrix.Gain_12_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_11` | `GainMatrix.Gain_12_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_12` | `GainMatrix.Gain_12_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_2` | `GainMatrix.Gain_12_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_3` | `GainMatrix.Gain_12_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_4` | `GainMatrix.Gain_12_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_5` | `GainMatrix.Gain_12_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_6` | `GainMatrix.Gain_12_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_7` | `GainMatrix.Gain_12_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_8` | `GainMatrix.Gain_12_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_12_9` | `GainMatrix.Gain_12_9` | — | missing |
| `L2` | `uvi.xml.param.GainMatrix.Gain_1_1` | `GainMatrix.Gain_1_1` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_10` | `GainMatrix.Gain_1_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_11` | `GainMatrix.Gain_1_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_12` | `GainMatrix.Gain_1_12` | — | missing |
| `L2` | `uvi.xml.param.GainMatrix.Gain_1_2` | `GainMatrix.Gain_1_2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_3` | `GainMatrix.Gain_1_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_4` | `GainMatrix.Gain_1_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_5` | `GainMatrix.Gain_1_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_6` | `GainMatrix.Gain_1_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_7` | `GainMatrix.Gain_1_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_8` | `GainMatrix.Gain_1_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_1_9` | `GainMatrix.Gain_1_9` | — | missing |
| `L2` | `uvi.xml.param.GainMatrix.Gain_2_1` | `GainMatrix.Gain_2_1` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_10` | `GainMatrix.Gain_2_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_11` | `GainMatrix.Gain_2_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_12` | `GainMatrix.Gain_2_12` | — | missing |
| `L2` | `uvi.xml.param.GainMatrix.Gain_2_2` | `GainMatrix.Gain_2_2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_3` | `GainMatrix.Gain_2_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_4` | `GainMatrix.Gain_2_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_5` | `GainMatrix.Gain_2_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_6` | `GainMatrix.Gain_2_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_7` | `GainMatrix.Gain_2_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_8` | `GainMatrix.Gain_2_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_2_9` | `GainMatrix.Gain_2_9` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_1` | `GainMatrix.Gain_3_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_10` | `GainMatrix.Gain_3_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_11` | `GainMatrix.Gain_3_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_12` | `GainMatrix.Gain_3_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_2` | `GainMatrix.Gain_3_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_3` | `GainMatrix.Gain_3_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_4` | `GainMatrix.Gain_3_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_5` | `GainMatrix.Gain_3_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_6` | `GainMatrix.Gain_3_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_7` | `GainMatrix.Gain_3_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_8` | `GainMatrix.Gain_3_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_3_9` | `GainMatrix.Gain_3_9` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_1` | `GainMatrix.Gain_4_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_10` | `GainMatrix.Gain_4_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_11` | `GainMatrix.Gain_4_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_12` | `GainMatrix.Gain_4_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_2` | `GainMatrix.Gain_4_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_3` | `GainMatrix.Gain_4_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_4` | `GainMatrix.Gain_4_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_5` | `GainMatrix.Gain_4_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_6` | `GainMatrix.Gain_4_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_7` | `GainMatrix.Gain_4_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_8` | `GainMatrix.Gain_4_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_4_9` | `GainMatrix.Gain_4_9` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_1` | `GainMatrix.Gain_5_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_10` | `GainMatrix.Gain_5_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_11` | `GainMatrix.Gain_5_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_12` | `GainMatrix.Gain_5_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_2` | `GainMatrix.Gain_5_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_3` | `GainMatrix.Gain_5_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_4` | `GainMatrix.Gain_5_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_5` | `GainMatrix.Gain_5_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_6` | `GainMatrix.Gain_5_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_7` | `GainMatrix.Gain_5_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_8` | `GainMatrix.Gain_5_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_5_9` | `GainMatrix.Gain_5_9` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_1` | `GainMatrix.Gain_6_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_10` | `GainMatrix.Gain_6_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_11` | `GainMatrix.Gain_6_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_12` | `GainMatrix.Gain_6_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_2` | `GainMatrix.Gain_6_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_3` | `GainMatrix.Gain_6_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_4` | `GainMatrix.Gain_6_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_5` | `GainMatrix.Gain_6_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_6` | `GainMatrix.Gain_6_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_7` | `GainMatrix.Gain_6_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_8` | `GainMatrix.Gain_6_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_6_9` | `GainMatrix.Gain_6_9` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_1` | `GainMatrix.Gain_7_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_10` | `GainMatrix.Gain_7_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_11` | `GainMatrix.Gain_7_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_12` | `GainMatrix.Gain_7_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_2` | `GainMatrix.Gain_7_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_3` | `GainMatrix.Gain_7_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_4` | `GainMatrix.Gain_7_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_5` | `GainMatrix.Gain_7_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_6` | `GainMatrix.Gain_7_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_7` | `GainMatrix.Gain_7_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_8` | `GainMatrix.Gain_7_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_7_9` | `GainMatrix.Gain_7_9` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_1` | `GainMatrix.Gain_8_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_10` | `GainMatrix.Gain_8_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_11` | `GainMatrix.Gain_8_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_12` | `GainMatrix.Gain_8_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_2` | `GainMatrix.Gain_8_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_3` | `GainMatrix.Gain_8_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_4` | `GainMatrix.Gain_8_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_5` | `GainMatrix.Gain_8_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_6` | `GainMatrix.Gain_8_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_7` | `GainMatrix.Gain_8_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_8` | `GainMatrix.Gain_8_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_8_9` | `GainMatrix.Gain_8_9` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_1` | `GainMatrix.Gain_9_1` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_10` | `GainMatrix.Gain_9_10` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_11` | `GainMatrix.Gain_9_11` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_12` | `GainMatrix.Gain_9_12` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_2` | `GainMatrix.Gain_9_2` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_3` | `GainMatrix.Gain_9_3` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_4` | `GainMatrix.Gain_9_4` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_5` | `GainMatrix.Gain_9_5` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_6` | `GainMatrix.Gain_9_6` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_7` | `GainMatrix.Gain_9_7` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_8` | `GainMatrix.Gain_9_8` | — | missing |
| `L0` | `uvi.xml.param.GainMatrix.Gain_9_9` | `GainMatrix.Gain_9_9` | — | missing |
| `L2` | `uvi.xml.param.GarageFuzz.Bypass` | `GarageFuzz.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GarageFuzz.InputGain` | `GarageFuzz.InputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GarageFuzz.Mix` | `GarageFuzz.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GarageFuzz.OutputGain` | `GarageFuzz.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GarageFuzz.Overdrive` | `GarageFuzz.Overdrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GarageFuzz.Oversampling` | `GarageFuzz.Oversampling` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GarageFuzz.Trash` | `GarageFuzz.Trash` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Gate.Attack` | `Gate.Attack` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Gate.Bypass` | `Gate.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Gate.Mix` | `Gate.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Gate.Release` | `Gate.Release` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Gate.Threshold` | `Gate.Threshold` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GateReverb.Bypass` | `GateReverb.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GateReverb.DecayTime` | `GateReverb.DecayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GateReverb.GateTime` | `GateReverb.GateTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GateReverb.HighDamp` | `GateReverb.HighDamp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GateReverb.Mix` | `GateReverb.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GateReverb.PreDelay` | `GateReverb.PreDelay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GateReverb.SyncToHost` | `GateReverb.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.GranularOscillator.BaseNote` | `GranularOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.param.GranularOscillator.Bypass` | `GranularOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.param.GranularOscillator.CoarseTune` | `GranularOscillator.CoarseTune` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.param.GranularOscillator.Density` | `GranularOscillator.Density` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L1` | `uvi.xml.param.GranularOscillator.Direction` | `GranularOscillator.Direction` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.GranularOscillator.FineTune` | `GranularOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.GranularOscillator.Gain` | `GranularOscillator.Gain` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.GranularOscillator.GrainFade` | `GranularOscillator.GrainFade` | — | missing |
| `L2` | `uvi.xml.param.GranularOscillator.GrainSize` | `GranularOscillator.GrainSize` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L0` | `uvi.xml.param.GranularOscillator.GrainSymmetry` | `GranularOscillator.GrainSymmetry` | — | missing |
| `L1` | `uvi.xml.param.GranularOscillator.Jitter` | `GranularOscillator.Jitter` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.GranularOscillator.LoopMode` | `GranularOscillator.LoopMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.GranularOscillator.NoteTracking` | `GranularOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.GranularOscillator.Pitch` | `GranularOscillator.Pitch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.GranularOscillator.PitchCompMode` | `GranularOscillator.PitchCompMode` | — | missing |
| `L0` | `uvi.xml.param.GranularOscillator.PitchVariation` | `GranularOscillator.PitchVariation` | — | missing |
| `L2` | `uvi.xml.param.GranularOscillator.Position` | `GranularOscillator.Position` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L0` | `uvi.xml.param.GranularOscillator.PositionVariation` | `GranularOscillator.PositionVariation` | — | missing |
| `L1` | `uvi.xml.param.GranularOscillator.Speed` | `GranularOscillator.Speed` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.GranularOscillator.Window` | `GranularOscillator.Window` | — | missing |
| `L2` | `uvi.xml.param.Granulizer.Bypass` | `Granulizer.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.CoarseTune` | `Granulizer.CoarseTune` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.Delay` | `Granulizer.Delay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.DelaySpread` | `Granulizer.DelaySpread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.Density` | `Granulizer.Density` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.DensityCompensation` | `Granulizer.DensityCompensation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.DetuneSpread` | `Granulizer.DetuneSpread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.Direction` | `Granulizer.Direction` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.Feedback` | `Granulizer.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.FineTune` | `Granulizer.FineTune` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.Jitter` | `Granulizer.Jitter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.Mix` | `Granulizer.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Granulizer.Period` | `Granulizer.Period` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandCoarse1` | `HarmonicResonators.BandCoarse1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandCoarse2` | `HarmonicResonators.BandCoarse2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandCoarse3` | `HarmonicResonators.BandCoarse3` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandCoarse4` | `HarmonicResonators.BandCoarse4` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.HarmonicResonators.BandCoarse5` | `HarmonicResonators.BandCoarse5` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandCoarse6` | `HarmonicResonators.BandCoarse6` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandCoupling1` | `HarmonicResonators.BandCoupling1` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandCoupling2` | `HarmonicResonators.BandCoupling2` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandCoupling3` | `HarmonicResonators.BandCoupling3` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandCoupling4` | `HarmonicResonators.BandCoupling4` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandCoupling5` | `HarmonicResonators.BandCoupling5` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandCoupling6` | `HarmonicResonators.BandCoupling6` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonators.BandEnable1` | `HarmonicResonators.BandEnable1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandEnable2` | `HarmonicResonators.BandEnable2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandEnable3` | `HarmonicResonators.BandEnable3` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandEnable4` | `HarmonicResonators.BandEnable4` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.HarmonicResonators.BandEnable5` | `HarmonicResonators.BandEnable5` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandEnable6` | `HarmonicResonators.BandEnable6` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonators.BandFine1` | `HarmonicResonators.BandFine1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandFine2` | `HarmonicResonators.BandFine2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandFine3` | `HarmonicResonators.BandFine3` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandFine4` | `HarmonicResonators.BandFine4` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.HarmonicResonators.BandFine5` | `HarmonicResonators.BandFine5` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandFine6` | `HarmonicResonators.BandFine6` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonators.BandGain1` | `HarmonicResonators.BandGain1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandGain2` | `HarmonicResonators.BandGain2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandGain3` | `HarmonicResonators.BandGain3` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.BandGain4` | `HarmonicResonators.BandGain4` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.HarmonicResonators.BandGain5` | `HarmonicResonators.BandGain5` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonators.BandGain6` | `HarmonicResonators.BandGain6` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonators.Bypass` | `HarmonicResonators.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.HarmonicResonators.CouplingMode` | `HarmonicResonators.CouplingMode` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonators.Decay` | `HarmonicResonators.Decay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.HarmonicResonators.DecayScaling` | `HarmonicResonators.DecayScaling` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonators.Gain` | `HarmonicResonators.Gain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.HarmonicResonators.KeyTracking` | `HarmonicResonators.KeyTracking` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonators.Mix` | `HarmonicResonators.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.ModDepth` | `HarmonicResonators.ModDepth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.Note` | `HarmonicResonators.Note` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonators.Tone` | `HarmonicResonators.Tone` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.AttackTime` | `HarmonicResonatorsOscillator.AttackTime` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoarse1` | `HarmonicResonatorsOscillator.BandCoarse1` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoarse2` | `HarmonicResonatorsOscillator.BandCoarse2` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoarse3` | `HarmonicResonatorsOscillator.BandCoarse3` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoarse4` | `HarmonicResonatorsOscillator.BandCoarse4` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoarse5` | `HarmonicResonatorsOscillator.BandCoarse5` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoarse6` | `HarmonicResonatorsOscillator.BandCoarse6` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoupling1` | `HarmonicResonatorsOscillator.BandCoupling1` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoupling2` | `HarmonicResonatorsOscillator.BandCoupling2` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoupling3` | `HarmonicResonatorsOscillator.BandCoupling3` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoupling4` | `HarmonicResonatorsOscillator.BandCoupling4` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoupling5` | `HarmonicResonatorsOscillator.BandCoupling5` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandCoupling6` | `HarmonicResonatorsOscillator.BandCoupling6` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.BandEnable1` | `HarmonicResonatorsOscillator.BandEnable1` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandEnable2` | `HarmonicResonatorsOscillator.BandEnable2` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandEnable3` | `HarmonicResonatorsOscillator.BandEnable3` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandEnable4` | `HarmonicResonatorsOscillator.BandEnable4` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandEnable5` | `HarmonicResonatorsOscillator.BandEnable5` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandEnable6` | `HarmonicResonatorsOscillator.BandEnable6` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandFine1` | `HarmonicResonatorsOscillator.BandFine1` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandFine2` | `HarmonicResonatorsOscillator.BandFine2` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandFine3` | `HarmonicResonatorsOscillator.BandFine3` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandFine4` | `HarmonicResonatorsOscillator.BandFine4` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandFine5` | `HarmonicResonatorsOscillator.BandFine5` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandFine6` | `HarmonicResonatorsOscillator.BandFine6` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.BandGain1` | `HarmonicResonatorsOscillator.BandGain1` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandGain2` | `HarmonicResonatorsOscillator.BandGain2` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandGain3` | `HarmonicResonatorsOscillator.BandGain3` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BandGain4` | `HarmonicResonatorsOscillator.BandGain4` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandGain5` | `HarmonicResonatorsOscillator.BandGain5` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.BandGain6` | `HarmonicResonatorsOscillator.BandGain6` | — | missing |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.BaseNote` | `HarmonicResonatorsOscillator.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.Bypass` | `HarmonicResonatorsOscillator.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.CoarseTune` | `HarmonicResonatorsOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.CouplingMode` | `HarmonicResonatorsOscillator.CouplingMode` | — | missing |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.Decay` | `HarmonicResonatorsOscillator.Decay` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.DecayScaling` | `HarmonicResonatorsOscillator.DecayScaling` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.DecayTime` | `HarmonicResonatorsOscillator.DecayTime` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.FineTune` | `HarmonicResonatorsOscillator.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.Gain` | `HarmonicResonatorsOscillator.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.GainNoise` | `HarmonicResonatorsOscillator.GainNoise` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.GainTexture` | `HarmonicResonatorsOscillator.GainTexture` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.GainTransient` | `HarmonicResonatorsOscillator.GainTransient` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.HoldTime` | `HarmonicResonatorsOscillator.HoldTime` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.Mix` | `HarmonicResonatorsOscillator.Mix` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.ModDepth` | `HarmonicResonatorsOscillator.ModDepth` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.NoiseCutoff` | `HarmonicResonatorsOscillator.NoiseCutoff` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.NoiseDensity` | `HarmonicResonatorsOscillator.NoiseDensity` | — | missing |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.NoiseOnOff` | `HarmonicResonatorsOscillator.NoiseOnOff` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.NoteTracking` | `HarmonicResonatorsOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.Pitch` | `HarmonicResonatorsOscillator.Pitch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.PitchTexture` | `HarmonicResonatorsOscillator.PitchTexture` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.PitchTransient` | `HarmonicResonatorsOscillator.PitchTransient` | — | missing |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.RandomStartDepth` | `HarmonicResonatorsOscillator.RandomStartDepth` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.HarmonicResonatorsOscillator.SampleStart` | `HarmonicResonatorsOscillator.SampleStart` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.TextureKeyFollow` | `HarmonicResonatorsOscillator.TextureKeyFollow` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.TextureOnOff` | `HarmonicResonatorsOscillator.TextureOnOff` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.Tilt` | `HarmonicResonatorsOscillator.Tilt` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.TiltFreq` | `HarmonicResonatorsOscillator.TiltFreq` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.Tone` | `HarmonicResonatorsOscillator.Tone` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.TransientKeyFollow` | `HarmonicResonatorsOscillator.TransientKeyFollow` | — | missing |
| `L0` | `uvi.xml.param.HarmonicResonatorsOscillator.TransientOnOff` | `HarmonicResonatorsOscillator.TransientOnOff` | — | missing |
| `L2` | `uvi.xml.param.HarmonicResonatorsOscillator.Width` | `HarmonicResonatorsOscillator.Width` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Harmonizer.Bypass` | `Harmonizer.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Detune0` | `Harmonizer.Detune0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Detune1` | `Harmonizer.Detune1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Detune2` | `Harmonizer.Detune2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Detune3` | `Harmonizer.Detune3` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Detune4` | `Harmonizer.Detune4` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Enabled0` | `Harmonizer.Enabled0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Enabled1` | `Harmonizer.Enabled1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Enabled2` | `Harmonizer.Enabled2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Enabled3` | `Harmonizer.Enabled3` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Enabled4` | `Harmonizer.Enabled4` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Gain0` | `Harmonizer.Gain0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Gain1` | `Harmonizer.Gain1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Gain2` | `Harmonizer.Gain2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Gain3` | `Harmonizer.Gain3` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.Gain4` | `Harmonizer.Gain4` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Harmonizer.GrainSize` | `Harmonizer.GrainSize` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HighpassFilterRL.Bypass` | `HighpassFilterRL.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HighpassFilterRL.Drive` | `HighpassFilterRL.Drive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HighpassFilterRL.HighPass` | `HighpassFilterRL.HighPass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HighpassFilterRL.Inductor` | `HighpassFilterRL.Inductor` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HighpassFilterRL.InputGain` | `HighpassFilterRL.InputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HighpassFilterRL.Model` | `HighpassFilterRL.Model` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.HighpassFilterRL.OutputGain` | `HighpassFilterRL.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.HyperSaw.BaseNote` | `HyperSaw.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HyperSaw.Blend` | `HyperSaw.Blend` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HyperSaw.Bypass` | `HyperSaw.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HyperSaw.CoarseTune` | `HyperSaw.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HyperSaw.Detune` | `HyperSaw.Detune` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HyperSaw.DetuneCurve` | `HyperSaw.DetuneCurve` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HyperSaw.DetuneKeyTrack` | `HyperSaw.DetuneKeyTrack` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HyperSaw.FineTune` | `HyperSaw.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HyperSaw.Gain` | `HyperSaw.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HyperSaw.ModDepth` | `HyperSaw.ModDepth` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HyperSaw.ModSpeed` | `HyperSaw.ModSpeed` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HyperSaw.NoteTracking` | `HyperSaw.NoteTracking` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HyperSaw.NumOscs` | `HyperSaw.NumOscs` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HyperSaw.OscMode` | `HyperSaw.OscMode` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HyperSaw.PanSpread` | `HyperSaw.PanSpread` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.HyperSaw.PhaseSpread` | `HyperSaw.PhaseSpread` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.HyperSaw.Pitch` | `HyperSaw.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.HyperSaw.StackMode` | `HyperSaw.StackMode` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.IIRLFOFilter.Bypass` | `IIRLFOFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.IIRLFOFilter.Freq` | `IIRLFOFilter.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.IIRLFOFilter.KeyTracking` | `IIRLFOFilter.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.IIRLFOFilter.Q` | `IIRLFOFilter.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.InterpolationRandom.Bipolar` | `InterpolationRandom.Bipolar` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.InterpolationRandom.Bypass` | `InterpolationRandom.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.InterpolationRandom.Depth` | `InterpolationRandom.Depth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L0` | `uvi.xml.param.InterpolationRandom.RandomStart` | `InterpolationRandom.RandomStart` | — | missing |
| `L2` | `uvi.xml.param.InterpolationRandom.Rate` | `InterpolationRandom.Rate` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L1` | `uvi.xml.param.InterpolationRandom.TriggerMode` | `InterpolationRandom.TriggerMode` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.JCMAmp.Bass` | `JCMAmp.Bass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.JCMAmp.Bypass` | `JCMAmp.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.JCMAmp.Drive` | `JCMAmp.Drive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.JCMAmp.InputVoltage` | `JCMAmp.InputVoltage` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.JCMAmp.Middle` | `JCMAmp.Middle` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.JCMAmp.OutputGain` | `JCMAmp.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.JCMAmp.Treble` | `JCMAmp.Treble` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Keygroup.Bypass` | `Keygroup.Bypass` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_per_channel_sustain_cc121_cc123_and_engine_reset_proof` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.Keygroup.BypassInsertFX` | `Keygroup.BypassInsertFX` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Keygroup.ExclusiveGroup` | `Keygroup.ExclusiveGroup` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.Keygroup.FXPostGain` | `Keygroup.FXPostGain` | — | missing |
| `L1` | `uvi.xml.param.Keygroup.FadeCurve` | `Keygroup.FadeCurve` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Keygroup.Gain` | `Keygroup.Gain` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_parameter_value_string_paths_and_wildcards_drive_multi_layer_audio_and_coalesce_changed` (`0287fce2c6`) |
| `L2` | `uvi.xml.param.Keygroup.HighKey` | `Keygroup.HighKey` | — | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L1` | `uvi.xml.param.Keygroup.HighKeyFade` | `Keygroup.HighKeyFade` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Keygroup.HighVelocity` | `Keygroup.HighVelocity` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_per_channel_sustain_cc121_cc123_and_engine_reset_proof` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.Keygroup.HighVelocityFade` | `Keygroup.HighVelocityFade` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Keygroup.LatchTrigger` | `Keygroup.LatchTrigger` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Keygroup.LowKey` | `Keygroup.LowKey` | — | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L1` | `uvi.xml.param.Keygroup.LowKeyFade` | `Keygroup.LowKeyFade` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Keygroup.LowVelocity` | `Keygroup.LowVelocity` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_per_channel_sustain_cc121_cc123_and_engine_reset_proof` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.Keygroup.LowVelocityFade` | `Keygroup.LowVelocityFade` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Keygroup.Pan` | `Keygroup.Pan` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_parameter_value_string_paths_and_wildcards_drive_multi_layer_audio_and_coalesce_changed` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.Keygroup.PanLaw` | `Keygroup.PanLaw` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Keygroup.TriggerMode` | `Keygroup.TriggerMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Keygroup.TriggerRule` | `Keygroup.TriggerRule` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Keygroup.TriggerSync` | `Keygroup.TriggerSync` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.LA2A.Bypass` | `LA2A.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.Compression` | `LA2A.Compression` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.External` | `LA2A.External` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.InputGain` | `LA2A.InputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.Limiter` | `LA2A.Limiter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.LinkMode` | `LA2A.LinkMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.Makeup` | `LA2A.Makeup` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.MakeupDrive` | `LA2A.MakeupDrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.Mix` | `LA2A.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.OptoType` | `LA2A.OptoType` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.Presence` | `LA2A.Presence` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.Responsiveness` | `LA2A.Responsiveness` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.Treble` | `LA2A.Treble` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.Tube` | `LA2A.Tube` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LA2A.VU` | `LA2A.VU` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LFO.Bipolar` | `LFO.Bipolar` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LFO.Bypass` | `LFO.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LFO.DelayTime` | `LFO.DelayTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LFO.Depth` | `LFO.Depth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LFO.Freq` | `LFO.Freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L1` | `uvi.xml.param.LFO.ManualTrigger` | `LFO.ManualTrigger` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.LFO.Phase` | `LFO.Phase` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LFO.Retrigger` | `LFO.Retrigger` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LFO.RiseTime` | `LFO.RiseTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LFO.Smooth` | `LFO.Smooth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LFO.SyncToHost` | `LFO.SyncToHost` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LFO.WaveFormType` | `LFO.WaveFormType` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Layer.Bypass` | `Layer.Bypass` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_per_channel_sustain_cc121_cc123_and_engine_reset_proof` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.Layer.BypassInsertFX` | `Layer.BypassInsertFX` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Layer.CustomPolyphony` | `Layer.CustomPolyphony` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Layer.Gain` | `Layer.Gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Layer.HighKey` | `Layer.HighKey` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Layer.LowKey` | `Layer.LowKey` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Layer.MidiMute` | `Layer.MidiMute` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Layer.Mute` | `Layer.Mute` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_per_channel_sustain_cc121_cc123_and_engine_reset_proof` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.Layer.NumVoicesPerNote` | `Layer.NumVoicesPerNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Layer.Pan` | `Layer.Pan` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Layer.PanLaw` | `Layer.PanLaw` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Layer.PlayMode` | `Layer.PlayMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Layer.PortamentoCurve` | `Layer.PortamentoCurve` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Layer.PortamentoMode` | `Layer.PortamentoMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Layer.PortamentoTime` | `Layer.PortamentoTime` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Layer.Solo` | `Layer.Solo` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Layer.VelocityCurve` | `Layer.VelocityCurve` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.Layer.VoiceCount` | `Layer.VoiceCount` | — | missing |
| `L2` | `uvi.xml.param.Limiter.Bypass` | `Limiter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Limiter.Ceiling` | `Limiter.Ceiling` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Limiter.Gain` | `Limiter.Gain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Limiter.Mix` | `Limiter.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Limiter.Release` | `Limiter.Release` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Limiter.Threshold` | `Limiter.Threshold` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.LoopLabOscillator.Attack` | `LoopLabOscillator.Attack` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.LoopLabOscillator.AutoPlay` | `LoopLabOscillator.AutoPlay` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.LoopLabOscillator.AutoSliceExtension` | `LoopLabOscillator.AutoSliceExtension` | — | missing |
| `L2` | `uvi.xml.param.LoopLabOscillator.BaseNote` | `LoopLabOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LoopLabOscillator.Bypass` | `LoopLabOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L1` | `uvi.xml.param.LoopLabOscillator.CoarseTune` | `LoopLabOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.LoopLabOscillator.Decay` | `LoopLabOscillator.Decay` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.LoopLabOscillator.EnableEnvelope` | `LoopLabOscillator.EnableEnvelope` | — | missing |
| `L0` | `uvi.xml.param.LoopLabOscillator.ExtensionTime` | `LoopLabOscillator.ExtensionTime` | — | missing |
| `L1` | `uvi.xml.param.LoopLabOscillator.FineTempoMultiplicator` | `LoopLabOscillator.FineTempoMultiplicator` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.LoopLabOscillator.FineTune` | `LoopLabOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.LoopLabOscillator.Gain` | `LoopLabOscillator.Gain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.LoopLabOscillator.Hold` | `LoopLabOscillator.Hold` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.LoopLabOscillator.NoteTracking` | `LoopLabOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.LoopLabOscillator.Pitch` | `LoopLabOscillator.Pitch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.LoopLabOscillator.Playing` | `LoopLabOscillator.Playing` | — | missing |
| `L1` | `uvi.xml.param.LoopLabOscillator.SampleStartMillisecond` | `LoopLabOscillator.SampleStartMillisecond` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.LoopLabOscillator.SliceExtension` | `LoopLabOscillator.SliceExtension` | — | missing |
| `L0` | `uvi.xml.param.LoopLabOscillator.SliceStart` | `LoopLabOscillator.SliceStart` | — | missing |
| `L1` | `uvi.xml.param.LoopLabOscillator.Sustain` | `LoopLabOscillator.Sustain` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.LoopLabOscillator.SyncMode` | `LoopLabOscillator.SyncMode` | — | missing |
| `L0` | `uvi.xml.param.LoopLabOscillator.Tempo` | `LoopLabOscillator.Tempo` | — | missing |
| `L2` | `uvi.xml.param.LoopLabOscillator.TempoMultiplicator` | `LoopLabOscillator.TempoMultiplicator` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.param.LoudnessMeter.Bypass` | `LoudnessMeter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LowpassGateFX.AutoGate` | `LowpassGateFX.AutoGate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LowpassGateFX.Bypass` | `LowpassGateFX.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LowpassGateFX.FilterMode` | `LowpassGateFX.FilterMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LowpassGateFX.Gate` | `LowpassGateFX.Gate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LowpassGateFX.Resonance` | `LowpassGateFX.Resonance` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LowpassGateFX.Sensitivity` | `LowpassGateFX.Sensitivity` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.LowpassGateFX.VelocityToGate` | `LowpassGateFX.VelocityToGate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MS20.Bypass` | `MS20.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ms20_cutoff_and_morph_spectral_delta` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MS20.Freq` | `MS20.Freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ms20_cutoff_and_morph_spectral_delta` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MS20.KeyTracking` | `MS20.KeyTracking` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ms20_cutoff_and_morph_spectral_delta` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MS20.Morph` | `MS20.Morph` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ms20_cutoff_and_morph_spectral_delta` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MS20.Q` | `MS20.Q` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ms20_cutoff_and_morph_spectral_delta` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MS20.ReferenceVoltage` | `MS20.ReferenceVoltage` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ms20_cutoff_and_morph_spectral_delta` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MS20.ResonanceTrim` | `MS20.ResonanceTrim` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_ms20_cutoff_and_morph_spectral_delta` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MS20Dual.Bypass` | `MS20Dual.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MS20Dual.Freq` | `MS20Dual.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MS20Dual.FreqHP` | `MS20Dual.FreqHP` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MS20Dual.KeyTracking` | `MS20Dual.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MS20Dual.Q` | `MS20Dual.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MS20Dual.Q_HP` | `MS20Dual.Q_HP` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MS20Dual.ReferenceVoltage` | `MS20Dual.ReferenceVoltage` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MS20Dual.ResonanceTrim` | `MS20Dual.ResonanceTrim` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Maximizer.Attack` | `Maximizer.Attack` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Maximizer.Bypass` | `Maximizer.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Maximizer.Ceiling` | `Maximizer.Ceiling` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Maximizer.CeilingMode` | `Maximizer.CeilingMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Maximizer.Knee` | `Maximizer.Knee` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Maximizer.Lookahead` | `Maximizer.Lookahead` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Maximizer.Release` | `Maximizer.Release` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Maximizer.ReleaseBlend` | `Maximizer.ReleaseBlend` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Maximizer.SlewRate` | `Maximizer.SlewRate` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Maximizer.Threshold` | `Maximizer.Threshold` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_diode_clipper_dual_delay_and_maximizer` (`4f10c20045`) |
| `L0` | `uvi.xml.param.Maximizer.TruePeak` | `Maximizer.TruePeak` | — | missing |
| `L2` | `uvi.xml.param.MicroTuner.Bypass` | `MicroTuner.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MidiOut.Bypass` | `MidiOut.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MidiOut.MidiChannel` | `MidiOut.MidiChannel` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MidiPlayer.AutoPlay` | `MidiPlayer.AutoPlay` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MidiPlayer.BaseNote` | `MidiPlayer.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MidiPlayer.Bypass` | `MidiPlayer.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass0` | `MidiPlayer.ChannelBypass0` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass1` | `MidiPlayer.ChannelBypass1` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass10` | `MidiPlayer.ChannelBypass10` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass11` | `MidiPlayer.ChannelBypass11` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass12` | `MidiPlayer.ChannelBypass12` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass13` | `MidiPlayer.ChannelBypass13` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass14` | `MidiPlayer.ChannelBypass14` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass15` | `MidiPlayer.ChannelBypass15` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass2` | `MidiPlayer.ChannelBypass2` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass3` | `MidiPlayer.ChannelBypass3` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass4` | `MidiPlayer.ChannelBypass4` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass5` | `MidiPlayer.ChannelBypass5` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass6` | `MidiPlayer.ChannelBypass6` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass7` | `MidiPlayer.ChannelBypass7` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass8` | `MidiPlayer.ChannelBypass8` | — | missing |
| `L0` | `uvi.xml.param.MidiPlayer.ChannelBypass9` | `MidiPlayer.ChannelBypass9` | — | missing |
| `L2` | `uvi.xml.param.MidiPlayer.Loop` | `MidiPlayer.Loop` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MidiPlayer.Transpose` | `MidiPlayer.Transpose` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MinBlepGenerator.BaseNote` | `MinBlepGenerator.BaseNote` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.MinBlepGenerator.Bypass` | `MinBlepGenerator.Bypass` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGenerator.CoarseTune` | `MinBlepGenerator.CoarseTune` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MinBlepGenerator.DetuneMode` | `MinBlepGenerator.DetuneMode` | — | missing |
| `L1` | `uvi.xml.param.MinBlepGenerator.FineTune` | `MinBlepGenerator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGenerator.Gain` | `MinBlepGenerator.Gain` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MinBlepGenerator.HardSync` | `MinBlepGenerator.HardSync` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGenerator.HardSyncShift` | `MinBlepGenerator.HardSyncShift` | — | missing |
| `L1` | `uvi.xml.param.MinBlepGenerator.MultiOscSpread` | `MinBlepGenerator.MultiOscSpread` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGenerator.NoteTracking` | `MinBlepGenerator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGenerator.NumOscillators` | `MinBlepGenerator.NumOscillators` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGenerator.PhaseSpread` | `MinBlepGenerator.PhaseSpread` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGenerator.Pitch` | `MinBlepGenerator.Pitch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MinBlepGenerator.Polarity` | `MinBlepGenerator.Polarity` | — | missing |
| `L1` | `uvi.xml.param.MinBlepGenerator.Pwm` | `MinBlepGenerator.Pwm` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGenerator.StartPhase` | `MinBlepGenerator.StartPhase` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGenerator.Stereo` | `MinBlepGenerator.Stereo` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGenerator.StereoSpread` | `MinBlepGenerator.StereoSpread` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MinBlepGenerator.StereoSpreadMode` | `MinBlepGenerator.StereoSpreadMode` | — | missing |
| `L2` | `uvi.xml.param.MinBlepGenerator.Waveform` | `MinBlepGenerator.Waveform` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MinBlepGeneratorStack.BaseNote` | `MinBlepGeneratorStack.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MinBlepGeneratorStack.Bypass` | `MinBlepGeneratorStack.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Bypass1` | `MinBlepGeneratorStack.Bypass1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Bypass2` | `MinBlepGeneratorStack.Bypass2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Bypass3` | `MinBlepGeneratorStack.Bypass3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Bypass4` | `MinBlepGeneratorStack.Bypass4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Bypass5` | `MinBlepGeneratorStack.Bypass5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Bypass6` | `MinBlepGeneratorStack.Bypass6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Bypass7` | `MinBlepGeneratorStack.Bypass7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Bypass8` | `MinBlepGeneratorStack.Bypass8` | — | missing |
| `L1` | `uvi.xml.param.MinBlepGeneratorStack.CoarseTune` | `MinBlepGeneratorStack.CoarseTune` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.CoarseTune1` | `MinBlepGeneratorStack.CoarseTune1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.CoarseTune2` | `MinBlepGeneratorStack.CoarseTune2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.CoarseTune3` | `MinBlepGeneratorStack.CoarseTune3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.CoarseTune4` | `MinBlepGeneratorStack.CoarseTune4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.CoarseTune5` | `MinBlepGeneratorStack.CoarseTune5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.CoarseTune6` | `MinBlepGeneratorStack.CoarseTune6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.CoarseTune7` | `MinBlepGeneratorStack.CoarseTune7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.CoarseTune8` | `MinBlepGeneratorStack.CoarseTune8` | — | missing |
| `L1` | `uvi.xml.param.MinBlepGeneratorStack.FineTune` | `MinBlepGeneratorStack.FineTune` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FineTune1` | `MinBlepGeneratorStack.FineTune1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FineTune2` | `MinBlepGeneratorStack.FineTune2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FineTune3` | `MinBlepGeneratorStack.FineTune3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FineTune4` | `MinBlepGeneratorStack.FineTune4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FineTune5` | `MinBlepGeneratorStack.FineTune5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FineTune6` | `MinBlepGeneratorStack.FineTune6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FineTune7` | `MinBlepGeneratorStack.FineTune7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FineTune8` | `MinBlepGeneratorStack.FineTune8` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FreeRunning1` | `MinBlepGeneratorStack.FreeRunning1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FreeRunning2` | `MinBlepGeneratorStack.FreeRunning2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FreeRunning3` | `MinBlepGeneratorStack.FreeRunning3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FreeRunning4` | `MinBlepGeneratorStack.FreeRunning4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FreeRunning5` | `MinBlepGeneratorStack.FreeRunning5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FreeRunning6` | `MinBlepGeneratorStack.FreeRunning6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FreeRunning7` | `MinBlepGeneratorStack.FreeRunning7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.FreeRunning8` | `MinBlepGeneratorStack.FreeRunning8` | — | missing |
| `L1` | `uvi.xml.param.MinBlepGeneratorStack.Gain` | `MinBlepGeneratorStack.Gain` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.MinBlepGeneratorStack.Gain1` | `MinBlepGeneratorStack.Gain1` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MinBlepGeneratorStack.Gain2` | `MinBlepGeneratorStack.Gain2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L1` | `uvi.xml.param.MinBlepGeneratorStack.Gain3` | `MinBlepGeneratorStack.Gain3` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGeneratorStack.Gain4` | `MinBlepGeneratorStack.Gain4` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Gain5` | `MinBlepGeneratorStack.Gain5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Gain6` | `MinBlepGeneratorStack.Gain6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Gain7` | `MinBlepGeneratorStack.Gain7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Gain8` | `MinBlepGeneratorStack.Gain8` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.InvPhase1` | `MinBlepGeneratorStack.InvPhase1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.InvPhase2` | `MinBlepGeneratorStack.InvPhase2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.InvPhase3` | `MinBlepGeneratorStack.InvPhase3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.InvPhase4` | `MinBlepGeneratorStack.InvPhase4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.InvPhase5` | `MinBlepGeneratorStack.InvPhase5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.InvPhase6` | `MinBlepGeneratorStack.InvPhase6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.InvPhase7` | `MinBlepGeneratorStack.InvPhase7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.InvPhase8` | `MinBlepGeneratorStack.InvPhase8` | — | missing |
| `L1` | `uvi.xml.param.MinBlepGeneratorStack.NoteTracking` | `MinBlepGeneratorStack.NoteTracking` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Octave1` | `MinBlepGeneratorStack.Octave1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Octave2` | `MinBlepGeneratorStack.Octave2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Octave3` | `MinBlepGeneratorStack.Octave3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Octave4` | `MinBlepGeneratorStack.Octave4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Octave5` | `MinBlepGeneratorStack.Octave5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Octave6` | `MinBlepGeneratorStack.Octave6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Octave7` | `MinBlepGeneratorStack.Octave7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Octave8` | `MinBlepGeneratorStack.Octave8` | — | missing |
| `L2` | `uvi.xml.param.MinBlepGeneratorStack.Pan1` | `MinBlepGeneratorStack.Pan1` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MinBlepGeneratorStack.Pan2` | `MinBlepGeneratorStack.Pan2` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drum_bassdrum_and_minblep_stack` (`4f10c20045`) |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pan3` | `MinBlepGeneratorStack.Pan3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pan4` | `MinBlepGeneratorStack.Pan4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pan5` | `MinBlepGeneratorStack.Pan5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pan6` | `MinBlepGeneratorStack.Pan6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pan7` | `MinBlepGeneratorStack.Pan7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pan8` | `MinBlepGeneratorStack.Pan8` | — | missing |
| `L1` | `uvi.xml.param.MinBlepGeneratorStack.Pitch` | `MinBlepGeneratorStack.Pitch` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGeneratorStack.Pitch1` | `MinBlepGeneratorStack.Pitch1` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MinBlepGeneratorStack.Pitch2` | `MinBlepGeneratorStack.Pitch2` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pitch3` | `MinBlepGeneratorStack.Pitch3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pitch4` | `MinBlepGeneratorStack.Pitch4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pitch5` | `MinBlepGeneratorStack.Pitch5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pitch6` | `MinBlepGeneratorStack.Pitch6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pitch7` | `MinBlepGeneratorStack.Pitch7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pitch8` | `MinBlepGeneratorStack.Pitch8` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pwm1` | `MinBlepGeneratorStack.Pwm1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pwm2` | `MinBlepGeneratorStack.Pwm2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pwm3` | `MinBlepGeneratorStack.Pwm3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pwm4` | `MinBlepGeneratorStack.Pwm4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pwm5` | `MinBlepGeneratorStack.Pwm5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pwm6` | `MinBlepGeneratorStack.Pwm6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pwm7` | `MinBlepGeneratorStack.Pwm7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Pwm8` | `MinBlepGeneratorStack.Pwm8` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.StartPhase1` | `MinBlepGeneratorStack.StartPhase1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.StartPhase2` | `MinBlepGeneratorStack.StartPhase2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.StartPhase3` | `MinBlepGeneratorStack.StartPhase3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.StartPhase4` | `MinBlepGeneratorStack.StartPhase4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.StartPhase5` | `MinBlepGeneratorStack.StartPhase5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.StartPhase6` | `MinBlepGeneratorStack.StartPhase6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.StartPhase7` | `MinBlepGeneratorStack.StartPhase7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.StartPhase8` | `MinBlepGeneratorStack.StartPhase8` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.SyncMode1` | `MinBlepGeneratorStack.SyncMode1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.SyncMode2` | `MinBlepGeneratorStack.SyncMode2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.SyncMode3` | `MinBlepGeneratorStack.SyncMode3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.SyncMode4` | `MinBlepGeneratorStack.SyncMode4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.SyncMode5` | `MinBlepGeneratorStack.SyncMode5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.SyncMode6` | `MinBlepGeneratorStack.SyncMode6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.SyncMode7` | `MinBlepGeneratorStack.SyncMode7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.SyncMode8` | `MinBlepGeneratorStack.SyncMode8` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Waveform1` | `MinBlepGeneratorStack.Waveform1` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Waveform2` | `MinBlepGeneratorStack.Waveform2` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Waveform3` | `MinBlepGeneratorStack.Waveform3` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Waveform4` | `MinBlepGeneratorStack.Waveform4` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Waveform5` | `MinBlepGeneratorStack.Waveform5` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Waveform6` | `MinBlepGeneratorStack.Waveform6` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Waveform7` | `MinBlepGeneratorStack.Waveform7` | — | missing |
| `L0` | `uvi.xml.param.MinBlepGeneratorStack.Waveform8` | `MinBlepGeneratorStack.Waveform8` | — | missing |
| `L2` | `uvi.xml.param.MoogFilter.Bypass` | `MoogFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogFilter.Freq` | `MoogFilter.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogFilter.KeyTracking` | `MoogFilter.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogFilter.Q` | `MoogFilter.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.Algorithm` | `MoogLadder.Algorithm` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.Bypass` | `MoogLadder.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.Freq` | `MoogLadder.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.GainCompensation` | `MoogLadder.GainCompensation` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.KeyTracking` | `MoogLadder.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.Oversampling` | `MoogLadder.Oversampling` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.OversamplingType` | `MoogLadder.OversamplingType` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.Q` | `MoogLadder.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.ResonanceTrim` | `MoogLadder.ResonanceTrim` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.MoogLadder.VoltageRef` | `MoogLadder.VoltageRef` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.MultiEnvelope.Bipolar` | `MultiEnvelope.Bipolar` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.MultiEnvelope.Bypass` | `MultiEnvelope.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L0` | `uvi.xml.param.MultiEnvelope.NoteOffRetrigger` | `MultiEnvelope.NoteOffRetrigger` | — | missing |
| `L2` | `uvi.xml.param.MultiEnvelope.NumSteps` | `MultiEnvelope.NumSteps` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L1` | `uvi.xml.param.MultiEnvelope.Retrigger` | `MultiEnvelope.Retrigger` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiEnvelope.Smooth` | `MultiEnvelope.Smooth` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.MultiEnvelope.Speed` | `MultiEnvelope.Speed` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_analog_adsr_multi_envelope_and_data_envelope` (`4f10c20045`) |
| `L1` | `uvi.xml.param.MultiEnvelope.SyncToHost` | `MultiEnvelope.SyncToHost` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiEnvelope.VelocityAmount` | `MultiEnvelope.VelocityAmount` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiEnvelope.VelocitySens` | `MultiEnvelope.VelocitySens` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.MultiGrainOscillator.BaseNote` | `MultiGrainOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiGrainOscillator.Bypass` | `MultiGrainOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiGrainOscillator.CoarseTune` | `MultiGrainOscillator.CoarseTune` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiGrainOscillator.Density` | `MultiGrainOscillator.Density` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L1` | `uvi.xml.param.MultiGrainOscillator.Detune` | `MultiGrainOscillator.Detune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiGrainOscillator.Direction` | `MultiGrainOscillator.Direction` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MultiGrainOscillator.DurationVariation` | `MultiGrainOscillator.DurationVariation` | — | missing |
| `L1` | `uvi.xml.param.MultiGrainOscillator.FineTune` | `MultiGrainOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiGrainOscillator.Gain` | `MultiGrainOscillator.Gain` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MultiGrainOscillator.GrainFade` | `MultiGrainOscillator.GrainFade` | — | missing |
| `L2` | `uvi.xml.param.MultiGrainOscillator.GrainSize` | `MultiGrainOscillator.GrainSize` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L0` | `uvi.xml.param.MultiGrainOscillator.GrainSymmetry` | `MultiGrainOscillator.GrainSymmetry` | — | missing |
| `L1` | `uvi.xml.param.MultiGrainOscillator.Jitter` | `MultiGrainOscillator.Jitter` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiGrainOscillator.LoopMode` | `MultiGrainOscillator.LoopMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiGrainOscillator.NoteTracking` | `MultiGrainOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiGrainOscillator.NumVoices` | `MultiGrainOscillator.NumVoices` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiGrainOscillator.Pitch` | `MultiGrainOscillator.Pitch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MultiGrainOscillator.PitchCompMode` | `MultiGrainOscillator.PitchCompMode` | — | missing |
| `L0` | `uvi.xml.param.MultiGrainOscillator.PitchVariation` | `MultiGrainOscillator.PitchVariation` | — | missing |
| `L2` | `uvi.xml.param.MultiGrainOscillator.Position` | `MultiGrainOscillator.Position` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L0` | `uvi.xml.param.MultiGrainOscillator.PositionSpread` | `MultiGrainOscillator.PositionSpread` | — | missing |
| `L0` | `uvi.xml.param.MultiGrainOscillator.PositionVariation` | `MultiGrainOscillator.PositionVariation` | — | missing |
| `L1` | `uvi.xml.param.MultiGrainOscillator.Reverse` | `MultiGrainOscillator.Reverse` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiGrainOscillator.Speed` | `MultiGrainOscillator.Speed` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiGrainOscillator.TimeSpread` | `MultiGrainOscillator.TimeSpread` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.MultiGrainOscillator.Window` | `MultiGrainOscillator.Window` | — | missing |
| `L2` | `uvi.xml.param.MultiLFO.Bipolar` | `MultiLFO.Bipolar` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.Bypass` | `MultiLFO.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.Depth` | `MultiLFO.Depth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.Freq` | `MultiLFO.Freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L1` | `uvi.xml.param.MultiLFO.Invert` | `MultiLFO.Invert` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.MultiLFO.ManualTrigger` | `MultiLFO.ManualTrigger` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.MultiLFO.NoiseDepth` | `MultiLFO.NoiseDepth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L1` | `uvi.xml.param.MultiLFO.NormalizeOutput` | `MultiLFO.NormalizeOutput` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.MultiLFO.Phase` | `MultiLFO.Phase` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.PulseWidth` | `MultiLFO.PulseWidth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.Retrigger` | `MultiLFO.Retrigger` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.RiseTime` | `MultiLFO.RiseTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.SawDepth` | `MultiLFO.SawDepth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.SineDepth` | `MultiLFO.SineDepth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.Smooth` | `MultiLFO.Smooth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.SquareDepth` | `MultiLFO.SquareDepth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.SyncToHost` | `MultiLFO.SyncToHost` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.MultiLFO.TriangleDepth` | `MultiLFO.TriangleDepth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_lfo_and_multi_lfo_pitch_modulation` (`4f10c20045`) |
| `L0` | `uvi.xml.param.NewGranularOscillator.AutoPeriod` | `NewGranularOscillator.AutoPeriod` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.BandCenter` | `NewGranularOscillator.BandCenter` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.BandLimitGrains` | `NewGranularOscillator.BandLimitGrains` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.BandWidth` | `NewGranularOscillator.BandWidth` | — | missing |
| `L2` | `uvi.xml.param.NewGranularOscillator.BaseNote` | `NewGranularOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L0` | `uvi.xml.param.NewGranularOscillator.BipolarPositionVariation` | `NewGranularOscillator.BipolarPositionVariation` | — | missing |
| `L2` | `uvi.xml.param.NewGranularOscillator.Bypass` | `NewGranularOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L0` | `uvi.xml.param.NewGranularOscillator.CenterGrains` | `NewGranularOscillator.CenterGrains` | — | missing |
| `L2` | `uvi.xml.param.NewGranularOscillator.CoarseTune` | `NewGranularOscillator.CoarseTune` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L2` | `uvi.xml.param.NewGranularOscillator.Density` | `NewGranularOscillator.Density` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L1` | `uvi.xml.param.NewGranularOscillator.Detune` | `NewGranularOscillator.Detune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.Direction` | `NewGranularOscillator.Direction` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.NewGranularOscillator.DurationVariation` | `NewGranularOscillator.DurationVariation` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.EnvelopeMode` | `NewGranularOscillator.EnvelopeMode` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.EnvelopePeakiness` | `NewGranularOscillator.EnvelopePeakiness` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.EnvelopeSymmetry` | `NewGranularOscillator.EnvelopeSymmetry` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.EnvelopeWidth` | `NewGranularOscillator.EnvelopeWidth` | — | missing |
| `L1` | `uvi.xml.param.NewGranularOscillator.FineTune` | `NewGranularOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.FormantShift` | `NewGranularOscillator.FormantShift` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.Gain` | `NewGranularOscillator.Gain` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.NewGranularOscillator.GrainSize` | `NewGranularOscillator.GrainSize` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L0` | `uvi.xml.param.NewGranularOscillator.HeadLoopMode` | `NewGranularOscillator.HeadLoopMode` | — | missing |
| `L1` | `uvi.xml.param.NewGranularOscillator.Jitter` | `NewGranularOscillator.Jitter` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.LinkLoopStart` | `NewGranularOscillator.LinkLoopStart` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.NewGranularOscillator.LoopSize` | `NewGranularOscillator.LoopSize` | — | missing |
| `L1` | `uvi.xml.param.NewGranularOscillator.LoopStart` | `NewGranularOscillator.LoopStart` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.NoteTracking` | `NewGranularOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.NumVoices` | `NewGranularOscillator.NumVoices` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.PanSpread` | `NewGranularOscillator.PanSpread` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.Period` | `NewGranularOscillator.Period` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.Pitch` | `NewGranularOscillator.Pitch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.NewGranularOscillator.PitchCompMode` | `NewGranularOscillator.PitchCompMode` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.PitchVariation` | `NewGranularOscillator.PitchVariation` | — | missing |
| `L2` | `uvi.xml.param.NewGranularOscillator.Position` | `NewGranularOscillator.Position` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_granular_multigrain_and_new_granular_oscillators` (`4f10c20045`) |
| `L0` | `uvi.xml.param.NewGranularOscillator.PositionSpread` | `NewGranularOscillator.PositionSpread` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.PositionVariation` | `NewGranularOscillator.PositionVariation` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.RandomPan` | `NewGranularOscillator.RandomPan` | — | missing |
| `L1` | `uvi.xml.param.NewGranularOscillator.Reverse` | `NewGranularOscillator.Reverse` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.NewGranularOscillator.SchedulingMode` | `NewGranularOscillator.SchedulingMode` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.Skip` | `NewGranularOscillator.Skip` | — | missing |
| `L0` | `uvi.xml.param.NewGranularOscillator.SkipFirstGap` | `NewGranularOscillator.SkipFirstGap` | — | missing |
| `L1` | `uvi.xml.param.NewGranularOscillator.Speed` | `NewGranularOscillator.Speed` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.SyncToHost` | `NewGranularOscillator.SyncToHost` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NewGranularOscillator.TimeSpread` | `NewGranularOscillator.TimeSpread` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.NewGranularOscillator.WrapGrains` | `NewGranularOscillator.WrapGrains` | — | missing |
| `L1` | `uvi.xml.param.NoiseOscillator.BaseNote` | `NoiseOscillator.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.NoiseOscillator.Bypass` | `NoiseOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_noise_oscillator_color_and_stereo` (`4f10c20045`) |
| `L1` | `uvi.xml.param.NoiseOscillator.CoarseTune` | `NoiseOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NoiseOscillator.FineTune` | `NoiseOscillator.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.NoiseOscillator.Gain` | `NoiseOscillator.Gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_noise_oscillator_color_and_stereo` (`4f10c20045`) |
| `L2` | `uvi.xml.param.NoiseOscillator.NoiseType` | `NoiseOscillator.NoiseType` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_noise_oscillator_color_and_stereo` (`4f10c20045`) |
| `L1` | `uvi.xml.param.NoiseOscillator.NoteTracking` | `NoiseOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.NoiseOscillator.Pitch` | `NoiseOscillator.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.NoiseOscillator.Stereo` | `NoiseOscillator.Stereo` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_noise_oscillator_color_and_stereo` (`4f10c20045`) |
| `L1` | `uvi.xml.param.NoiseOscillator.Value` | `NoiseOscillator.Value` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.OmegaOscillator.AdaptiveWindowMillis` | `OmegaOscillator.AdaptiveWindowMillis` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.OmegaOscillator.BaseNote` | `OmegaOscillator.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.OmegaOscillator.Bypass` | `OmegaOscillator.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.OmegaOscillator.CoarseTune` | `OmegaOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.OmegaOscillator.FineTempoMultiplicator` | `OmegaOscillator.FineTempoMultiplicator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.OmegaOscillator.FineTune` | `OmegaOscillator.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.OmegaOscillator.Gain` | `OmegaOscillator.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.OmegaOscillator.Legato` | `OmegaOscillator.Legato` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.OmegaOscillator.NoteTracking` | `OmegaOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.OmegaOscillator.Pitch` | `OmegaOscillator.Pitch` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.OmegaOscillator.SampleStart` | `OmegaOscillator.SampleStart` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.OmegaOscillator.SampleStartMillisecond` | `OmegaOscillator.SampleStartMillisecond` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.OmegaOscillator.SoloMode` | `OmegaOscillator.SoloMode` | — | missing |
| `L1` | `uvi.xml.param.OmegaOscillator.SyncToHost` | `OmegaOscillator.SyncToHost` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.OmegaOscillator.Tempo` | `OmegaOscillator.Tempo` | — | missing |
| `L2` | `uvi.xml.param.OmegaOscillator.TempoMultiplicator` | `OmegaOscillator.TempoMultiplicator` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.OmegaOscillator.TransientSensitivity` | `OmegaOscillator.TransientSensitivity` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.OnePole.Bypass` | `OnePole.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.OnePole.Freq` | `OnePole.Freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.OnePole.KeyTracking` | `OnePole.KeyTracking` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.OnePole.Mode` | `OnePole.Mode` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.OneWayRotarySpeaker.Bypass` | `OneWayRotarySpeaker.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.OneWayRotarySpeaker.Depth` | `OneWayRotarySpeaker.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.OneWayRotarySpeaker.MicDistance` | `OneWayRotarySpeaker.MicDistance` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.OneWayRotarySpeaker.Mix` | `OneWayRotarySpeaker.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.OneWayRotarySpeaker.Speed` | `OneWayRotarySpeaker.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.Organ.BaseNote` | `Organ.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Organ.Bypass` | `Organ.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out` (`4f10c20045`) |
| `L1` | `uvi.xml.param.Organ.CoarseTune` | `Organ.CoarseTune` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.Organ.DrawbarGain0` | `Organ.DrawbarGain0` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarGain1` | `Organ.DrawbarGain1` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarGain2` | `Organ.DrawbarGain2` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarGain3` | `Organ.DrawbarGain3` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarGain4` | `Organ.DrawbarGain4` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarGain5` | `Organ.DrawbarGain5` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarGain6` | `Organ.DrawbarGain6` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarGain7` | `Organ.DrawbarGain7` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarGain8` | `Organ.DrawbarGain8` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarPan0` | `Organ.DrawbarPan0` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarPan1` | `Organ.DrawbarPan1` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarPan2` | `Organ.DrawbarPan2` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarPan3` | `Organ.DrawbarPan3` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarPan4` | `Organ.DrawbarPan4` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarPan5` | `Organ.DrawbarPan5` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarPan6` | `Organ.DrawbarPan6` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarPan7` | `Organ.DrawbarPan7` | — | missing |
| `L0` | `uvi.xml.param.Organ.DrawbarPan8` | `Organ.DrawbarPan8` | — | missing |
| `L0` | `uvi.xml.param.Organ.FastPercussion` | `Organ.FastPercussion` | — | missing |
| `L1` | `uvi.xml.param.Organ.FineTune` | `Organ.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Organ.Gain` | `Organ.Gain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Organ.NoteTracking` | `Organ.NoteTracking` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.Organ.Percussion` | `Organ.Percussion` | — | missing |
| `L0` | `uvi.xml.param.Organ.PercussionHarmonic` | `Organ.PercussionHarmonic` | — | missing |
| `L1` | `uvi.xml.param.Organ.Pitch` | `Organ.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.ParametricEQ.Bypass` | `ParametricEQ.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.ParametricEQ.Enable1` | `ParametricEQ.Enable1` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Enable2` | `ParametricEQ.Enable2` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Enable3` | `ParametricEQ.Enable3` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Enable4` | `ParametricEQ.Enable4` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Enable5` | `ParametricEQ.Enable5` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Enable6` | `ParametricEQ.Enable6` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Enable7` | `ParametricEQ.Enable7` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Enable8` | `ParametricEQ.Enable8` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Freq1` | `ParametricEQ.Freq1` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Freq2` | `ParametricEQ.Freq2` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Freq3` | `ParametricEQ.Freq3` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Freq4` | `ParametricEQ.Freq4` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Freq5` | `ParametricEQ.Freq5` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Freq6` | `ParametricEQ.Freq6` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Freq7` | `ParametricEQ.Freq7` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Freq8` | `ParametricEQ.Freq8` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Gain1` | `ParametricEQ.Gain1` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Gain2` | `ParametricEQ.Gain2` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Gain3` | `ParametricEQ.Gain3` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Gain4` | `ParametricEQ.Gain4` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Gain5` | `ParametricEQ.Gain5` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Gain6` | `ParametricEQ.Gain6` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Gain7` | `ParametricEQ.Gain7` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Gain8` | `ParametricEQ.Gain8` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Q1` | `ParametricEQ.Q1` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Q2` | `ParametricEQ.Q2` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Q3` | `ParametricEQ.Q3` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Q4` | `ParametricEQ.Q4` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Q5` | `ParametricEQ.Q5` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Q6` | `ParametricEQ.Q6` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Q7` | `ParametricEQ.Q7` | — | missing |
| `L0` | `uvi.xml.param.ParametricEQ.Q8` | `ParametricEQ.Q8` | — | missing |
| `L2` | `uvi.xml.param.ParametricLFO.Bipolar` | `ParametricLFO.Bipolar` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ParametricLFO.Bypass` | `ParametricLFO.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ParametricLFO.Depth` | `ParametricLFO.Depth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ParametricLFO.Freq` | `ParametricLFO.Freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ParametricLFO.Phase` | `ParametricLFO.Phase` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ParametricLFO.PulseWidth` | `ParametricLFO.PulseWidth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ParametricLFO.Retrigger` | `ParametricLFO.Retrigger` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ParametricLFO.Shape` | `ParametricLFO.Shape` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L1` | `uvi.xml.param.ParametricLFO.Swing` | `ParametricLFO.Swing` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.ParametricLFO.Symmetry` | `ParametricLFO.Symmetry` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.ParametricLFO.SyncToHost` | `ParametricLFO.SyncToHost` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Part.Bypass` | `Part.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.Part.BypassInsertFX` | `Part.BypassInsertFX` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Part.CoarseTune` | `Part.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Part.ExclusiveGroup` | `Part.ExclusiveGroup` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::w5_jester1_regressions_all_seven_fixes_hold` (`e1f085f180`) |
| `L1` | `uvi.xml.param.Part.FineTune` | `Part.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Part.Gain` | `Part.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Part.HighKey` | `Part.HighKey` | — | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L1` | `uvi.xml.param.Part.HighKeyFade` | `Part.HighKeyFade` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Part.HighVelocity` | `Part.HighVelocity` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Part.HighVelocityFade` | `Part.HighVelocityFade` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Part.LowKey` | `Part.LowKey` | — | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L1` | `uvi.xml.param.Part.LowKeyFade` | `Part.LowKeyFade` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Part.LowVelocity` | `Part.LowVelocity` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Part.LowVelocityFade` | `Part.LowVelocityFade` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Part.MidiChannel` | `Part.MidiChannel` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.Part.MidiInput` | `Part.MidiInput` | — | missing |
| `L1` | `uvi.xml.param.Part.MidiMute` | `Part.MidiMute` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Part.Mute` | `Part.Mute` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Part.Pan` | `Part.Pan` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.Part.PanLaw` | `Part.PanLaw` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Part.RestrictKeyRange` | `Part.RestrictKeyRange` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Part.RestrictVelocityRange` | `Part.RestrictVelocityRange` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Part.Solo` | `Part.Solo` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Part.Streaming` | `Part.Streaming` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::w5_jester1_regressions_all_seven_fixes_hold` (`e1f085f180`) |
| `L1` | `uvi.xml.param.Part.TransposeOctaves` | `Part.TransposeOctaves` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Part.TransposeSemiTones` | `Part.TransposeSemiTones` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PdOscillator.BaseNote` | `PdOscillator.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PdOscillator.Bypass` | `PdOscillator.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PdOscillator.CoarseTune` | `PdOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PdOscillator.Depth` | `PdOscillator.Depth` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PdOscillator.FineTune` | `PdOscillator.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PdOscillator.Fuzz` | `PdOscillator.Fuzz` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PdOscillator.Gain` | `PdOscillator.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PdOscillator.Inflexion` | `PdOscillator.Inflexion` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PdOscillator.NoteTracking` | `PdOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PdOscillator.Oversampling` | `PdOscillator.Oversampling` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PdOscillator.Pitch` | `PdOscillator.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PdOscillator.Random` | `PdOscillator.Random` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PdOscillator.Scale` | `PdOscillator.Scale` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PdOscillator.Shape` | `PdOscillator.Shape` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PdOscillator.Swing` | `PdOscillator.Swing` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PdOscillator.Symmetry` | `PdOscillator.Symmetry` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PhaseMeter.AmpMode` | `PhaseMeter.AmpMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhaseMeter.Bypass` | `PhaseMeter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhaseMeter.Decay` | `PhaseMeter.Decay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhaseMeter.RefreshRate` | `PhaseMeter.RefreshRate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.PhaseVocoderOscillator.AllowStreaming` | `PhaseVocoderOscillator.AllowStreaming` | — | missing |
| `L2` | `uvi.xml.param.PhaseVocoderOscillator.BaseNote` | `PhaseVocoderOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.param.PhaseVocoderOscillator.Bypass` | `PhaseVocoderOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L1` | `uvi.xml.param.PhaseVocoderOscillator.CoarseTune` | `PhaseVocoderOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.PhaseVocoderOscillator.FineTune` | `PhaseVocoderOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.PhaseVocoderOscillator.Gain` | `PhaseVocoderOscillator.Gain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.PhaseVocoderOscillator.GrainSize` | `PhaseVocoderOscillator.GrainSize` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.PhaseVocoderOscillator.NoteTracking` | `PhaseVocoderOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.PhaseVocoderOscillator.PhaseAlgo` | `PhaseVocoderOscillator.PhaseAlgo` | — | missing |
| `L1` | `uvi.xml.param.PhaseVocoderOscillator.Pitch` | `PhaseVocoderOscillator.Pitch` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.PhaseVocoderOscillator.SampleStart` | `PhaseVocoderOscillator.SampleStart` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PhaseVocoderOscillator.Speed` | `PhaseVocoderOscillator.Speed` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L1` | `uvi.xml.param.PhaseVocoderOscillator.StereoMode` | `PhaseVocoderOscillator.StereoMode` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.PhaseVocoderOscillator.SyncMode` | `PhaseVocoderOscillator.SyncMode` | — | missing |
| `L0` | `uvi.xml.param.PhaseVocoderOscillator.Tempo` | `PhaseVocoderOscillator.Tempo` | — | missing |
| `L0` | `uvi.xml.param.PhaseVocoderOscillator.TransientMode` | `PhaseVocoderOscillator.TransientMode` | — | missing |
| `L0` | `uvi.xml.param.PhaseVocoderOscillator.TransientPerBin` | `PhaseVocoderOscillator.TransientPerBin` | — | missing |
| `L0` | `uvi.xml.param.PhaseVocoderOscillator.TransientThreshold` | `PhaseVocoderOscillator.TransientThreshold` | — | missing |
| `L2` | `uvi.xml.param.Phaser.Bypass` | `Phaser.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Phaser.Depth` | `Phaser.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Phaser.Feedback` | `Phaser.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Phaser.MaxFreq` | `Phaser.MaxFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Phaser.MinFreq` | `Phaser.MinFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Phaser.Speed` | `Phaser.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Phaser.SyncToHost` | `Phaser.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Phasor.Bypass` | `Phasor.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Phasor.Depth` | `Phasor.Depth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Phasor.Feedback` | `Phasor.Feedback` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Phasor.LFOSHape` | `Phasor.LFOSHape` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Phasor.MaxFreq` | `Phasor.MaxFreq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Phasor.MinFreq` | `Phasor.MinFreq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Phasor.Order` | `Phasor.Order` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Phasor.Speed` | `Phasor.Speed` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Phasor.Spread` | `Phasor.Spread` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Phasor.SyncToHost` | `Phasor.SyncToHost` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_flanger_phasor_and_effect_rack` (`4f10c20045`) |
| `L2` | `uvi.xml.param.PhasorFilter.Bypass` | `PhasorFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhasorFilter.CutoffMode` | `PhasorFilter.CutoffMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhasorFilter.Depth` | `PhasorFilter.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhasorFilter.Feedback` | `PhasorFilter.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhasorFilter.Freq` | `PhasorFilter.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhasorFilter.KeyTracking` | `PhasorFilter.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhasorFilter.Order` | `PhasorFilter.Order` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PhasorFilter.Spread` | `PhasorFilter.Spread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PingPongDelay.Bypass` | `PingPongDelay.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PingPongDelay.Cutoff` | `PingPongDelay.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PingPongDelay.DelayTime` | `PingPongDelay.DelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PingPongDelay.Feedback` | `PingPongDelay.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PingPongDelay.Mix` | `PingPongDelay.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PingPongDelay.Spread` | `PingPongDelay.Spread` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PingPongDelay.SyncToHost` | `PingPongDelay.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PlainReverb.Bypass` | `PlainReverb.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PlainReverb.DecayTime` | `PlainReverb.DecayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PlainReverb.HighDamp` | `PlainReverb.HighDamp` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.PlainReverb.Mix` | `PlainReverb.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.PluckOscillator.BaseNote` | `PluckOscillator.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PluckOscillator.Brightness` | `PluckOscillator.Brightness` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PluckOscillator.Bypass` | `PluckOscillator.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PluckOscillator.CoarseTune` | `PluckOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PluckOscillator.Coupling` | `PluckOscillator.Coupling` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.PluckOscillator.CouplingMode` | `PluckOscillator.CouplingMode` | — | missing |
| `L2` | `uvi.xml.param.PluckOscillator.Decay` | `PluckOscillator.Decay` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.PluckOscillator.DecayFreqHigh` | `PluckOscillator.DecayFreqHigh` | — | missing |
| `L0` | `uvi.xml.param.PluckOscillator.DecayType` | `PluckOscillator.DecayType` | — | missing |
| `L2` | `uvi.xml.param.PluckOscillator.Detune` | `PluckOscillator.Detune` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PluckOscillator.DynamicRange` | `PluckOscillator.DynamicRange` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PluckOscillator.ExcitationBrightness` | `PluckOscillator.ExcitationBrightness` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PluckOscillator.ExcitationCutoff` | `PluckOscillator.ExcitationCutoff` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PluckOscillator.FineTune` | `PluckOscillator.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PluckOscillator.Gain` | `PluckOscillator.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PluckOscillator.HFBridgeLoss` | `PluckOscillator.HFBridgeLoss` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PluckOscillator.HarmonicDamp` | `PluckOscillator.HarmonicDamp` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::w5_jester1_regressions_all_seven_fixes_hold` (`e1f085f180`) |
| `L0` | `uvi.xml.param.PluckOscillator.HarmonicRatio` | `PluckOscillator.HarmonicRatio` | — | missing |
| `L2` | `uvi.xml.param.PluckOscillator.Inharmonicity` | `PluckOscillator.Inharmonicity` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PluckOscillator.InterpolationMode` | `PluckOscillator.InterpolationMode` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PluckOscillator.NoiseVolume` | `PluckOscillator.NoiseVolume` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PluckOscillator.NoteTracking` | `PluckOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PluckOscillator.NumStrings` | `PluckOscillator.NumStrings` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.PluckOscillator.PickDepth` | `PluckOscillator.PickDepth` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.PluckOscillator.PickFilterEnabled` | `PluckOscillator.PickFilterEnabled` | — | missing |
| `L2` | `uvi.xml.param.PluckOscillator.PickPosition` | `PluckOscillator.PickPosition` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.PluckOscillator.Pitch` | `PluckOscillator.Pitch` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.PluckOscillator.Release` | `PluckOscillator.Release` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.PluckOscillator.SampleDetune` | `PluckOscillator.SampleDetune` | — | missing |
| `L0` | `uvi.xml.param.PluckOscillator.SampleKeyFollow` | `PluckOscillator.SampleKeyFollow` | — | missing |
| `L1` | `uvi.xml.param.PluckOscillator.SampleStart` | `PluckOscillator.SampleStart` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.PluckOscillator.SampleVolume` | `PluckOscillator.SampleVolume` | — | missing |
| `L1` | `uvi.xml.param.PluckOscillator.Shape` | `PluckOscillator.Shape` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.PluckOscillator.Stereo` | `PluckOscillator.Stereo` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.PluckOscillator.Stretch` | `PluckOscillator.Stretch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.PluckOscillator.StretchProb` | `PluckOscillator.StretchProb` | — | missing |
| `L1` | `uvi.xml.param.PluckOscillator.StringCoarseTune` | `PluckOscillator.StringCoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.PluckOscillator.Sustained` | `PluckOscillator.Sustained` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Program.Bypass` | `Program.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_parameter_responsiveness_and_hostile_talkbox_zero_nan` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.Program.BypassInsertFX` | `Program.BypassInsertFX` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Program.Gain` | `Program.Gain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L0` | `uvi.xml.param.Program.LoopProgram` | `Program.LoopProgram` | — | missing |
| `L0` | `uvi.xml.param.Program.MemorySize` | `Program.MemorySize` | — | missing |
| `L1` | `uvi.xml.param.Program.NotePolyphony` | `Program.NotePolyphony` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Program.Pan` | `Program.Pan` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Program.PanLaw` | `Program.PanLaw` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Program.Polyphony` | `Program.Polyphony` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Program.Streaming` | `Program.Streaming` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Program.TransposeOctaves` | `Program.TransposeOctaves` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.Program.TransposeSemiTones` | `Program.TransposeSemiTones` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Pultec.BoostHi` | `Pultec.BoostHi` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Pultec.BoostLow` | `Pultec.BoostLow` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Pultec.Bypass` | `Pultec.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Pultec.CutHi` | `Pultec.CutHi` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Pultec.CutLow` | `Pultec.CutLow` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Pultec.HiBoostFreq` | `Pultec.HiBoostFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Pultec.HiBoostQ` | `Pultec.HiBoostQ` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Pultec.HiCutFreq` | `Pultec.HiCutFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Pultec.LowFreq` | `Pultec.LowFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux.Antialiasing` | `Redux.Antialiasing` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux.Bits` | `Redux.Bits` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux.Bypass` | `Redux.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux.Dither` | `Redux.Dither` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux.FilterFreq` | `Redux.FilterFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Redux.FilterMode` | `Redux.FilterMode` | — | missing |
| `L0` | `uvi.xml.param.Redux.FilterPosition` | `Redux.FilterPosition` | — | missing |
| `L0` | `uvi.xml.param.Redux.FilterRes` | `Redux.FilterRes` | — | missing |
| `L2` | `uvi.xml.param.Redux.Frequency` | `Redux.Frequency` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux.Jitter` | `Redux.Jitter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux.Mix` | `Redux.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux.QuantizeLaw` | `Redux.QuantizeLaw` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.Antialiasing` | `Redux2.Antialiasing` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.BandLimitFreq` | `Redux2.BandLimitFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.Bits` | `Redux2.Bits` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.Bypass` | `Redux2.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.Dither` | `Redux2.Dither` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.FilterFreq` | `Redux2.FilterFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.FilterMode` | `Redux2.FilterMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.FilterPosition` | `Redux2.FilterPosition` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.FilterRes` | `Redux2.FilterRes` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.Frequency` | `Redux2.Frequency` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.Jitter` | `Redux2.Jitter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.Mix` | `Redux2.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Redux2.QuantizeLaw` | `Redux2.QuantizeLaw` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Retro.Bypass` | `Retro.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Retro.Freq` | `Retro.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Retro.KeyTracking` | `Retro.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Retro.Mode` | `Retro.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Retro.Q` | `Retro.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Rez.Bypass` | `Rez.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Rez.Freq` | `Rez.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Rez.KeyTracking` | `Rez.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Rez.Mode` | `Rez.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Rez.Q` | `Rez.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.RingModulator.Bypass` | `RingModulator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.RingModulator.Freq` | `RingModulator.Freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.RingModulator.Mix` | `RingModulator.Mix` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_autowah_ringmod_microtuner_and_midiplayer` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Robotizer.Bypass` | `Robotizer.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Robotizer.Cutoff` | `Robotizer.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Robotizer.Depth` | `Robotizer.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Robotizer.FM` | `Robotizer.FM` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Robotizer.Freq` | `Robotizer.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Robotizer.Mix` | `Robotizer.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary.BoxReverb` | `Rotary.BoxReverb` | — | missing |
| `L2` | `uvi.xml.param.Rotary.Bypass` | `Rotary.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Rotary.ChoraleSpeed` | `Rotary.ChoraleSpeed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary.Drive` | `Rotary.Drive` | — | missing |
| `L2` | `uvi.xml.param.Rotary.DrumCrossover` | `Rotary.DrumCrossover` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary.DrumHP` | `Rotary.DrumHP` | — | missing |
| `L2` | `uvi.xml.param.Rotary.DrumVolume` | `Rotary.DrumVolume` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary.HornFilter` | `Rotary.HornFilter` | — | missing |
| `L2` | `uvi.xml.param.Rotary.HornVolume` | `Rotary.HornVolume` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary.MicAngle` | `Rotary.MicAngle` | — | missing |
| `L2` | `uvi.xml.param.Rotary.MicDistance` | `Rotary.MicDistance` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary.Model` | `Rotary.Model` | — | missing |
| `L0` | `uvi.xml.param.Rotary.Order` | `Rotary.Order` | — | missing |
| `L0` | `uvi.xml.param.Rotary.Radius` | `Rotary.Radius` | — | missing |
| `L0` | `uvi.xml.param.Rotary.Reflection` | `Rotary.Reflection` | — | missing |
| `L2` | `uvi.xml.param.Rotary.SpeedMode` | `Rotary.SpeedMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Rotary.TremoloSpeed` | `Rotary.TremoloSpeed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.AngleSkew` | `Rotary2.AngleSkew` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.BoxReverb` | `Rotary2.BoxReverb` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.Bypass` | `Rotary2.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Rotary2.ChoraleSpeed` | `Rotary2.ChoraleSpeed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.DelayCompensation` | `Rotary2.DelayCompensation` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.DistanceSkew` | `Rotary2.DistanceSkew` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.Drive` | `Rotary2.Drive` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.DrumAccelerationTime` | `Rotary2.DrumAccelerationTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.DrumDecelerationTime` | `Rotary2.DrumDecelerationTime` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.DrumDirectivity` | `Rotary2.DrumDirectivity` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.DrumFilter` | `Rotary2.DrumFilter` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.DrumHP` | `Rotary2.DrumHP` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.DrumVolume` | `Rotary2.DrumVolume` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Rotary2.EnableCrossover` | `Rotary2.EnableCrossover` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.EnablePreemphasis` | `Rotary2.EnablePreemphasis` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.EnableSaturation` | `Rotary2.EnableSaturation` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.HornAccelerationTime` | `Rotary2.HornAccelerationTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.HornDecelerationTime` | `Rotary2.HornDecelerationTime` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.HornDirectivity` | `Rotary2.HornDirectivity` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.HornFilter` | `Rotary2.HornFilter` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.HornLengthMod` | `Rotary2.HornLengthMod` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.HornVolume` | `Rotary2.HornVolume` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.MicAngle` | `Rotary2.MicAngle` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.MicDistance` | `Rotary2.MicDistance` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.Model` | `Rotary2.Model` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.Order` | `Rotary2.Order` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.OutputGain` | `Rotary2.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.PreemphasisDepth` | `Rotary2.PreemphasisDepth` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.Radius` | `Rotary2.Radius` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.Reflection` | `Rotary2.Reflection` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.ReverbGain` | `Rotary2.ReverbGain` | — | missing |
| `L0` | `uvi.xml.param.Rotary2.ReverbType` | `Rotary2.ReverbType` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.SpeedMode` | `Rotary2.SpeedMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.Rotary2.SphericalDamp` | `Rotary2.SphericalDamp` | — | missing |
| `L2` | `uvi.xml.param.Rotary2.TremoloSpeed` | `Rotary2.TremoloSpeed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SKF.Bypass` | `SKF.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SKF.Freq` | `SKF.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SKF.KeyTracking` | `SKF.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SKF.Output` | `SKF.Output` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SKF.Q` | `SKF.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SKF.SaturationBias` | `SKF.SaturationBias` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SKF.SaturationRange` | `SKF.SaturationRange` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SVF.Bypass` | `SVF.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SVF.DriveMode` | `SVF.DriveMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SVF.FilterMode` | `SVF.FilterMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SVF.Freq` | `SVF.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SVF.KeyTracking` | `SVF.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SVF.Q` | `SVF.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SampleMappingOscillator.BaseNote` | `SampleMappingOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.param.SampleMappingOscillator.Bypass` | `SampleMappingOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L1` | `uvi.xml.param.SampleMappingOscillator.CoarseTune` | `SampleMappingOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampleMappingOscillator.Curve` | `SampleMappingOscillator.Curve` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampleMappingOscillator.DynamicRange` | `SampleMappingOscillator.DynamicRange` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.SampleMappingOscillator.DynamicsMode` | `SampleMappingOscillator.DynamicsMode` | — | missing |
| `L1` | `uvi.xml.param.SampleMappingOscillator.FineTune` | `SampleMappingOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampleMappingOscillator.Gain` | `SampleMappingOscillator.Gain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampleMappingOscillator.InterpolationMode` | `SampleMappingOscillator.InterpolationMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampleMappingOscillator.Morph` | `SampleMappingOscillator.Morph` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampleMappingOscillator.NoteTracking` | `SampleMappingOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampleMappingOscillator.Pitch` | `SampleMappingOscillator.Pitch` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.SampleMappingOscillator.RoundRobinMode` | `SampleMappingOscillator.RoundRobinMode` | — | missing |
| `L1` | `uvi.xml.param.SampleMappingOscillator.SampleStartMillisecond` | `SampleMappingOscillator.SampleStartMillisecond` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.SampleMappingOscillator.VelGainCurve` | `SampleMappingOscillator.VelGainCurve` | — | missing |
| `L0` | `uvi.xml.param.SampleMappingOscillator.VelGainKeyTrack` | `SampleMappingOscillator.VelGainKeyTrack` | — | missing |
| `L0` | `uvi.xml.param.SampleMappingOscillator.VelGainRange` | `SampleMappingOscillator.VelGainRange` | — | missing |
| `L0` | `uvi.xml.param.SampleMappingOscillator.VelMorph` | `SampleMappingOscillator.VelMorph` | — | missing |
| `L0` | `uvi.xml.param.SamplePlayer.AllowStreaming` | `SamplePlayer.AllowStreaming` | — | missing |
| `L2` | `uvi.xml.param.SamplePlayer.BaseNote` | `SamplePlayer.BaseNote` | — | L2 `crates/app/host/tests/formats.rs::fresh_machine_scans_mixed_uvi_banks_and_renders_real_audio` (`ff8ee6eef6`) |
| `L2` | `uvi.xml.param.SamplePlayer.Bypass` | `SamplePlayer.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_comb_filter_resonance_and_mode_polarity` (`4f10c20045`) |
| `L1` | `uvi.xml.param.SamplePlayer.CoarseTune` | `SamplePlayer.CoarseTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SamplePlayer.FineTune` | `SamplePlayer.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SamplePlayer.Gain` | `SamplePlayer.Gain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SamplePlayer.InterpolationMode` | `SamplePlayer.InterpolationMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SamplePlayer.NoteTracking` | `SamplePlayer.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SamplePlayer.Pitch` | `SamplePlayer.Pitch` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SamplePlayer.Reverse` | `SamplePlayer.Reverse` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.SamplePlayer.SampleStart` | `SamplePlayer.SampleStart` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_per_channel_sustain_cc121_cc123_and_engine_reset_proof` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.SamplePlayer.SampleStartMillisecond` | `SamplePlayer.SampleStartMillisecond` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.SampledReverb.Bypass` | `SampledReverb.Bypass` | — | L2 `crates/app/host/tests/uvi_lua_rack.rs::w3_owner_qualified_uvi_lua_classes_complete_behavioral_proof` (`0287fce2c6`) |
| `L1` | `uvi.xml.param.SampledReverb.DampingHigh` | `SampledReverb.DampingHigh` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampledReverb.DampingLow` | `SampledReverb.DampingLow` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampledReverb.Dry` | `SampledReverb.Dry` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampledReverb.NormalizePower` | `SampledReverb.NormalizePower` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.SampledReverb.PreDelay` | `SampledReverb.PreDelay` | — | missing |
| `L0` | `uvi.xml.param.SampledReverb.Time` | `SampledReverb.Time` | — | missing |
| `L1` | `uvi.xml.param.SampledReverb.Wet` | `SampledReverb.Wet` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SampledReverb.Width` | `SampledReverb.Width` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.ScriptEventModulation.Bipolar` | `ScriptEventModulation.Bipolar` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_script_event_modulation_drives_live_pitch` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ScriptEventModulation.Bypass` | `ScriptEventModulation.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_script_event_modulation_drives_live_pitch` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ScriptProcessor.Bypass` | `ScriptProcessor.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_script_event_modulation_drives_live_pitch` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Shifter.Bypass` | `Shifter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Shifter.Detune` | `Shifter.Detune` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Shifter.FineTune` | `Shifter.FineTune` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Shifter.GrainSize` | `Shifter.GrainSize` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Shifter.Mix` | `Shifter.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Shifter.QuantizeTune` | `Shifter.QuantizeTune` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SimpleDelay.Bypass` | `SimpleDelay.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SimpleDelay.Cutoff` | `SimpleDelay.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SimpleDelay.DelayTime` | `SimpleDelay.DelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SimpleDelay.Feedback` | `SimpleDelay.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SimpleDelay.Mix` | `SimpleDelay.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SimpleDelay.SyncToHost` | `SimpleDelay.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SmoothOverdrive.Bypass` | `SmoothOverdrive.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SmoothOverdrive.InputGain` | `SmoothOverdrive.InputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SmoothOverdrive.Mix` | `SmoothOverdrive.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SmoothOverdrive.OutputGain` | `SmoothOverdrive.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SmoothOverdrive.Overdrive` | `SmoothOverdrive.Overdrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SmoothOverdrive.Oversampling` | `SmoothOverdrive.Oversampling` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SmoothOverdrive.Trash` | `SmoothOverdrive.Trash` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.SparkVerb.Bypass` | `SparkVerb.Bypass` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.DecayHigh` | `SparkVerb.DecayHigh` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.DecayLow` | `SparkVerb.DecayLow` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.DecayTime` | `SparkVerb.DecayTime` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.Diffusion` | `SparkVerb.Diffusion` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.DiffusionOnOff` | `SparkVerb.DiffusionOnOff` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.DiffusionStart` | `SparkVerb.DiffusionStart` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.SparkVerb.EarlyShape` | `SparkVerb.EarlyShape` | — | missing |
| `L1` | `uvi.xml.param.SparkVerb.Freeze` | `SparkVerb.Freeze` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.FreqHigh` | `SparkVerb.FreqHigh` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.FreqLow` | `SparkVerb.FreqLow` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.HiCut` | `SparkVerb.HiCut` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.LowCut` | `SparkVerb.LowCut` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.Mix` | `SparkVerb.Mix` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.MixMode` | `SparkVerb.MixMode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.ModDepth` | `SparkVerb.ModDepth` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.ModRate` | `SparkVerb.ModRate` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.Mode` | `SparkVerb.Mode` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.PreDelay` | `SparkVerb.PreDelay` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.Quality` | `SparkVerb.Quality` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.Rolloff` | `SparkVerb.Rolloff` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.RoomSize` | `SparkVerb.RoomSize` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.SparkVerb.Shape` | `SparkVerb.Shape` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.SparkVerb.UseFilterInFeedback` | `SparkVerb.UseFilterInFeedback` | — | missing |
| `L0` | `uvi.xml.param.SparkVerb.UseOldInputMatrix` | `SparkVerb.UseOldInputMatrix` | — | missing |
| `L0` | `uvi.xml.param.SparkVerb.UseOldOutputMatrix` | `SparkVerb.UseOldOutputMatrix` | — | missing |
| `L1` | `uvi.xml.param.SparkVerb.Width` | `SparkVerb.Width` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.SpectrogramAnalyzer.Bypass` | `SpectrogramAnalyzer.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrogramAnalyzer.ColorMap` | `SpectrogramAnalyzer.ColorMap` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrogramAnalyzer.Duration` | `SpectrogramAnalyzer.Duration` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrogramAnalyzer.Freeze` | `SpectrogramAnalyzer.Freeze` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrogramAnalyzer.LogFFTSize` | `SpectrogramAnalyzer.LogFFTSize` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrogramAnalyzer.MaxDecibels` | `SpectrogramAnalyzer.MaxDecibels` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrogramAnalyzer.RangeDecibels` | `SpectrogramAnalyzer.RangeDecibels` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrogramAnalyzer.RefreshRate` | `SpectrogramAnalyzer.RefreshRate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrogramAnalyzer.WindowType` | `SpectrogramAnalyzer.WindowType` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrumAnalyzer.Bypass` | `SpectrumAnalyzer.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrumAnalyzer.GraphType` | `SpectrumAnalyzer.GraphType` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrumAnalyzer.LogFFTSize` | `SpectrumAnalyzer.LogFFTSize` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrumAnalyzer.MaxDecibels` | `SpectrumAnalyzer.MaxDecibels` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrumAnalyzer.RangeDecibels` | `SpectrumAnalyzer.RangeDecibels` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrumAnalyzer.RefreshRate` | `SpectrumAnalyzer.RefreshRate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrumAnalyzer.WindowType` | `SpectrumAnalyzer.WindowType` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.SpectrumAnalyzer.XScaleType` | `SpectrumAnalyzer.XScaleType` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StdRandom.Bipolar` | `StdRandom.Bipolar` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StdRandom.Bypass` | `StdRandom.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StdRandom.Depth` | `StdRandom.Depth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L0` | `uvi.xml.param.StdRandom.RandomStart` | `StdRandom.RandomStart` | — | missing |
| `L2` | `uvi.xml.param.StdRandom.Rate` | `StdRandom.Rate` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L1` | `uvi.xml.param.StdRandom.TriggerMode` | `StdRandom.TriggerMode` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.Steiner.Bypass` | `Steiner.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.Coupling` | `Steiner.Coupling` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.Freq` | `Steiner.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.Gain` | `Steiner.Gain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.KeyTracking` | `Steiner.KeyTracking` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.Mode` | `Steiner.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.Model` | `Steiner.Model` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.Morph` | `Steiner.Morph` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.MorphBP` | `Steiner.MorphBP` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.MorphHP` | `Steiner.MorphHP` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.MorphLP` | `Steiner.MorphLP` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.NotchOffset` | `Steiner.NotchOffset` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.Q` | `Steiner.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.SaturationBias` | `Steiner.SaturationBias` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.SaturationRange` | `Steiner.SaturationRange` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Steiner.Solver` | `Steiner.Solver` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StepEnvelope.Bipolar` | `StepEnvelope.Bipolar` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StepEnvelope.Bypass` | `StepEnvelope.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StepEnvelope.Depth` | `StepEnvelope.Depth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StepEnvelope.Freq` | `StepEnvelope.Freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StepEnvelope.InterpolationMode` | `StepEnvelope.InterpolationMode` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L1` | `uvi.xml.param.StepEnvelope.ManualTrigger` | `StepEnvelope.ManualTrigger` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.StepEnvelope.NumSteps` | `StepEnvelope.NumSteps` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StepEnvelope.Retrigger` | `StepEnvelope.Retrigger` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StepEnvelope.Smooth` | `StepEnvelope.Smooth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StepEnvelope.SyncToHost` | `StepEnvelope.SyncToHost` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_step_envelope_stepped_and_interpolated` (`4f10c20045`) |
| `L2` | `uvi.xml.param.StereoDelay.Bypass` | `StereoDelay.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StereoDelay.Cutoff` | `StereoDelay.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StereoDelay.Feedback` | `StereoDelay.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StereoDelay.LeftDelayTime` | `StereoDelay.LeftDelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StereoDelay.Mix` | `StereoDelay.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StereoDelay.RightDelayTime` | `StereoDelay.RightDelayTime` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StereoDelay.SyncToHost` | `StereoDelay.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StraightFuzz.Bypass` | `StraightFuzz.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StraightFuzz.InputGain` | `StraightFuzz.InputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StraightFuzz.Mix` | `StraightFuzz.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StraightFuzz.OutputGain` | `StraightFuzz.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StraightFuzz.Overdrive` | `StraightFuzz.Overdrive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StraightFuzz.Oversampling` | `StraightFuzz.Oversampling` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.StraightFuzz.Trash` | `StraightFuzz.Trash` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L1` | `uvi.xml.param.SuperVPScrub.BaseNote` | `SuperVPScrub.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.SuperVPScrub.Bypass` | `SuperVPScrub.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.SuperVPScrub.CoarseTune` | `SuperVPScrub.CoarseTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.SuperVPScrub.Direction` | `SuperVPScrub.Direction` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.SuperVPScrub.EnvelopePreservation` | `SuperVPScrub.EnvelopePreservation` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.SuperVPScrub.FineTune` | `SuperVPScrub.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.SuperVPScrub.Gain` | `SuperVPScrub.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.SuperVPScrub.NoiseMix` | `SuperVPScrub.NoiseMix` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.SuperVPScrub.NoteTracking` | `SuperVPScrub.NoteTracking` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.SuperVPScrub.Pitch` | `SuperVPScrub.Pitch` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.SuperVPScrub.Position` | `SuperVPScrub.Position` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.SuperVPScrub.PreserveStereo` | `SuperVPScrub.PreserveStereo` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.SuperVPScrub.Remixing` | `SuperVPScrub.Remixing` | — | missing |
| `L0` | `uvi.xml.param.SuperVPScrub.ShapeInvariant` | `SuperVPScrub.ShapeInvariant` | — | missing |
| `L2` | `uvi.xml.param.SuperVPScrub.SinMix` | `SuperVPScrub.SinMix` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.SuperVPScrub.SpectrumOversampling` | `SuperVPScrub.SpectrumOversampling` | — | missing |
| `L2` | `uvi.xml.param.SuperVPScrub.Speed` | `SuperVPScrub.Speed` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.SuperVPScrub.TransientMix` | `SuperVPScrub.TransientMix` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.SuperVPScrub.TransientPreservation` | `SuperVPScrub.TransientPreservation` | — | missing |
| `L2` | `uvi.xml.param.SuperVPScrub.WindowOverlap` | `SuperVPScrub.WindowOverlap` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.SuperVPScrub.WindowSize` | `SuperVPScrub.WindowSize` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Synth.Bypass` | `Synth.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Synth.BypassInsertFX` | `Synth.BypassInsertFX` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Synth.Gain` | `Synth.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Synth.Pan` | `Synth.Pan` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.Synth.PanLaw` | `Synth.PanLaw` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TSDrive.Asymmetry` | `TSDrive.Asymmetry` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TSDrive.Bypass` | `TSDrive.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TSDrive.Drive` | `TSDrive.Drive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TSDrive.HighFreq` | `TSDrive.HighFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TSDrive.InputVoltage` | `TSDrive.InputVoltage` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TSDrive.LowFreq` | `TSDrive.LowFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TSDrive.OutputGain` | `TSDrive.OutputGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TalkBox.Bypass` | `TalkBox.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TalkBox.FilterMode` | `TalkBox.FilterMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TalkBox.Freq` | `TalkBox.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TalkBox.Q` | `TalkBox.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TalkBox.VowelMode` | `TalkBox.VowelMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Bass` | `TapeEcho.Bass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Bypass` | `TapeEcho.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Delay1` | `TapeEcho.Delay1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Delay2` | `TapeEcho.Delay2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Delay3` | `TapeEcho.Delay3` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Feedback` | `TapeEcho.Feedback` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Mix` | `TapeEcho.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Mode` | `TapeEcho.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.NoiseLevel` | `TapeEcho.NoiseLevel` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.ReverbGain` | `TapeEcho.ReverbGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Speed` | `TapeEcho.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.SyncToHost` | `TapeEcho.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.TapeStop` | `TapeEcho.TapeStop` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TapeEcho.Treble` | `TapeEcho.Treble` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TextureOscillator.BPOnOff` | `TextureOscillator.BPOnOff` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.Bandpass` | `TextureOscillator.Bandpass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.Bandwidth` | `TextureOscillator.Bandwidth` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.TextureOscillator.BaseNote` | `TextureOscillator.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.TextureOscillator.Bypass` | `TextureOscillator.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.TextureOscillator.CoarseTune` | `TextureOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TextureOscillator.FineTune` | `TextureOscillator.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.TextureOscillator.Gain` | `TextureOscillator.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.Gain1` | `TextureOscillator.Gain1` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.Gain2` | `TextureOscillator.Gain2` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.Highpass` | `TextureOscillator.Highpass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.TextureOscillator.Legato` | `TextureOscillator.Legato` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.TextureOscillator.Lowpass` | `TextureOscillator.Lowpass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.Mix` | `TextureOscillator.Mix` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.TextureOscillator.NoteTracking` | `TextureOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.TextureOscillator.Pan1` | `TextureOscillator.Pan1` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.Pan2` | `TextureOscillator.Pan2` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.PeakFreq` | `TextureOscillator.PeakFreq` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.PeakGain` | `TextureOscillator.PeakGain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.PeakOnOff` | `TextureOscillator.PeakOnOff` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.PeakQ` | `TextureOscillator.PeakQ` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.TextureOscillator.Pitch` | `TextureOscillator.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.TextureOscillator.Pitch1` | `TextureOscillator.Pitch1` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.TextureOscillator.Pitch2` | `TextureOscillator.Pitch2` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L0` | `uvi.xml.param.TextureOscillator.PlaybackMode1` | `TextureOscillator.PlaybackMode1` | — | missing |
| `L0` | `uvi.xml.param.TextureOscillator.PlaybackMode2` | `TextureOscillator.PlaybackMode2` | — | missing |
| `L1` | `uvi.xml.param.TextureOscillator.RandomStartDepth` | `TextureOscillator.RandomStartDepth` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TextureOscillator.SampleStart` | `TextureOscillator.SampleStart` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.TextureOscillator.Width` | `TextureOscillator.Width` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Attack0` | `ThreeBandComp.Attack0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Attack1` | `ThreeBandComp.Attack1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Attack2` | `ThreeBandComp.Attack2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.AutoMakeup0` | `ThreeBandComp.AutoMakeup0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.AutoMakeup1` | `ThreeBandComp.AutoMakeup1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.AutoMakeup2` | `ThreeBandComp.AutoMakeup2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Bypass` | `ThreeBandComp.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.GainIn` | `ThreeBandComp.GainIn` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.GainOut` | `ThreeBandComp.GainOut` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.GlobalMix` | `ThreeBandComp.GlobalMix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.LowMidFreq` | `ThreeBandComp.LowMidFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Makeup0` | `ThreeBandComp.Makeup0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Makeup1` | `ThreeBandComp.Makeup1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Makeup2` | `ThreeBandComp.Makeup2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.MidHighFreq` | `ThreeBandComp.MidHighFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.ThreeBandComp.Mix0` | `ThreeBandComp.Mix0` | — | missing |
| `L0` | `uvi.xml.param.ThreeBandComp.Mix1` | `ThreeBandComp.Mix1` | — | missing |
| `L0` | `uvi.xml.param.ThreeBandComp.Mix2` | `ThreeBandComp.Mix2` | — | missing |
| `L2` | `uvi.xml.param.ThreeBandComp.Ratio0` | `ThreeBandComp.Ratio0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Ratio1` | `ThreeBandComp.Ratio1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Ratio2` | `ThreeBandComp.Ratio2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Release0` | `ThreeBandComp.Release0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Release1` | `ThreeBandComp.Release1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Release2` | `ThreeBandComp.Release2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L0` | `uvi.xml.param.ThreeBandComp.Solo0` | `ThreeBandComp.Solo0` | — | missing |
| `L0` | `uvi.xml.param.ThreeBandComp.Solo1` | `ThreeBandComp.Solo1` | — | missing |
| `L0` | `uvi.xml.param.ThreeBandComp.Solo2` | `ThreeBandComp.Solo2` | — | missing |
| `L2` | `uvi.xml.param.ThreeBandComp.Threshold0` | `ThreeBandComp.Threshold0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Threshold1` | `ThreeBandComp.Threshold1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandComp.Threshold2` | `ThreeBandComp.Threshold2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandEq.Bypass` | `ThreeBandEq.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandEq.HighGain` | `ThreeBandEq.HighGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandEq.LowGain` | `ThreeBandEq.LowGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandEq.MidFreq` | `ThreeBandEq.MidFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandEq.MidGain` | `ThreeBandEq.MidGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandEq.MidQ` | `ThreeBandEq.MidQ` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Bypass` | `ThreeBandLimiter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.LowMidFreq` | `ThreeBandLimiter.LowMidFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Margin0` | `ThreeBandLimiter.Margin0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Margin1` | `ThreeBandLimiter.Margin1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Margin2` | `ThreeBandLimiter.Margin2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.MidHighFreq` | `ThreeBandLimiter.MidHighFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Mix0` | `ThreeBandLimiter.Mix0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Mix1` | `ThreeBandLimiter.Mix1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Mix2` | `ThreeBandLimiter.Mix2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Release0` | `ThreeBandLimiter.Release0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Release1` | `ThreeBandLimiter.Release1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Release2` | `ThreeBandLimiter.Release2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Threshold0` | `ThreeBandLimiter.Threshold0` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Threshold1` | `ThreeBandLimiter.Threshold1` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandLimiter.Threshold2` | `ThreeBandLimiter.Threshold2` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ThreeBandShelves.Bypass` | `ThreeBandShelves.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ThreeBandShelves.FreqLowMid` | `ThreeBandShelves.FreqLowMid` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ThreeBandShelves.FreqMidHigh` | `ThreeBandShelves.FreqMidHigh` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ThreeBandShelves.GainHigh` | `ThreeBandShelves.GainHigh` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ThreeBandShelves.GainLow` | `ThreeBandShelves.GainLow` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.ThreeBandShelves.GainMid` | `ThreeBandShelves.GainMid` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_gain_three_band_shelves_and_constant_modulation` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Tilt.Bypass` | `Tilt.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Tilt.Freq` | `Tilt.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Tilt.Tilt` | `Tilt.Tilt` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_engine_root_element_parses_tune_and_bypass_cleanly` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TimeAndPitchOscillator.BaseNote` | `TimeAndPitchOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L2` | `uvi.xml.param.TimeAndPitchOscillator.Bypass` | `TimeAndPitchOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.CoarseTune` | `TimeAndPitchOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.EnvelopePreservation` | `TimeAndPitchOscillator.EnvelopePreservation` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.FineTempoMultiplicator` | `TimeAndPitchOscillator.FineTempoMultiplicator` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.FineTune` | `TimeAndPitchOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.Gain` | `TimeAndPitchOscillator.Gain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.Legato` | `TimeAndPitchOscillator.Legato` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.NoiseMix` | `TimeAndPitchOscillator.NoiseMix` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.NoteTracking` | `TimeAndPitchOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.Pitch` | `TimeAndPitchOscillator.Pitch` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.PreserveStereo` | `TimeAndPitchOscillator.PreserveStereo` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.TimeAndPitchOscillator.Remixing` | `TimeAndPitchOscillator.Remixing` | — | missing |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.SampleStart` | `TimeAndPitchOscillator.SampleStart` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.SampleStartMillisecond` | `TimeAndPitchOscillator.SampleStartMillisecond` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.TimeAndPitchOscillator.ShapeInvariant` | `TimeAndPitchOscillator.ShapeInvariant` | — | missing |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.SinMix` | `TimeAndPitchOscillator.SinMix` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.TimeAndPitchOscillator.SpectrumOversampling` | `TimeAndPitchOscillator.SpectrumOversampling` | — | missing |
| `L2` | `uvi.xml.param.TimeAndPitchOscillator.Speed` | `TimeAndPitchOscillator.Speed` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab` (`4f10c20045`) |
| `L0` | `uvi.xml.param.TimeAndPitchOscillator.SyncMode` | `TimeAndPitchOscillator.SyncMode` | — | missing |
| `L0` | `uvi.xml.param.TimeAndPitchOscillator.Tempo` | `TimeAndPitchOscillator.Tempo` | — | missing |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.TempoMultiplicator` | `TimeAndPitchOscillator.TempoMultiplicator` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.TransientMix` | `TimeAndPitchOscillator.TransientMix` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.TimeAndPitchOscillator.TransientPreservation` | `TimeAndPitchOscillator.TransientPreservation` | — | missing |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.WindowOverlap` | `TimeAndPitchOscillator.WindowOverlap` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.TimeAndPitchOscillator.WindowSize` | `TimeAndPitchOscillator.WindowSize` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.ToneStack.Bass` | `ToneStack.Bass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ToneStack.Bypass` | `ToneStack.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ToneStack.Gain` | `ToneStack.Gain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ToneStack.Mid` | `ToneStack.Mid` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ToneStack.Model` | `ToneStack.Model` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.ToneStack.Treble` | `ToneStack.Treble` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TrackDelay.Bypass` | `TrackDelay.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.TrackDelay.DelayTime` | `TrackDelay.DelayTime` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.TrackDelay.SyncToHost` | `TrackDelay.SyncToHost` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.Tremolo.Bypass` | `Tremolo.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Tremolo.Depth` | `Tremolo.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Tremolo.Freq` | `Tremolo.Freq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Tremolo.SyncToHost` | `Tremolo.SyncToHost` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Tuner.Bypass` | `Tuner.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Tuner.FreqMax` | `Tuner.FreqMax` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Tuner.FreqMin` | `Tuner.FreqMin` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Tuner.RefreshRate` | `Tuner.RefreshRate` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoBandEq.Bypass` | `TwoBandEq.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoBandEq.HighFreq` | `TwoBandEq.HighFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoBandEq.HighGain` | `TwoBandEq.HighGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoBandEq.LowFreq` | `TwoBandEq.LowFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoBandEq.LowGain` | `TwoBandEq.LowGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoWayRotarySpeaker.Bypass` | `TwoWayRotarySpeaker.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoWayRotarySpeaker.CrossFrequency` | `TwoWayRotarySpeaker.CrossFrequency` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoWayRotarySpeaker.Depth` | `TwoWayRotarySpeaker.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoWayRotarySpeaker.HighSpeed` | `TwoWayRotarySpeaker.HighSpeed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoWayRotarySpeaker.LowSpeed` | `TwoWayRotarySpeaker.LowSpeed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.TwoWayRotarySpeaker.MicDistance` | `TwoWayRotarySpeaker.MicDistance` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.Bypass` | `UVIMastering.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.CompAttack` | `UVIMastering.CompAttack` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.CompThres` | `UVIMastering.CompThres` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.HighVolume` | `UVIMastering.HighVolume` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.LimiterThres` | `UVIMastering.LimiterThres` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.LowMidFreq` | `UVIMastering.LowMidFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.LowVolume` | `UVIMastering.LowVolume` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.MediumVolume` | `UVIMastering.MediumVolume` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.MidHighFreq` | `UVIMastering.MidHighFreq` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UVIMastering.TubeAmount` | `UVIMastering.TubeAmount` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UviDrive.Bypass` | `UviDrive.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UviDrive.Cutoff` | `UviDrive.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UviDrive.Drive` | `UviDrive.Drive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UviDrive.Gain` | `UviDrive.Gain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UviDrive.Q` | `UviDrive.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UviFilter.Bypass` | `UviFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UviFilter.Cutoff` | `UviFilter.Cutoff` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UviFilter.MappingMode` | `UviFilter.MappingMode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.UviFilter.Q` | `UviFilter.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.Bypass` | `Vinyl.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.DustAmount` | `Vinyl.DustAmount` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.DustGain` | `Vinyl.DustGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.ElectricalNoiseGain` | `Vinyl.ElectricalNoiseGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.MechanicalNoiseGain` | `Vinyl.MechanicalNoiseGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.MixToMono` | `Vinyl.MixToMono` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.RPMType` | `Vinyl.RPMType` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.ScratchAmount` | `Vinyl.ScratchAmount` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.ScratchGain` | `Vinyl.ScratchGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.Wear` | `Vinyl.Wear` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vinyl.Year` | `Vinyl.Year` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.VoiceModulator.Bypass` | `VoiceModulator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.VoiceModulator.Legato` | `VoiceModulator.Legato` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L2` | `uvi.xml.param.VoiceModulator.NumSteps` | `VoiceModulator.NumSteps` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random` (`4f10c20045`) |
| `L1` | `uvi.xml.param.VosimOscillator.BaseNote` | `VosimOscillator.BaseNote` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.VosimOscillator.Bypass` | `VosimOscillator.Bypass` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L1` | `uvi.xml.param.VosimOscillator.CoarseTune` | `VosimOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.VosimOscillator.FineTune` | `VosimOscillator.FineTune` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.VosimOscillator.Formant` | `VosimOscillator.Formant` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.VosimOscillator.FormantShift` | `VosimOscillator.FormantShift` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.VosimOscillator.Gain` | `VosimOscillator.Gain` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_synth_and_part_containers_l2_audio_parity` (`e1f085f180`) |
| `L2` | `uvi.xml.param.VosimOscillator.ModDepth` | `VosimOscillator.ModDepth` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.VosimOscillator.ModRate` | `VosimOscillator.ModRate` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.VosimOscillator.ModType` | `VosimOscillator.ModType` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.VosimOscillator.Mode` | `VosimOscillator.Mode` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.VosimOscillator.MorphTime` | `VosimOscillator.MorphTime` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.VosimOscillator.NoteTracking` | `VosimOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.VosimOscillator.NumFormants` | `VosimOscillator.NumFormants` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.VosimOscillator.Phonem` | `VosimOscillator.Phonem` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L1` | `uvi.xml.param.VosimOscillator.Pitch` | `VosimOscillator.Pitch` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.VosimOscillator.PulseWidth` | `VosimOscillator.PulseWidth` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.VosimOscillator.Resonance` | `VosimOscillator.Resonance` | — | L2 `crates/format/uvi/tests/w5_uvi_oscillators_parity.rs::uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics` (`e1f085f180`) |
| `L2` | `uvi.xml.param.VowelFilter.Bypass` | `VowelFilter.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.VowelFilter.FilterA` | `VowelFilter.FilterA` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.VowelFilter.FilterB` | `VowelFilter.FilterB` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.VowelFilter.Formant` | `VowelFilter.Formant` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.VowelFilter.Mode` | `VowelFilter.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.VowelFilter.Morph` | `VowelFilter.Morph` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.VowelFilter.NumFormants` | `VowelFilter.NumFormants` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.VowelFilter.Q` | `VowelFilter.Q` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vowels.Bypass` | `Vowels.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vowels.Formant` | `Vowels.Formant` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vowels.Mode` | `Vowels.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vowels.MorphX` | `Vowels.MorphX` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vowels.MorphY` | `Vowels.MorphY` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Vowels.NumFormants` | `Vowels.NumFormants` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WahWah.Bypass` | `WahWah.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WahWah.Drive` | `WahWah.Drive` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WahWah.Master` | `WahWah.Master` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WahWah.Model` | `WahWah.Model` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WahWah.Wah` | `WahWah.Wah` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_filters_and_eqs_all_28_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WaveShaper.Amount` | `WaveShaper.Amount` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.WaveShaper.Bypass` | `WaveShaper.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.WaveShaper.InputGain` | `WaveShaper.InputGain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.WaveShaper.Knee` | `WaveShaper.Knee` | — | missing |
| `L2` | `uvi.xml.param.WaveShaper.Mix` | `WaveShaper.Mix` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.WaveShaper.Mode` | `WaveShaper.Mode` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.WaveShaper.OutputGain` | `WaveShaper.OutputGain` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.WaveShaper.Oversampling` | `WaveShaper.Oversampling` | — | missing |
| `L1` | `uvi.xml.param.WaveShaper.PostFreq` | `WaveShaper.PostFreq` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.WaveShaper.PreFreq` | `WaveShaper.PreFreq` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.WaveTableOscillator.AliasingTolerance` | `WaveTableOscillator.AliasingTolerance` | — | missing |
| `L2` | `uvi.xml.param.WaveTableOscillator.BaseNote` | `WaveTableOscillator.BaseNote` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_wavetable_oscillator_wave_index_and_fm` (`4f10c20045`) |
| `L2` | `uvi.xml.param.WaveTableOscillator.Bypass` | `WaveTableOscillator.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_wavetable_oscillator_wave_index_and_fm` (`4f10c20045`) |
| `L1` | `uvi.xml.param.WaveTableOscillator.CoarseTune` | `WaveTableOscillator.CoarseTune` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.WaveTableOscillator.DetuneMode` | `WaveTableOscillator.DetuneMode` | — | missing |
| `L2` | `uvi.xml.param.WaveTableOscillator.EnableFM` | `WaveTableOscillator.EnableFM` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_wavetable_oscillator_wave_index_and_fm` (`4f10c20045`) |
| `L2` | `uvi.xml.param.WaveTableOscillator.FMDepth` | `WaveTableOscillator.FMDepth` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_wavetable_oscillator_wave_index_and_fm` (`4f10c20045`) |
| `L0` | `uvi.xml.param.WaveTableOscillator.FMFixedFreq` | `WaveTableOscillator.FMFixedFreq` | — | missing |
| `L0` | `uvi.xml.param.WaveTableOscillator.FMFreq` | `WaveTableOscillator.FMFreq` | — | missing |
| `L0` | `uvi.xml.param.WaveTableOscillator.FMFreqMultiplier` | `WaveTableOscillator.FMFreqMultiplier` | — | missing |
| `L2` | `uvi.xml.param.WaveTableOscillator.FMRatio` | `WaveTableOscillator.FMRatio` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_wavetable_oscillator_wave_index_and_fm` (`4f10c20045`) |
| `L0` | `uvi.xml.param.WaveTableOscillator.FMRatioFine` | `WaveTableOscillator.FMRatioFine` | — | missing |
| `L0` | `uvi.xml.param.WaveTableOscillator.FMRatioMode` | `WaveTableOscillator.FMRatioMode` | — | missing |
| `L0` | `uvi.xml.param.WaveTableOscillator.FadeMipMap` | `WaveTableOscillator.FadeMipMap` | — | missing |
| `L0` | `uvi.xml.param.WaveTableOscillator.FadeWaveIndex` | `WaveTableOscillator.FadeWaveIndex` | — | missing |
| `L1` | `uvi.xml.param.WaveTableOscillator.FineTune` | `WaveTableOscillator.FineTune` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.WaveTableOscillator.Gain` | `WaveTableOscillator.Gain` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.WaveTableOscillator.NoteTracking` | `WaveTableOscillator.NoteTracking` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.WaveTableOscillator.NumOscs` | `WaveTableOscillator.NumOscs` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.WaveTableOscillator.PhaseDistortionAmount` | `WaveTableOscillator.PhaseDistortionAmount` | — | missing |
| `L0` | `uvi.xml.param.WaveTableOscillator.PhaseDistortionMode` | `WaveTableOscillator.PhaseDistortionMode` | — | missing |
| `L1` | `uvi.xml.param.WaveTableOscillator.PhaseSpread` | `WaveTableOscillator.PhaseSpread` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.WaveTableOscillator.Pitch` | `WaveTableOscillator.Pitch` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.WaveTableOscillator.Spread` | `WaveTableOscillator.Spread` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.WaveTableOscillator.StartPhase` | `WaveTableOscillator.StartPhase` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_wavetable_oscillator_wave_index_and_fm` (`4f10c20045`) |
| `L1` | `uvi.xml.param.WaveTableOscillator.Stereo` | `WaveTableOscillator.Stereo` | — | wired (no L2 receipt) |
| `L1` | `uvi.xml.param.WaveTableOscillator.StereoSpread` | `WaveTableOscillator.StereoSpread` | — | wired (no L2 receipt) |
| `L0` | `uvi.xml.param.WaveTableOscillator.StereoSpreadMode` | `WaveTableOscillator.StereoSpreadMode` | — | missing |
| `L2` | `uvi.xml.param.WaveTableOscillator.WaveIndex` | `WaveTableOscillator.WaveIndex` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_wavetable_oscillator_wave_index_and_fm` (`4f10c20045`) |
| `L0` | `uvi.xml.param.WaveTableOscillator.WaveIndexSpread` | `WaveTableOscillator.WaveIndexSpread` | — | missing |
| `L2` | `uvi.xml.param.WavefolderFX.Bypass` | `WavefolderFX.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WavefolderFX.Symmetry` | `WavefolderFX.Symmetry` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WavefolderFX.Timbre` | `WavefolderFX.Timbre` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.Bypass` | `WhiteChorus.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.Crossover` | `WhiteChorus.Crossover` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.Depth` | `WhiteChorus.Depth` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.Edge` | `WhiteChorus.Edge` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.LowGain` | `WhiteChorus.LowGain` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.Mix` | `WhiteChorus.Mix` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.Mode` | `WhiteChorus.Mode` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.NumVoices` | `WhiteChorus.NumVoices` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.Speed` | `WhiteChorus.Speed` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.Tone` | `WhiteChorus.Tone` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.WhiteChorus.Trim` | `WhiteChorus.Trim` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Widener.Bypass` | `Widener.Bypass` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Widener.Delay` | `Widener.Delay` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Widener.HighSelfGainSide` | `Widener.HighSelfGainSide` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Widener.HighShelfFreqSide` | `Widener.HighShelfFreqSide` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.Widener.Width` | `Widener.Width` | — | L2 `crates/format/uvi/tests/w4_uvi_fx_parity.rs::uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine` (`2cdb18ee26`) |
| `L2` | `uvi.xml.param.XpanderFilter.Algorithm` | `XpanderFilter.Algorithm` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.XpanderFilter.Bypass` | `XpanderFilter.Bypass` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.XpanderFilter.DistortionType` | `XpanderFilter.DistortionType` | — | missing |
| `L1` | `uvi.xml.param.XpanderFilter.Drive` | `XpanderFilter.Drive` | — | wired (no L2 receipt) |
| `L2` | `uvi.xml.param.XpanderFilter.Fat` | `XpanderFilter.Fat` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L2` | `uvi.xml.param.XpanderFilter.Freq` | `XpanderFilter.Freq` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.XpanderFilter.KeyTracking` | `XpanderFilter.KeyTracking` | — | missing |
| `L2` | `uvi.xml.param.XpanderFilter.Mode` | `XpanderFilter.Mode` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |
| `L0` | `uvi.xml.param.XpanderFilter.Oversampling` | `XpanderFilter.Oversampling` | — | missing |
| `L2` | `uvi.xml.param.XpanderFilter.Q` | `XpanderFilter.Q` | — | L2 `crates/app/host/tests/parity_l2_proofs.rs::uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq` (`4f10c20045`) |

</details>

