# KONTRA Core-Split Roadmap

This document tracks the architectural separation between **Matari Audio KONTRA**
(the zero-DRM, Apache-2.0 open-source sampler) and the proprietary/third-party
format compatibility layer (`compat` / `kontra-compat`).

## Target Product Boundary

| Edition | Build Command | Formats Included | Proprietary / DRM Crates |
|---|---|---|---|
| **Matari Audio KONTRA (Open Source)** | `cargo build -p kontra-plugin --no-default-features --features clap,vst3,matari`<br>`cargo build -p kontra-plugin --no-default-features --features standalone,matari --bin kontra-standalone` | `.kontra` v2 native, SFZ, DecentSampler, SoundFont 2 (`.sf2`), Hydrogen (`.h2drumkit`) + open audio codecs (WAV/AIFF/FLAC/OGG/MP3) + Lua scripting (`kontra-lua`) | **0** (`kontra-format-{kontakt,uvi,ample,toontrack}`, `kontra-kontakt-effects`, `kontra-ksp`, `ni-file`, `uvi-file`, `ncw`, `kontra-fastlz`, `aes` all absent from normal dependency graph) |
| **KONTRA Compat (Default Monorepo Build)** | `cargo build -p kontra-plugin` (`default = ["clap", "vst3", "compat"]`) | All open formats above + Kontakt, UVI/Falcon, Ample Sound, Toontrack, KSP | Enabled behind `compat` feature |

---

## Stage 1 — Logical & Mechanical Split (COMPLETED)

Every logical boundary, registry hook, feature gate, and mechanical CI guard is now in place:

1. **Lossless `.kontra` v2 native format (PR #1166):**
   - Native sampler format covering 56/56 effects, 16/16 generators, UI schema, seekable bundle, and linter (`crates/format/native`).
2. **4 open core-split registries + vector `StockSkin::Minimal` (PR #1169):**
   - `FormatRegistry` (`crates/format/common/src/format.rs`)
   - `LibraryDiscoveryProvider` (`crates/app/library/src/discover.rs`)
   - `FaceRendererRegistry` (`crates/app/face/src/registry.rs`)
   - Decoupled `ui-model` serde / `Binding::Macro` / `SwitchPage`
3. **`SampleCodecRegistry` & `kontra-stream -> ncw` severance (PR #1186):**
   - `kontra-stream` no longer depends on `ncw`; proprietary codecs plug into `SampleCodecRegistry`.
   - `ncw` is permanently removed from `kontra-stream`'s allowed edges in `tools/xtask/dag.toml`.
4. **Stage 1A — `compat` feature split across host/face/library/ui-pictures (PR #1198):**
   - Gated `kontra-format-{kontakt,uvi,ample,toontrack}`, `kontra-ksp`, and OS-registry/Kontakt executable discovery behind `default = ["compat"]` across `kontra-library`, `kontra-ui-pictures`, `kontra-face`, and `kontra-host`.
   - Added 46-effect neutral `core_defaults()` in `crates/app/host/src/kinds.rs` and end-to-end zero-DRM integration tests in `crates/app/host/tests/core_mode.rs` (`.kontra` v2, SFZ, DecentSampler, scratch instrument + audio).
5. **Stage 1B — Zero-DRM Matari Audio `kontra-plugin` build, `xtask` guard, & legal docs:**
   - Fixed `crates/app/host/src/kinds.rs` (`sidechain_bus: None` in `core_defaults()`).
   - Forwarded `compat` cleanly through `kontra-ui-view` -> `kontra-ui` -> `kontra-plugin` and added `matari` open-source edition branding (`plugin/Cargo.toml`, `plugin/src/lib.rs`, `crates/app/ui/src/app/settings.rs`) while keeping existing `compat` DAW plugin IDs (`audio.matari.kontra-v3` / `Knt3`) intact.
   - Removed `[resolver] feature-unification = "workspace"` from `plugins/kontra/.cargo/config.toml` so workspace tools/tests (`kontra-inspect`, `ui-shots`) can never silently re-enable `compat` during `--no-default-features` builds.
   - Added `[zero_drm]` mechanical verification in `tools/xtask/dag.toml` and `tools/xtask/src/deps.rs`: `cargo xtask deps-check` now fails immediately if any forbidden proprietary/DRM crate appears in the normal dependency tree of `kontra-plugin --no-default-features --features clap,vst3,matari` or `kontra-host --no-default-features`.
   - Refreshed `docs/LEGAL.md` and `THIRD_PARTY.md` to reflect real `compat`/`matari` builds, `vendor/uvi-file` provenance, `LicenseRef-TruceLicense-1.0` §§2.2–2.3, and the current MPL-2.0 Symphonia inventory (including `symphonia-bundle-mp3`).

---

## Stage 2 — Physical Repository Split Checklist

Execute these concrete steps when splitting the public `Matari-Audio/KONTRA` repository from the separate `kontra-compat` package/repo:

- [ ] **1. Extract `compat`-only crates into a separate `kontra-compat` workspace:**
  - Move `crates/format/{kontakt,uvi,ample,toontrack,kontakt-effects}`, `crates/script/ksp`, `crates/base/fastlz`, `vendor/{ni-file,uvi-file,ncw}`, `tools/re/`, and `docs/re/` out of the open-core tree.
  - Register proprietary formats, codecs, discovery providers, and face renderers from `kontra-compat` against the Stage 1 public traits (`SampleCodecRegistry`, `FormatRegistry`, `LibraryDiscoveryProvider`, `FaceRendererRegistry`).
- [ ] **2. Strip remaining `compat` shims and `dev-dependencies` from open-core manifests:**
  - Remove `[features] compat` blocks and optional `compat` deps from `kontra-{library,ui-pictures,ui-view,ui,face,host,plugin}`.
  - Remove `dev-dependencies` on `kontra-ksp` (`plugin/Cargo.toml`) and `kontra-kontakt-effects` (`crates/app/host/Cargo.toml`), and move `compat`-specific integration tests (`host/tests/{formats,ksp_*,uvi_*,...}`, `face/tests/{conflux_nui_proofs,pb_ui_fidelity_proofs}`, `ui/examples/app_shot.rs` Toontrack branch) into `kontra-compat`.
- [ ] **3. Switch public mirror from `rsync` (`DerpcatMusic/KONTRA`) to Copybara (`Matari-Audio/KONTRA`):**
  - Update `tools/projects.toml` and `tools/sync-stack.py` to configure a Copybara `copy.bara.sky` mirror targeting `Matari-Audio/KONTRA` with an explicit exclusion/allowlist guaranteeing zero `vendor/{ni-file,uvi-file,ncw}`, zero `docs/re/`, and zero `tools/re/` ever cross the mirror boundary.
- [ ] **4. Public CI, clean license bundle, & open-source release artifacts:**
  - Run `cargo xtask deps-check`, `cargo clippy -p kontra-plugin --no-default-features --features clap,vst3,matari --lib -- -D warnings`, and `cargo check -p kontra-plugin --no-default-features --features standalone,matari --bin kontra-standalone` in public CI.
  - Regenerate `Cargo.lock` and run `python3 tools/licenses.py` against the open-core workspace: verify 0 unlicensed crates (`ni-file` gone) and clean MPL-2.0 covered-source archiving for `symphonia*` + `option-ext`.
- [ ] **5. Finalize coexisting DAW plugin identity policy:**
  - Confirm whether the standalone open-source `Matari-Audio/KONTRA` release keeps `audio.matari.kontra-v3` / `Knt3` (drop-in upgrade) or allocates a distinct CLAP/VST3/AU identifier when installed side-by-side with `kontra-compat`.
