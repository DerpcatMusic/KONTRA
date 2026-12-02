---
status: draft
project: kontra
owner: claude
created: 2026-12-01
updated: 2026-12-01
proof_scope: internal
evidence_freshness_days: 180
---

# Mixers: the rack mixer above the keyboard, and a mixer per patch

## Problem & Goal

- **Problem:** KONTRA has one mixer, a separate tab (`crates/app/ui/src/app/mixer.rs`)
  with one strip per rack part. Kontakt shows its output mixer docked above the
  keyboard, and every patch format has an internal mixer: Kontakt instrument
  buses with inserts, send and main effects; UVI layers with inserts and aux
  effects; Superior Drummer mic channels, buses and sends
  (`toontrack-format.md`). KONTRA translates all of these into IR buses
  (`ir::Bus`: inserts, sends, routes), but the editor cannot show or edit
  them: `app::Part` has no bus list.
- **Goal:** two mixers, one implementation each, no format branches:
  1. **Rack mixer:** the existing part strips, docked above the keyboard as a
     panel the header toggles (Kontakt's layout), not a tab.
  2. **Patch mixer:** for the selected part, a strip per IR bus of its
     instrument plus its main/insert/send racks: level, pan, mute, solo,
     meter, inserts (bypass, remove, replace), sends, output.
- **Plan reference:** `docs/architecture-v3/14-UNIFIED-UI-IR.md` (U3,
  `Binding::Param`); `effect-racks-on-audiograph.md` (one routing path).

## Measured facts

| # | Fact | Where |
|---|---|---|
| M1 | Mixer is a tab beside Rack and Report; the keyboard sits under the work area. | `app.rs` `main`, `view` |
| M2 | A strip binds part volume/pan/solo/mute/output through `Action::{Volume, Pan, Solo, Mute, Output}`; meters read `Part::level`. | `app/mixer.rs` `channel` |
| M3 | `app::Part` carries groups, zones and sounds, but no buses. | `app.rs` `Part` |
| M4 | IR buses exist and are emitted by Kontakt (`format/kontakt/src/effects.rs`), UVI (`format/uvi/src/program/routing.rs`) and native formats. Every instrument routes through `GraphRuntime`. | grep, `effect-racks-on-audiograph.md` |
| M5 | Live addressing exists: `ir::Scope::{Bus, Instrument}`, `EnginePar::{Volume, Pan, EffectBypass, EffectOutput, SlotKind, SendLevel, OutputChannel}`, `ui_model::Binding::{Param, Meter { bus }}`. | `ir/src/address.rs`, `engine_par.rs`, `ui-model` |
| M6 | KONTRA reports one stereo output to scripts (`NumOutputChannels` = 2); plugin ports are one stereo pair per part (16). | `engine/src/script.rs`, `host/src/rack.rs` |

To measure before UI work (oracle screenshots, same window size): Kontakt 8
output mixer panel and instrument bus view; UVI Workstation mix page. Copy
their anatomy (strip order, sections, sizes from content), not their
pixels; the Original look follows them, the KONTRA look keeps our tokens.

## Design

### Axioms
- **One model.** Both mixers draw one `MixerModel` (strips, each: name,
  kind, level, pan, mute, solo, meter, inserts, sends, output). The host
  derives it from the loaded `ir::Instrument` / `AudioGraph`, never from a
  format. Formats only name buses (already in IR).
- **One strip widget.** The rack strip and the bus strip are the same
  widget with different bindings (`Action::*` for parts, `Scope::Bus` +
  `EnginePar` for buses).
- **Edits are parameter writes.** Bypass, remove (empty slot), replace
  (`SlotKind`), send level and output are live `EnginePar` writes, saved with
  the part's preset like other user edits. No re-translation.
- **Everything listed and editable.** A strip lists every effect unit on
  its track, whatever the format: its bus's inserts, the instrument racks
  it runs through, and every group chain feeding its bus (filters and EQ a
  translator put on a group count). Each unit takes bypass, remove and
  replace; none shows as fixed. A unit the engine cannot edit in place gets
  a format-neutral address (`ir::RackAt`) or an off-thread rebuild, never a
  read-only row. What still cannot be edited shows its reason on hover.

### Units (each its own PR, smallest first)

1. **Dock.** Move the rack mixer from the tab to a collapsible panel between
   the work area and the keyboard, toggled from the header; panel height from
   its content (fader + meter + labels), resizable. Proof: shots at min,
   default, 1.8× default; tabs drop to Rack, Report.
2. ✅ #440 **`MixerModel` publication.** Host derives strips from the part's IR
   buses and racks; `Part` gets `mixer: MixerModel`; meters per bus via the
   existing `Binding::Meter { bus }` path. Proof: a Kontakt instrument with
   several buses and a UVI program with aux effects list the right strips
   (counts derived from their IR, not pinned).
3. ✅ #442 **Patch mixer view.** Selected part's strips in the same dock (a
   rack/patch switch, or the part's strip opens its patch strips). Level,
   pan, mute, solo first. Proof: moving a bus fader changes that bus's
   render level by the shown dB (null test).
4. ✅ #444 **Inserts and sends.** Per strip: insert slots (bypass, remove, replace
   by `SlotKind`), send levels. Proof: removing a reverb send nulls against
   a render of the instrument without that effect.
5. ✅ #450 **Bus outputs.** Plugin ports per bus, `NumOutputChannels` from them
   (shared with Kontakt multi-out scripts and Superior Drummer). Proof: a bus
   routed to output n renders only on port n.
   `ir::Bus::output` names a bus's stem; `racks::graph::lower` gives each used
   stem its own `Output`, and the host maps stem n to the part's port + n. Stem
   0 alone runs the instrument insert, send and main racks, so a bus on stem
   n > 0 skips them, as Kontakt does for a bus routed to an output; the Kontakt
   translator encodes that and still reports a bus routed to output 0 (which
   keeps the racks here). `$ENGINE_PAR_OUTPUT_CHANNEL` on a bus routes it in
   `on init` (the graph is lowered again after init); later writes are refused,
   as a stem changes the graph. The strip shows its stem; it is not edited here.
6. ✅ #461 **Persistence.** Every mixer edit (bus fader, pan, send level, mute,
   solo, insert bypass, send-levels slot level, removed slot) is kept as a
   `MixerEdit` (absolute value, file form) on the part, saved in the project
   state (`SavedPart::mixer`) and in user presets (`UserPreset::mixer`). The
   edits go into the plan before every engine is built on it (load, restart,
   a script's plan edit: `mixer::put`), with no translation again, and over
   every model derived again (`Mixer::with_edits`); mute and solo are sent to
   each fresh engine. A typed replace stays saved as the part's slot types.
   Proof: edit, save state and preset, reload: same `MixerModel`, render
   nulls against the edited part.
7. **Every unit listed and editable.** Bus 0's own rack gets the address
   `ir::RackAt::MainBus` (KSP's `RackAt::Bus(n)` is plan bus `n + 1`), so it
   takes in-place bypass and swaps like any bus. Each group chain's slots are
   listed on the strip of the bus the group feeds (`InsertSlot::rack` =
   `MixerRack::Group(g)`, `from` = the group's name). A group's chain runs per
   voice and has no slot to edit in place, so its edits rebuild that group's
   racks off the audio thread (`PreparedRacks::build`) and swap them with the
   plan, as a script's plan edit does. `inserts_locked` and the "Inserts
   fixed" row are gone. Proof: for a UVI program, an SFZ program and a
   Kontakt-shaped instrument, the listed units equal the plan's units (counted
   from the plan); bypassing each unit of every rack kind nulls against the
   instrument built without it.
8. **Replace offers one neutral kind set.** Every slot of every patch offers
   the same kinds (`kontra_host::kinds`): one default unit per IR
   `EffectKind` the engine builds on a bus, named by `mixer::effect_name`.
   The defaults are the effect-type table's reference units and plain
   defaults for kinds no table holds. A replace saves as
   `MixerEdit::Kind { rack, slot, kind }` by name, so it reloads whatever
   the patch's format. Proof: a UVI, an SFZ and a Kontakt-shaped part each
   replace an insert with a neutral kind, the render changes, and it comes
   back on reload; every offered kind builds in a slot, shows its name
   there and changes the render, except where its own settings rest it.
9. **Live bus output re-routing and strip hover tips.** Each routable bus
   strip's stem label opens an output menu (`Action::BusOutput`) offering
   `Main` and `+1`..`+(stems-1)` (`MixerModel::stems`). Re-routing builds the
   lowered `AudioGraph` off the audio thread (`Reroute::new` in `kontra-racks`),
   fades the moving bus down via its 3.7 ms fader (`ROUTE_FADE_S = 30 ms`),
   swaps the graph between blocks (`Reroute::finish`), restores the bus's mute
   for a click-free fade-in, and persists as `MixerEdit::Output`. Every tipped
   mixer label (strip title, stem route, read-only reason, send destination)
   carries a stable `.id(..)` through `tipped(...)` so MORF shows its hover
   tip. Proof: re-routing a playing bus moves audio to the new port with zero
   audio-thread allocations (`phase3_rt`) and no click above `CLICK_DB` (10 dB)
   or `CLICK_THRESHOLD` (`bus_route`); hovering every mixer label shows its tip
   and picking a stem emits `Action::BusOutput` (`kontra-ui`).

### Invariants
- No format branch in `ui`, `ui-view` or the host's mixer derivation.
- RT-safe: mixer edits are lock-free parameter writes; meters read published
  levels.
- Intrinsic UI and spacing tokens (`plugins/kontra/CLAUDE.md` UI rules).

### Non-goals
- New effect types, a free routing matrix, or group-to-bus re-routing (v1
  shows routing; it does not rewire it).
- Mixer automation lanes or snapshots.

## Verification Matrix

| Check | Tier | Target / OS | Exact Command | Pass Criterion | Status / Observed Evidence |
|---|---|---|---|---|---|
| Spec proof gate | Doc | any | `python3 tools/check-spec-proof.py plugins/kontra/docs/specs/mixers.md` | Exit 0, zero proof errors | PASS (2026-12-01, linux-x86_64) |
| Unit 1 dock layout | Validator/Runtime | linux-x86_64 | `build-slot cargo nextest run -p kontra-ui -E 'test(the_rack_mixer_docks_above_the_keyboard_and_resizes)'` + `app_shot` at min/default/1.8× | Dock between work area and keyboard at every size | PASS (2026-12-01, linux-x86_64, PR #437: 36/36 kontra-ui tests; dock 237.4px above 50px keyboard at 940×600, 1180×780, 2124×1404) |
| Unit 2 MixerModel & bus index/mute/solo | Validator/Runtime | linux-x86_64 | `build-slot cargo nextest run --cargo-profile dsp-dev -p kontra-host -E 'binary(mixer_model) \| test(an_attached_level_meter_shows_its_channel)'` | Kontakt multi-bus + UVI aux derive strips from IR; bus meter matches `Scope::Bus(b)` (fails before); Kontakt bus 15 still meters (`BUSES` = 17); mute is a gain multiplier; host solo keeps a soloed bus's aux return open (fails before) | PASS (2026-12-01, linux-x86_64, PR #440: 5/5 named tests; clippy `-D warnings` clean) |
| Unit 3 patch mixer view & bus fader null test | Validator/Runtime | linux-x86_64 | `build-slot cargo nextest run --cargo-profile dsp-dev -p kontra-host -p kontra-ui -E 'test(patch_mixer_chevron) \| test(bus_fader_move)'` + `app_shot` (`mixer-patch`) | Inline chevron expands the part's bus strips with the shared strip widget; a bus fader move nulls against the 0 dB render scaled by the shown dB (< -90 dB at -12/-6/+3 dB) | PASS (2026-12-01, linux-x86_64, PR #442: 37/37 `mixer_model` + `kontra-ui` app/tokens tests; `mixer-patch` shots at 940×600, 1180×780, 2124×1404 checked) |
| Unit 4 inserts & sends | Validator/Runtime | linux-x86_64 | `build-slot cargo nextest run --cargo-profile dsp-dev -p kontra-host -p kontra-ui -E 'test(removing_a_reverb_send_nulls) \| test(a_mixer_bypasses_removes_and_replaces) \| test(patch_strip_inserts_and_sends)'` + `app_shot` (`mixer-patch`) | Removing a reverb send nulls against the instrument built without it, for an instrument send-levels slot and for a bus send into an aux (< -90 dB; kept reverb > -20 dB); bypass/remove/replace reach a script-free part's rack (both proofs fail with the path disabled); faders stay level beside effect rows | PASS (2026-12-01, linux-x86_64, PR #444: 40/40 `mixer_model` + `kontra-ui` app/tokens tests; `mixer-patch` shots at 940×600, 1180×780, 2124×1404 checked; engine line ratchet held at 15480) |
| Unit 5 bus outputs | Validator/Runtime | linux-x86_64 | `build-slot cargo nextest run -p kontra-host -p kontra-format-kontakt -p kontra-engine -E 'test(a_bus_routed_to_output_n) \| test(a_script_routes_a_bus) \| test(kt22_insert_bus_phase_invert) \| test(output_channels_and_disable_logging) \| test(dsp_primitives)'` + `app_shot` (`mixer-patch`) | A bus routed to stem 1 or 2 renders only on plugin port 1 or 2 (others < 1e-6) at 4× the main-stem level under a 0.25 main rack (racks skipped); a script's `on init` route grows the engine to 3 stems, plays only on stem 2 and reads back 2; the translator encodes output n > 0 with no loss note | PASS (2026-12-01, linux-x86_64, PR #450: named tests green; `mixer-patch` shots at 940×600, 1180×780, 2124×1404 checked ("Aux · +2" label); engine line ratchet lowered to 15479) |
| Unit 6 mixer edits persist | Validator/Runtime | linux-x86_64 | `build-slot cargo nextest run --cargo-profile dsp-dev -p kontra-host -E 'test(mixer_edits_save_with_the_part)'` | A UVI program (two layers, a send, an aux with two inserts) edited on every mixer path reloads from the project state and from a user preset with an equal `MixerModel` and a render that nulls (< -90 dB) against the edited part; the edits are audible (> -20 dB against the unedited part); fails with the edits not put back | PASS (2026-12-01, linux-x86_64, sha 2e61220b15: 9/9 `mixer_model` + 28 preset/state/recall named tests; fails with `mixer::put` disabled (model differs on restore); clippy `-D warnings` clean on host, library, plugin, inspect, window) |
| Unit 7 every unit listed & editable | Validator/Runtime | linux-x86_64 | `build-slot cargo nextest run --cargo-profile dsp-dev -p kontra-host -p kontra-ui -E 'test(every_effect_unit_of_a_part) \| test(every_listed_unit_takes_bypass) \| test(patch_strip_inserts_and_sends)'` + `app_shot` (`mixer-patch`) | UVI, SFZ (group filter) and Kontakt-shaped parts list every plan unit exactly once under its edit address; bypassing bus 0's rack, a bus insert, a group chain, the instrument insert and main racks each nulls (< -90 dB) against the instrument without that unit and differs from the unedited render; an SFZ group filter bypassed opens; the UI emits edits on bus 0's rack and a group's rack; fails with the bus-0 and group addresses removed | PASS (2026-12-01, linux-x86_64, sha 2448489b1d: 11/11 `mixer_model` + 33 `kontra-ui` app/tokens tests; negative run with the addresses removed fails (bus 0 bypass -9.1 dB); `mixer-patch` shots at 940×600, 1180×780, 2124×1404 checked: a group Filter row on "Close", dock +1 row, faders level; clippy `-D warnings` clean) |
| Unit 8 neutral replace kinds | Validator/Runtime | linux-x86_64 | `build-slot cargo nextest run --cargo-profile dsp-dev -p kontra-host -p kontra-ui -E 'test(any_patch_replaces_any_unit) \| test(every_offered_kind_builds) \| test(a_mixer_bypasses_removes_and_replaces) \| test(patch_strip_inserts_and_sends)'` | UVI, SFZ and Kontakt-shaped parts replace an insert with Filter, Lo-Fi and Reverb; each render changes (> -20 dB against the original) and the replace reloads from the project state to the same model and render; each of the 37 offered kinds shows its name in the slot and changes a hard-left sine under a running transport, and the kinds that do not are exactly those whose own settings are at rest (masher and slicer off, EQ at 0 dB, cascade wet 0, unity width) | PASS (2026-12-01, linux-x86_64, sha 2b3d37ab5c: 13/13 `mixer_model` + 31 `kontra-ui` app tests; the kind test failed first with 7 silent kinds of 38 (Comb, per voice only, dropped; Matrix needed an off-centre source); clippy `-D warnings` clean on host, library, ui, plugin) |
| Unit 9 live bus output & hover tips | Validator/Runtime | linux-x86_64 | `build-slot cargo nextest run -p kontra-host -p kontra-engine -p kontra-ui -E 'binary(bus_route) \| (binary(phase3_rt) & test(a_bus_moved)) \| binary(arch_guards) \| test(a_strip_output_menu) \| binary(tokens)'` + `app_shot` (`mixer-patch`) | Re-routing a playing bus moves audio from port 0 to port 2 with neither port clicking (< 10 dB second-difference burst, < `CLICK_THRESHOLD`), zero audio-thread allocations (`phase3_rt`), and `MixerEdit::Output` persists through JSON/`mixer::put`; hovering stem, read-only, title and send labels shows their tooltips and the output menu emits `Action::BusOutput`; engine line ratchet <= 15,479 holds | PASS (2026-12-01, linux-x86_64, sha 75b6407fda: `bus_route` 1/1, `phase3_rt` 1/1, `arch_guards` 8/8 (<= 15,479), `kontra-ui` 86/86; `mixer-patch` shots at 940×600, 1180×780, 2124×1404 verified; clippy `-D warnings` clean) |
| Full PR verification gate | Validator/Runtime | linux-x86_64 | `matari check origin/main --project kontra` | fmt, tests, clippy, ratchets green | PENDING |

## Unverified Boundaries & Promotion Gate

- Kontakt 8 / UVI Workstation oracle screenshots run on the author's host only.
- The neutral kinds leave out Overdrive and Transient (no plain default
  yet) and Comb (it runs only per voice and passes unchanged on a bus).
- A script sets a bus's stem in `on init` only (post-init `$ENGINE_PAR_OUTPUT_CHANNEL`
  writes stay refused); patches with a custom `AudioGraph` keep their own
  graph outputs (`stems == 0`).
- A Toontrack kit is not yet in the listing proof: its translator has not landed.
