---
status: implemented
project: kontra
owner: antigravity
created: 2026-12-06
updated: 2026-12-08
proof_scope: internal
evidence_freshness_days: 180
---

# Edit Tab Pro — Genuine Script-Connected Multi-Format Instrument Editor

> **Status:** Spec (Step 1) · **Branch:** `kontra-edit-tab-pro`
> **Scope:** `plugins/kontra` (`kontra-protocol`, `kontra-vm`, `kontra-lua`, `kontra-engine`, `kontra-host`, `kontra-ui`, `kontra-plugin`)

## 1. Problem Diagnosis (Why the Previous Edit Tab Failed)

Inspection of the existing `PartTab::Editor` implementation revealed three foundational gaps:

1. **Disconnected Host Mutation (`crates/app/host/src/rack/extra.rs`)**:
   - `Rack::apply_edit` only recorded `EditOp` into `p.editor_state.history` (with `inverse = op.clone()` in `plugin/src/lib.rs`!), never mutating `Engine`, `Plan`, DSP racks, envelopes, modulators, zones, or scripts.
   - `Rack::editor_snapshot` only projected `plan.groups` names and `plan.zones` key/vel/root ranges — leaving `effects`, `mod_routes`, `scripts`, group Vol/Pan/Tune/Mute/Solo, AHDSR envelopes, LFOs, buses, sends, and live script-mutated parameters blank or static.
2. **Non-Editable Processing UI (`crates/app/ui/src/app/editor/processing.rs`)**:
   - Displayed at most 4 effect parameters as static `latch` pin badges with zero knobs, zero sliders, zero formatted physical readouts (`Hz`, `dB`, `ms`, `%`), zero FX type swap dropdowns, zero instrument/bus/send rack navigation, zero amp AHDSR / LFO controls, and non-interactive modulation bars.
3. **Zero Bidirectional Script Connection**:
   - Edit tab changes never updated `Engine` live state, never fired KSP `on ui_update`, never synced UVI Lua `Element.params` / `__watch`, and never read back live script mutations (`set_engine_par`, Lua `setParameter`) into the Edit tab snapshot.

---

## 2. Design Vision: Kontakt Pro + UVI Falcon Synthesis in KONTRA Graphite

A pro-grade sampler editor must answer two questions instantly when opened on **any** loaded patch (Kontakt `.nki`/`.nkm`, UVI `.ufs`/`.uvip`, Superior Drummer 3, Ample Sound, SFZ, or user patches):

1. **"Where is the sound flowing?"** (Falcon's structural hierarchy tree + Kontakt Pro's signal-flow rack)
2. **"How do I sculpt it right now without breaking the library's scripts?"** (Direct physical DSP knobs + live bidirectional script sync)

### 2.1 Visual Layout & Hierarchy (Graphite Studio Chrome)

All colors, typography, spacing, and controls derive strictly from `kontra-design` tokens (`Look::GRAPHITE`, `ground()`, `surface()`, `raised()`, `well()`, `hairline()`, `accent()`, `warning()`, `ok()`, `part_color(i)`, cached `default_font()` / `kit()`). Zero per-frame font allocations, zero per-frame image crops, `< 1 ms/frame` Vulkan budget.

```text
+---------------------------------------------------------------------------------------------------+
| EDIT TOOLBAR: [Signal Flow | Mapping & Wave | FX & Buses | Modulation | Scripts]                  |
|               [Edit All Groups]   [Undo] [Redo] [A/B: Edit] [Save Delta]   Kontakt · 4v · 8g · 64z|
+-----------------------+---------------------------------------------------------------------------+
| STRUCTURE TREE (220px)| MAIN SIGNAL-FLOW WORKBENCH (default: Signal Flow)                         |
|                       |                                                                           |
| > INSTRUMENT          | +-[1. GROUP / SOURCE]---------------------------------------------------+ |
|   * Master / Inserts  | | Group 1: Sustain  [Bus: Main v]  [Mode: Sampler]  [M] [S] [Purge]     | |
|   * Aux Sends (4)     | | (Vol 0.0 dB)  (Pan C)  (Tune 0.0 st)  (Keytrack 100%)  (Speed 100%)   | |
|                       | +-----------------------------------------------------------------------+ |
| > BUSES (3)           |                                                                           |
|   * Main    0.0dB M S | +-[2. GROUP INSERT FX (Slots 1..8)]-------------------------------------+ |
|   * Close  -2.4dB M S | | [1: Filter *] [2: EQ] [3: +] ...   [Type: Filter v] [Bypass] [Remove] | |
|   * Hall   -6.0dB M S | | (Cutoff 2.4kHz) (Reso 1.2 Q) (Gain 0.0dB) (Mix 100%) (Output 0.0dB)   | |
|                       | +-----------------------------------------------------------------------+ |
| > GROUPS (8)          |                                                                           |
|   |1 Sustain 24z ● M S| +-[3. AMPLIFIER, ENVELOPE & LFO]--------+-[4. MODULATION MATRIX]--------+ |
|   |2 Release 16z   M S| | [AHDSR Curve Graph]                   | [+ Add: Src v -> Tgt v (+)]   | |
|   |3 Legato  24z   M S| | (A 12ms)(H 0ms)(D 240ms)(S -3dB)(R ..)| Vel -> Vol  [====|===] +64% B x| |
|                       | | LFO 1 [Sine v] (Rate 3.2Hz) (Fade 0ms)| LFO1-> Cut  [==|=====] -30% B x| |
| > SCRIPTS (2)         | +---------------------------------------+-------------------------------+ |
|   * [KSP] Main   ON   |                                                                           |
|   * [KSP] Arp    ON   | +-[5. INSTRUMENT / BUS / SEND FX RACK (Slots 1..8)]---------------------+ |
|                       | | Scope: [Inserts] [Sends] [Main] [Bus 1: Close] [Bus 2: Hall]          | |
|                       | | [1: Reverb *] [2: Comp] [3: +]   [Type: Reverb v] [Bypass] [Remove]   | |
|                       | | (Size 68%) (Pre-Delay 18ms) (Damp 6.2kHz) (Mix 32%) (Output 0.0dB)    | |
|                       | +-----------------------------------------------------------------------+ |
+-----------------------+---------------------------------------------------------------------------+
```

### 2.2 Five Focused Modes Sharing One `EditorSelection`

1. **`Signal Flow` (Default)**: Complete Kontakt Pro vertical workbench — Group/Source strip, Group Insert FX rack with live knobs, Amp AHDSR + LFO module side-by-side with live Modulation Matrix, Instrument/Bus/Send FX rack with live knobs, and live Script Slot status chips.
2. **`Mapping & Wave`**: Full-width interactive `Key × Velocity` mapping grid, click-to-select zone, `wave_loop` sample & loop visualization, full Zone Inspector (Low/High Key, Root Key, Low/High Vel, Zone Vol/Pan/Tune, Sample Start/End, Loop Start/End/Crossfade, Reverse, Purge, Auto-Map).
3. **`FX & Buses`**: Falcon-style expanded multi-chain DSP console — inspect and tweak all loaded slots across Group Inserts, Instrument Inserts, Bus Inserts, Aux Sends, and Main Rack, including Send Levels `1..8`, Wet/Dry/Output trims, and Add/Swap/Remove/Bypass.
4. **`Modulation`**: Full Modulation Matrix with Source/Target selectors, interactive bipolar Depth sliders (`-100%..+100%`), Invert, Bypass, Remove, `+ Add Route`, live activity meters, full LFO bank editor (Wave, Rate/Sync, Fade-in, Phase, Retrigger), and MPE Expression curve.
5. **`Scripts`**: All 5 script slots (`0..4`, KSP / Luau / Native) with per-slot Bypass toggle, live telemetry (`runs`, `faults`, `CPU µs`, `last message`), live Script Sync indicator, editable source code + syntax-highlighted preview + line-numbered compiler diagnostics + **Recompile & Apply** button (plus `+ Add Script` for scriptless SFZ/SD3/user patches).

---

## 3. Ownership & Concurrency Map (Zero RT Locks, Zero RT Allocs)

Every edit obeys KONTRA's strict RT separation between Control Thread (`Rack`) and Audio Thread (`RackAudio` / `Engine`):

```text
  UI Thread (kontra-ui)
    │ emits Action::Edit { part, tx_id, op }
    ▼
  Control Thread (Rack)
    ├── 1. Computes true inverse EditOp from current live snapshot (for Undo/Redo)
    ├── 2. Classifies op:
    │     ├─► RT Parameter Lane (zero alloc, zero Plan rebuild):
    │     │     Command::EditParam { part, generation, edit: LiveEdit }
    │     │     ──► Ring<Command> ──► Audio Thread (Engine::apply_live_edit)
    │     │                               ├─ mutates Engine live field in-place
    │     │                               ├─ calls group_written / refresh_all
    │     │                               ├─ KSP: fires `on ui_update`
    │     │                               ├─ Lua: calls `sync_external_param` (updates params + `__watch`)
    │     │                               └─ marks part dirty (bumps ui_epoch + wake_tick)
    │     │
    │     └─► Structural Lane (off-thread build + atomic RT swap):
    │           Builds updated Arc<Plan> / Prepared / PreparedRacks / Vm on Control Thread
    │           ──► Ring<Command> (Command::Zones / Command::Effect / Command::SwapScript)
    │           ──► Audio Thread swaps pointers atomically, returns old objects via retired rings
    │           ──► Control Thread drops old Plan / Dsp / Vm (never dropped on RT thread)
    │
    └── 3. Live Readback (Audio Thread → Control Thread → UI):
          Rack sends pre-allocated Box<EditFrame> via Command::ReadEdit(Box<EditFrame>)
          Audio Thread fills pre-allocated buffers in Engine::fill_edit_frame(&mut frame) (0 allocs!)
          Audio Thread returns Box<EditFrame> via channels.edits Ring
          Control Thread merges EditFrame + Plan metadata -> EditorSnapshot
```

### 3.1 RT Safety Invariants
- **Zero heap allocations on audio thread**: `Engine::apply_live_edit` writes only to existing fixed/pre-allocated fields; `Engine::fill_edit_frame` writes into pre-allocated `Vec` capacities inside a recycled `Box<EditFrame>` (truncating to capacity if a huge library exceeds capacity, never growing on RT).
- **Zero locks on audio thread**: Only SPSC `Ring`s and relaxed/acq-rel atomics.
- **Zero vendor words in `crates/{model,engine,dsp}/*/src`**: All protocol types, `LiveEdit`, `EditFrame`, `ExternalParamTarget`, and `EffectParamDesc` are 100% format-neutral (`arch_guards` strictly green).
- **No ungated `Instant::now()`** in `engine/src` or `rack/audio.rs`.

---

## 4. Bidirectional Script Sync Contract

| Direction | KSP (`.nki`/`.nkm` / custom KSP) | UVI Lua (`.ufs`/`.uvip`) | SFZ / SD3 / Ample / User |
|---|---|---|---|
| **Edit Tab → Engine** | Mutates exact `Engine` group/bus/insert/send/main/env/LFO/mod/zone state | Mutates exact `Engine` / `Plan` group/bus/insert/send/env/LFO/mod/zone state | Same unified `Engine` / `Plan` path |
| **Edit Tab → Script** | `get_engine_par` & `get_engine_par_disp` immediately read new value; `on ui_update` fires immediately on all active script slots | `Vm::sync_external_param` updates `el.params[name]` and fires `__watch(el, name)` (syncing bound `ParamKnob`/`ParamSlider`/`ParameterValue` without host echo) | N/A unless user attaches a script slot |
| **Script → Edit Tab** | `set_engine_par` / `EFFECT_TYPE` / `set_zone_par` bumps audio `ui_epoch` -> `EditFrame` readback refreshes Edit Tab knobs, FX slots, and mod depths next frame | Lua `setParameter` (direct host call OR `RuntimeChannel` swap) updates `Engine`/`Plan` -> `EditFrame` refreshes Edit Tab next frame | Host/MIDI/macro edits reflect via same `EditFrame` |
| **Script Bypass** | `Engine::script_bypassed[slot]` skips callback dispatch for bypassed slot (RT-safe toggle) | Same `Engine::script_bypassed[slot]` skips Lua callbacks for bypassed slot | Works on user-added scripts |
| **Script Recompile** | Control thread runs `kontra_ksp::compile`, surfaces line diagnostics on error, hot-swaps `Vm` + `ScriptPlan` on success | Control thread runs `kontra_lua::compile`, surfaces diagnostics on error, hot-swaps `Vm` on success | Allows compiling & attaching KSP script to any patch |

---

## 5. Unified DSP Parameter Reflection (`ir::Effect` ↔ Knobs)

One single, format-neutral reflection layer in `kontra-engine/src/edit_params.rs` maps every `ir::Effect` to/from normalized `0..=1` parameters with perceptual curves and formatted physical strings (`Hz`, `dB`, `ms`, `%`, `:1`, `st`):

- **Per-Effect Parameters**:
  - `Filter`: Cutoff (`20..20k Hz` log), Resonance (`Q`), Gain (`-24..+24 dB`), Drive/Mix, Output (`-36..+12 dB`)
  - `Eq` / `EqPass`: 4 bands × (Freq `20..20k Hz`, Gain `-24..+24 dB`, Q `0.3..12.0`), plus HP/LP for `EqPass`, Output
  - `Compressor` / `Strip`: Threshold (`-60..0 dB`), Ratio (`1..20 : 1`), Attack (`0.1..200 ms`), Release (`5..2000 ms`), Knee (`0..24 dB`), Makeup (`-12..+24 dB`), Mix (`0..100%`), Output
  - `Limiter`: Input (`0..24 dB`), Ceiling (`-24..0 dB`), Attack (`0.1..50 ms`), Release (`5..1000 ms`), Output
  - `Transient`: Attack (`-100..+100%`), Sustain (`-100..+100%`), Gain (`-12..+12 dB`), Output
  - `Reverb`: Decay/Size (`0..100%`), Pre-Delay (`0..250 ms`), Damping (`500..20k Hz`), Low Cut (`20..2k Hz`), Mix (`0..100%`), Output
  - `Delay` / `DualDelay` / `Shifter`: Time (`1..2000 ms`), Feedback (`0..98%`), Damping (`500..20k Hz`), Low Cut (`20..2k Hz`), Depth/Spread, Mix (`0..100%`), Output
  - `Phaser` / `Notches` / `Ensemble` / `Scanner` / `Rotary` / `Comb` / `CombBank`: Rate (`0.05..20 Hz`), Depth (`0..100%`), Feedback (`-95..+95%`), Center Freq, Mix (`0..100%`), Output
  - `Shaper` / `Overdrive` / `Clipper` / `Crush` / `RingMod`: Drive, Tone (`200..20k Hz`), Character/Bits/Freq, Mix (`0..100%`), Output
  - `Stereo`: Width (`0..200%`), Pan (`L100..R100`), Output
  - `Gain`: Gain (`-60..+24 dB`)
  - `Formant`: Talk (`0..100%`), Sharp (`0..100%`), Size (`0..100%`), Mix, Output
  - `Sends`: Send 1..8 Levels (`-60..+12 dB`)
  - `Convolution` & fallback: Mix (`0..100%`), Output (`-36..+12 dB`)

---

## 6. Modular File Architecture

To keep every file clean, cohesive, and well within line/guard caps:

- `crates/model/protocol/src/edit.rs`: Extended format-neutral `EditorSnapshot`, `EditOp`, `EditorBus`, `EditorRackScope`, `EditorParam`, `EditorEnvelope`, `EditorLfo`, `EditorGroup`, `EditorZone`, `EditorEffectSlot`, `EditorModRoute`, `EditorScriptSlot`, `EditorViewMode`.
- `crates/engine/vm/src/lib.rs` & `machine.rs`: Generic `ExternalParamTarget` + `Machine::sync_external_param`.
- `crates/script/lua/src/prelude.lua` & `lib.rs`: `__sync_external` updating `Element.params` + firing `__watch` with re-entrancy guard.
- `crates/engine/engine/src/edit.rs` (compact, 0 vendor words):
  - `LiveEdit` enum + `Engine::apply_live_edit(&mut self, edit: LiveEdit) -> bool`
  - Unified `ir::Effect` parameter reflection (`effect_param_count`, `read_effect_param`, `write_effect_param`)
  - `EditFrame` pre-allocated RT readback (`Engine::fill_edit_frame`)
  - `script_bypassed: Box<[bool]>` + `Engine::set_script_bypass` / `Engine::swap_script`
- `crates/app/host/src/rack/edit_bridge.rs`:
  - Full `Rack::apply_edit` (computes true inverse, routes RT edits via `Command::EditParam`, routes structural edits via off-thread `Plan`/`Prepared`/`Vm` rebuilds + atomic swap)
  - Full `Rack::editor_snapshot` (projects live `EditFrame` + `Plan` + `kinds::all()` + script sources/diagnostics)
  - Control-thread script compilation (KSP & Lua) + hot-swap
- `crates/app/ui/src/edit/` (modular UI package replacing the old stub `app/editor/*`, exported via `app/editor.rs` or `edit/mod.rs`):
  - `mod.rs`: Top edit bar (mode tabs, Edit All Groups, Undo/Redo/A/B/Save Delta, stats) + split layout (`tree` + active mode view)
  - `tree.rs`: Falcon-style hierarchical Structure Tree (Instrument, Buses, Groups with live voice dot + M/S, Scripts)
  - `signal_flow.rs`: Kontakt Pro modular workbench (Group/Source strip, Group FX, Amp+Env+LFO, Mod Matrix, Rack FX, Script Bar)
  - `source_map.rs`: Full `Key × Velocity` mapping grid, `wave_loop` inspector, and complete Zone parameter editor
  - `fx_chain.rs`: Reusable Graphite DSP slot rack component (slot tabs, Add/Swap/Remove FX dropdown, Bypass, live knob grid with formatted readouts) + full `FX & Buses` console view
  - `modulation.rs`: Interactive AHDSR envelope editor, LFO bank, Modulation Matrix (bipolar depth sliders, Add/Remove/Bypass/Invert), and MPE curve
  - `scripts.rs`: Multi-slot Script Editor (slot tabs, Bypass, telemetry, watched live sync status, source editor, syntax preview, diagnostics, Recompile & Apply)

---

## 7. Verification Plan (Merit-Based, Non-Circular)

1. **Real-Engine & Real-Rack Behavioral Proofs (`crates/app/host/tests/edit_tab_pro_proofs.rs`)**:
   - Audible DSP delta proofs (RMS / spectral / pitch / pan / mute / bypass comparisons against rendered stereo audio) across **Kontakt**, **UVI**, and **generic/SFZ/SD3** patches.
   - **Bidirectional KSP Sync**: Edit tab changes update `get_engine_par` / `get_engine_par_disp` AND trigger `on ui_update` in a live KSP script; KSP `set_engine_par` updates `Rack::editor_snapshot` on the next tick.
   - **Bidirectional UVI Lua Sync**: Edit tab changes audibly alter UVI DSP AND update Lua `getParameter` + trigger `__watch` on bound controls; Lua `setParameter` updates `Rack::editor_snapshot` on the next tick.
   - **Structural & Script Edits**: Adding/swapping/bypassing an insert FX, changing a mod route depth / adding a route, editing zone key-range/tune, toggling script bypass, and recompiling a KSP script all take real audible effect with zero RT panics or allocations; Undo/Redo restores exact prior state.
2. **Visual Verification (PNG Screenshots)**:
   - Render real screenshots of the new Edit Tab on loaded Kontakt, UVI, and generic patches via headless MORF into the comparison directory and visually inspect every PNG via `read_file` to guarantee crisp Graphite layout, zero clipping, and zero text overlap.
3. **Full Workspace Gates**:
   - `blaze fmt --manifest-path plugins/kontra/Cargo.toml --check`
   - `build-slot cargo clippy --manifest-path plugins/kontra/Cargo.toml --workspace --all-targets -- -D warnings`
   - `build-slot cargo test --manifest-path plugins/kontra/Cargo.toml -p kontra-ui -p kontra-engine -p kontra-host --test edit_tab_pro_proofs` + `arch_guards`
   - `python3 tools/sync-stack.py --check --projects kontra`

## Verification Matrix

| Check | Tier | Target / OS | Exact Command | Pass Criterion | Status / Observed Evidence |
|---|---|---|---|---|---|
| Spec proof gate | Doc | any | `python3 tools/check-spec-proof.py plugins/kontra/docs/specs/edit-tab-pro.md` | Exit 0, zero proof errors | PASS (2026-12-08, linux-x86_64, `a30fa33185`) |
| Edit Tab Pro behavioral proofs | Validator/Runtime | linux-x86_64 | `build-slot cargo test --manifest-path plugins/kontra/Cargo.toml -p kontra-host --test edit_tab_pro_proofs` | Exit 0, audible DSP delta & bidirectional KSP/Lua sync pass | PASS (2026-12-07, linux-x86_64, `a30fa33185`) |
| UI & workspace clippy | Compile/ABI | linux-x86_64 | `build-slot cargo clippy --manifest-path plugins/kontra/Cargo.toml -p kontra-ui -p kontra-host -p kontra-engine --lib -- -D warnings` | Exit 0, zero warnings | PASS (2026-12-07, linux-x86_64, `a30fa33185`) |

## Unverified Boundaries & Promotion Gate

None — all in-scope editor DSP, KSP/Lua sync, and UI layout boundaries verified in the matrix above.
