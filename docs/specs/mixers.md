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
- **Reported.** A bus the engine cannot address shows read-only with the
  reason; nothing hides silently.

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
5. **Bus outputs.** Plugin ports per bus, `NumOutputChannels` from them
   (shared with Kontakt multi-out scripts and Superior Drummer). Proof: a bus
   routed to output n renders only on port n.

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
| Unit 5 | Validator/Runtime | linux-x86_64 | the proof named per unit above | Per unit | PENDING |
| Full PR verification gate | Validator/Runtime | linux-x86_64 | `matari check origin/main --project kontra` | fmt, tests, clippy, ratchets green | PENDING |

## Unverified Boundaries & Promotion Gate

- Kontakt 8 / UVI Workstation oracle screenshots run on the author's host only.
- Mixer edits are live but not yet saved with the part: bus faders, pan, mute,
  solo, bypass and send levels reset on reload (`set_param` writes have no
  saved form). A typed replace or remove is saved through the part's slot
  types, like a script's. Replace offers the instrument's own effect-type table
  (`ir::SlotShapes::types`); a format that names none shows no replace choices.
- IR bus 0's own rack has no `ir::RackAt` address; its inserts show as fixed,
  with the reason.
