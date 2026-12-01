---
status: draft
project: kontra
owner: claude
created: 2026-12-01
updated: 2026-12-01
proof_scope: external-api
evidence_freshness_days: 180
---

# Toontrack (Superior Drummer / EZdrummer) format

## Problem & Goal

- **Problem:** KONTRA cannot open Superior Drummer (SD2/SD3) or EZdrummer
  libraries. The gold docs list them as "not analysed" (`gold/selection.md` §2.5,
  `gold/voice-lifecycle.md`, `gold/modulation.md` §3.5).
- **Goal:** a `kontra-format-toontrack` translator that loads an SDX sound
  library plus a kit (`.s20` project, `.sd3p` preset) into one `ir::Instrument`
  that plays, per measured hit, within the null-test tolerance of the vendor
  render. No new engine concept unless a law below cannot be expressed in IR.
- **Plan reference:** `docs/architecture-v3/13-IR-VNEXT.md` (formats lane).

## Measured facts (empirical, from an installed SDX and 86 user presets)

| # | Fact | How measured |
|---|---|---|
| F1 | Every config is line-based text: `Name`, `uberconf`, `kitconf`, `micconf`, `GM-padconf`, `*presetconf`, `instrumentgroups`. Blocks are `key {` … `}`; templates are `TEMPLATE x` … `END`. | `file`, `xxd` |
| F2 | `.s20` (SD2 project) and `.sd3p` (SD3 preset) are the same grammar (`SAMPLER {`/`HQ {`, `soundlib "SL-…"`, `instbox`, `xpad`, `pads { pad … }`, `alias`, `mixer`, `effect N`). `.sd3p` is NUL-terminated. | keyword census over all files |
| F3 | Sound banks `Sounds/soundbN.obw` are RIFF `ttbw`: chunk `oidx` (mic-channel names, hit names, then a table of (layer, channel, length, offset)), then `data` holding one nested RIFF `ttpw` per mono mic channel of each hit. | RIFF chunk walk |
| F4 | **Codec (decoded from the data).** `fmt ` = `u16 format(1), u16 channels(1\|2), u32 rate(44100), u16 source bits(20), u16 n`, then `u32 frames, u32 words`, then `n` segments `(u32 end_frame, u32 word_offset, u32 bits)`; segment `k` covers frames `[end_{k-1}, end_k)`. `data` holds `words` little-endian `u32` per channel. Each value is a signed `bits`-wide two's-complement PCM sample, packed MSB-first across consecutive `u32` words; channels are dealt out per 32-bit word, each channel its own bit stream (B1; the earlier frame-interleaved reading was wrong), and tag 3 is difference-coded (B3). Bit widths shrink as the hit decays (19 → 6), the encoder's lossless width per segment. Invariants that held on 400 consecutive samples: `Σ(seg frames × bits)/32 = next word_offset`, last end = `frames`, `data` = `channels × words × 4`, quiet tail L≈R. Scale: values are the 20-bit source (full scale 2^19). | `fmt`/`data` dump, invariant script |
| F4b | **Banks are per mic group, not per hit.** Bank 8 starts with a 17752-frame mono sample (Kick), bank 11 with 49059-frame stereo (AmbMid), bank 12 with 27009-frame stereo (AmbNear), exactly `soundstats`' per-mic lengths for `KD01-01_FK_FH_R_A`. Each bank's `oidx` lists its hits as `(layer letter A.., round-robin n, riff size, cumulative end offset)` records; the group header grammar between articulations is not fully decoded yet. | `soundstats` vs bank heads |
| F5 | `Sounds/soundstats` lists per hit: name, pack, `_intensity` (0..1), and per-mic lengths, peaks and energies for every mic channel (22 in Avatar). | text |
| F6 | One hit sounds up to 22 mono mic channels at once (close, OH L/R, room pairs). Avatar: 13 banks, 18.9 GB, 327 articulation names, 1140 hit-name entries. | `oidx` parse |
| F7 | Pad laws used by presets: `usemic`, `leakvolume`/`leakvol`/`nobleed` (bleed matrix), `cycle S`/`cycle NOT H` (round robin), `laylim`, `semimax`, `velocityknee`, `curve {}` (breakpoints, upper limit 111 per manual), `velvol`, `maxpoly`, `fade`/`fadetime`/`fadestart`/`xtrafade` (choke fades), `pitch`, `alias` (notes → pad), `blocknoteoff`, `sendnoteoff`, `aftertouchrelay`, `autoattackctrl`. | keyword census |
| F8 | Mixer: per-channel `volume pan mute solo phasereverse`, `route buss N` / `route output N` (up to 32 outputs), `send`, `sidechain`, and `effect <id>` with ~25 distinct ids. | keyword census |
| F10 | The kit picture is data: `GraphicsV3/KitLayout` lists `Position "<name>" { Type, Coords, Angle, BackgroundZ, StandCoords, … }`, each with alternative `Drum <id> <n> { Background, Animation, EdgeDetection, CropSmallImage, Art <articulation> { Hilite, HitAreaCoords, Velocity } }`. Pictures are PNG (`Background.png` 2000×1379, per drum `_L/_C/_R` variants). | text + `file` |
| F11 | `instrumentgroups` maps MIDI notes to kit pieces and articulations (`name`, `prio`, `mainkey`, `note`, `subname`); GM layout in `GM-padconf`. | text |
| F12 | Mixer: SD presets route each mic to channels with inserts (`effect <id>`), buses (`route buss`), sends (reverb/delay aux) and outputs (`route output`, up to 32). KONTRA tells scripts it has one stereo output (`NumOutputChannels` = 2), so per-bus outputs are a gap Kontakt shares. | keyword census, `engine/src/script.rs` |
| F9 | The 86 SD3 presets reference `SL-SUPERIOR_DRUMMER_3` (46), `SL-AREA33` (12), `SL-DEATH` (10), and 10 others; **none** of those banks is on disk. Loadable today: Avatar (18 `.s20`), plus the small `SL-Perc`, `SL-SD3_Electronic`, `SL-Dummy` banks. | `soundlib` census vs. disk |

## Binary findings (SD3 VST3 3.4.3, static analysis `[ref]`)

Read from the vendor plugin binary (no GUI, no render), each checked against
the installed banks. B1 and B3 correct F4; `stream/src/ttpw.rs` follows them.

| # | Fact | Evidence |
|---|---|---|
| B1 | **Stereo is word-interleaved, not frame-interleaved.** `data` word `i·channels + c` belongs to channel `c`. Each channel is its own MSB-first bit stream of `words` words. The channels share one segment table, and segment `k` starts at bit `word_offset × 32` of each channel's stream. This replaces F4's "frames interleave, segment at `word_offset × channels × 32`". | `[ref]`; Avatar bank 11 `AmbMidComp`, first 3 takes: the F4 reading gives full-scale noise (mean \|Δx\| 8,000–16,000 per frame), the B1 reading gives smooth audio (90–170). |
| B2 | **Scale.** `x_float = v / 2^(S−1)`, where `S` is the `fmt` source bits and `v` the signed decoded value. The codec has no dither, no DC offset and no per-sample gain. Format bit 0 clear means plain 24-bit PCM (`x = v / 2^23`). | `[ref]` |
| B3 | **Format bit 1 (tag 3) is difference coding.** Each decoded value is a delta, so `x[n] = x[n−1] + d[n]` per channel, with `x[−1] = 0` and the same segment widths and scale (B2). The vendor seeks through a checkpoint every 64 frames. KONTRA builds running-sum checkpoints every 64 frames at open (RT-safe reads). `SL-SD3_Electronic` uses tag 3, so its takes need this decode; read as plain PCM, they play as their derivative. | `[ref]`; all 339 `SL-SD3_Electronic` takes: the running sum ends at exactly 0 and stays within full scale. |
| B4 | **`oidx` header.** The first byte is `P`. If `P ≥ 4`, it is followed by `version`, record size (minimum 10), group header size (minimum 2) and hit-count width (minimum 1), then `P − 4` zero pad bytes. If `P < 4`, it is a legacy index with 6-byte records (layer, rr, size; no offset), followed by `P` pad bytes. `P` pads the chunk to a multiple of 4. Then come `u8` mic count (1–127) and that many NUL-terminated names (under 63 bytes). The mic table is per bank: bank 11 lists 4 mics, bank 8 lists 18. Step records by the record-size field, not by a constant 10. | `[ref]`; all 13 Avatar banks: `P` ∈ {4…7}, size fields 10/2/1, chunk size ≡ 0 mod 4 |
| B5 | The `u32` after a hit name is the byte length of the rest of that hit's entry (its group count plus groups), so a reader can skip a hit without parsing it. | 13 Avatar banks, 0 mismatches |
| B6 | **Offset key.** The vendor XORs each stored take offset with a per-bank key. The first take always starts at `data + 0`, so `key = stored offset of the first record` and `offset = stored XOR key`. This gives `0x374` (Electronic), `0x3f4` (Perc) and 0 (Avatar, Dummy). | `[ref]`; Electronic 339/339 takes, Perc and Dummy heads |
| B7 | **One layer/RR list per hit, shared by all its mics.** In every hit, each mic group lists the same `(layer, rr)` sequence, in every bank that holds that hit. One layer/RR choice per hit therefore selects the same take for every mic, so the round-robin scope is the hit (pad), not the per-mic group. | 381 Avatar hits across 13 banks, 0 differences |
| B8 | **Pad keyword arguments.** `laylim a b c`: three integers (soft, gradual, hard layer limits). `velocityknee L n` and/or `H n` (defaults L 20, H 127; L is clamped to ≤ H). `velocitycutoff n` (must be > 1). `softlev f` (default 1) and `softlevoff`. `cycle` tokens: `NOT` makes the letters after it clear their flag, `ALL` sets both, and the letters `H` and `S` toggle two independent round-robin flags. `random n`, `randomseed n`, `semimax n` (default 4), `velvolsoft n`. `leakvolume <mic> [level] <mic> [level] …`: a level is a numeric token, a mic without one reuses the last level, and a level on the left mic of a stereo pair also sets the right mic. Mic modes: `closemic`, `usemic`, `stereomic`, `phasemic`, `mutemic`. `noload 0..2`. | `[ref]` |
| B9 | **Velocity → layer map** (built at load as a 128-entry table). With the knee `[L, H]` and `N` layers above it, layer `k` (0 = softest) covers velocities `L + ⌊k·w⌋ … L + ⌊(k+1)·w − 0.005⌋`, where `w = (H − L)/N`. Its nominal velocity is `L + ⌊(k + ½)·w⌋`. Velocities below `L` split evenly among the layers kept below the knee (layer 0 when there are none). A second table splits each layer's range evenly among that layer's slots in the same way. Soft level moves the knee: `L' = round((H + 1)·t/(1 + t))`, with `t = L/(H − L + 1) − log(softlev)/s` (`s` defaults to 10), clamped to 1…126. With `softlev = 1`, `L' = L`. | `[ref]` |

Still open from the binary. Each needs its own trace, so they are not
claimed here:
- How `laylim`, `_intensity`, `semimax` and `velvol` set `N` and the slots in B9.
- What the `H`/`S` cycle flags and `random` choose.
- Bleed gain laws (`leakvolume` units, `nobleed`), choke and fade laws (`fade*`, `xtrafade`), hi-hat CC4 openness and `aftertouchrelay`.
- The `effect <id>` table (G4), and the preset and KitLayout grammar beyond F2/F10.

## Gold architecture

SD is three things: a **sound** (hits × mics), a **kit** (which drum sits in
which position, shown as a picture) and a **mixer** (mic channels, inserts,
buses, sends, outputs). Each maps onto a layer KONTRA already has. None of them
gets a drum concept below the translators.

### Axioms
- **A1 One IR, one engine.** The translator emits `ir::Instrument`; the engine
  never learns the word "drum" (VISION anti-pattern: vendor knowledge below
  the translators).
- **A2 Static is load-time.** Intensity → velocity ranges, layer limits,
  curves, bleed gains and GM note maps are computed in the translator, so the
  engine plays plain zones, groups, voice groups and buses.
- **A3 The UI is data.** The kit picture compiles to `kontra-ui-model`
  (`14-UNIFIED-UI-IR.md`) in a `face` frontend, like `perf_view.rs` and
  `lua.rs`. The renderer gets no Toontrack branch.
- **A4 The kit is a document; a swap re-translates it.** Swapping a drum
  edits the kit (position → drum id) and the translator runs again (a pure
  function of kit + library). The host swaps the part's instrument. The
  stream store is content-keyed, so hits that did not change stay resident.
  Measure the swap time; add a partial-swap path only if that number fails.
- **A5 The mixer is generic.** SD's mixer is the instrument's IR buses,
  inserts and sends. A bus mixer popup built on `Scope::Bus` + `Binding::Param`
  / `EnginePar::{EffectBypass, SlotKind, OutputChannel}` serves Kontakt and
  UVI buses too. Removing reverb or delay means bypassing or emptying a slot;
  changing processing means `SlotKind`. No SD mixer code.

### Layer map

| SD layer | Source data | KONTRA layer | New in this spec |
|---|---|---|---|
| Sound | `.obw`, `soundstats`, pad laws (F3–F7) | `format/toontrack` → IR groups/zones/voice groups | codec (G2) |
| Kit | `.s20`/`.sd3p` `instbox`/`xpad`/`drum`, `instrumentgroups` (F2, F11) | translator input document | rebuild binding (G6) |
| Kit view | `KitLayout`, PNGs (F10) | `face/src/toontrack.rs` → `ui_model::Interface` | note trigger (G7), alpha hit area (G8) |
| Mixer | `mixer`, `route`, `send`, `effect`, `output` (F8, F12) | IR buses + inserts + sends; generic bus view | bus mixer popup (G9), bus outputs (G3), effect table (G4) |

## Gap analysis against KONTRA (axioms → IR mapping)

Axiom: **the translator precomputes everything static; the engine only plays IR.**
So intensity sorting, layer limits, velocity curves and bleed gains are load-time
maths, not engine features.

| SD law | IR today | Gap |
|---|---|---|
| hit × mic channel | one `Group` per (pad, mic), zones share keys/velocities, `bus` = mic | none |
| synced round robin across mics | `StartRule::RoundRobin { scope: Key, .. }` per group | verify every mic group of a pad draws the same step (scope must be the pad, not the group) |
| `_intensity` + `laylim` + `velocityknee`/`curve` | zone velocity ranges computed at load | none (translator maths) |
| bleed (`leakvolume`, `nobleed`) | per-(pad, mic) group `volume_db` / mute | none |
| choke (`fade`, `fadetime`, hi-hat close) | `VoiceGroup::exclusive` + `fade_ms`, `Group::off_by` | none |
| `maxpoly` per pad | `VoiceGroup { voices, per_note: true }` | none |
| hi-hat openness (CC4) | `StartRule::Controller` | none for discrete steps; continuous openness morph is out of scope v1 |
| `aftertouchrelay` (cymbal grab) | `Source::Pressure` is a mod, not a stop | **G1:** a stop-on-pressure rule (or approximate with Pressure → amp) |
| `.obw` audio | `ir::Sample` + `stream/src/file.rs` layouts (PCM, NCW, FLAC) | **G2:** `Layout::Toontrack` decoder (the critical path) |
| mic channels to separate outputs | `Bus::to_main` only; outputs are per rack part (16) | **G3:** bus → plugin output routing |
| mixer effects (`effect <id>`) | IR effect set exists (`Compressor`, `Transient`, `Strip`, `Reverb`, …) | **G4:** id → IR effect table; unmapped ids reported in `cx.diag` |
| voices: 22 mics × `maxpoly` 16 per pad | `Instrument::voices: u16` | **G5:** measure CPU/stream load at 352 voices per pad before claiming parity |
| swap a drum in a position | `Action::Replace` reloads a whole preset | **G6:** `Binding::Rebuild { option, value }`: a load-time option the translator reads. Other users: SFZ `#define` values, mic-position purges. |
| click a drum to hear it (velocity from where you click) | `Action::Note`, `Action::Audition { zone }`; no ui-model binding | **G7:** `Binding::Note { key, velocity: VelocityFrom }` |
| hit area = drum outline (`EdgeDetection`) | rect hit test | **G8:** `ImageUse` alpha-threshold hit shape |
| mixer popup (mic channels, inserts, sends) | `app/mixer.rs` shows rack parts only | **G9:** a generic bus view per part, bound by `Scope::Bus` |

## Plan (SOLID, smallest verifiable units)

Single responsibility per unit; each unit lands with one focused test and one
measured number.

1. **Codec (G2) and 2. Stream layout: done on `kontra-toontrack-format`.**
   `crates/engine/stream/src/ttpw.rs` parses `fmt `/`data` and decodes any
   frame window (24-bit, exact widening of the 18/20-bit source);
   `sniff` routes RIFF form `ttpw` to `Layout::Ttpw`; `TtpwSource` reads only
   the words a window covers. Measured: 16 Avatar samples (banks 1, 8, 11,
   13; mono and stereo) and 6 `SL-SD3_Electronic` samples (tag 3, 18-bit)
   decode identically to a reference decoder written from the binary
   findings (B1–B3): 16 Avatar samples (banks 1, 8, 11, 13, mono and stereo)
   and 4 `SL-SD3_Electronic` difference-coded samples, every frame
   (index-weighted checksums). The first codec PR decoded stereo and tag 3
   wrongly; its "identical" check shared the bug with its own reference.
   Original step text:
   Decode one `ttpw` to `i16`/`f32`.
   Proof: bit-exact against the vendor render of the same hit (oracle), and
   frame count equals `fmt` frames. Empirical first (header + data structure);
   reverse-engineer the vendor binary only for what the data cannot settle,
   keeping findings in the private store (`[ref]`).
2. **Stream layout.** Add `Layout::Toontrack` beside `Ncw` in
   `crates/engine/stream/src/file.rs`; random access via the segment table.
   Proof: seek test (decode from offset == slice of full decode).
3. **Config parser.** One tokenizer for the shared grammar (F1, F2) to a typed
   AST; unknown keys go to `cx.diag`, never dropped silently. Proof: round-trip
   census over the shipped configs (0 unknown-structure errors).
4. **Translator.** `FormatId::Toontrack` (open/closed: register in `Registry`,
   no edits to other formats). Builds samples from `oidx`, groups per
   (pad, mic), velocity ranges from intensity, chokes, polyphony, bleed gains.
   Proof: Avatar `EZDrummer.s20` loads; every pad sounds; zone/velocity map
   matches soundstats-derived expectation.
5. **Oracle parity.** Extend `tools/oracle` to drive the SD3 plugin with the
   same MIDI (velocity sweep, RR runs, hi-hat CC4, chokes) and null-test.
   Record rows on the parity board.
6. **G9 and G3 are `mixers.md`** (rack mixer dock, patch mixer, bus
   outputs), shared with Kontakt and UVI. Here: **G4 effect table** only.
   Proof: bypassing the SD reverb send nulls against SD with its reverb off.
7. **Kit view** in `face/src/toontrack.rs`: positions, Z order, angles,
   per-drum pictures, highlights, with **G7** and **G8**. Proof: shot vs. a
   vendor screenshot at the same size; every articulation's hit area plays
   its note.
8. **G6 drum swap.** Re-translate on option change. Proof: measured swap time
   and resident bytes before/after; unchanged hits are not re-read.
9. **G1 pressure choke.**
10. **Library scan.** `crates/app/library` discovers SDX folders (`Name` +
   `Sounds/*.obw`) and offers their `.s20`/`.sd3p` kits.

### Invariants
- RT-safe decode (no alloc on the audio thread; tables built at open).
- No vendor binary disassembly or pseudocode in this tree (public mirror).
- A preset whose `soundlib` is missing loads as an error naming that library.

### Non-goals (v1)
- SD3 grooves/MIDI library, Tracker, song structures, bounce.
- Continuous hi-hat openness morphing, Kit-piece "X-Drum" mixing across libraries.
- Writing any Toontrack format.

## Verification Matrix

| Check | Tier | Target / OS | Exact Command | Pass Criterion | Status / Observed Evidence |
|---|---|---|---|---|---|
| Spec proof gate | Doc | any | `python3 tools/check-spec-proof.py plugins/kontra/docs/specs/toontrack-format.md` | Exit 0, zero proof errors | PASS (2026-12-01, linux-x86_64) |
| Codec unit tests (steps 1–2) | Compile/ABI | linux-x86_64 | `build-slot cargo nextest run -p kontra-stream` | Exit 0; ttpw round-trip and chunking law pass | PASS (2026-12-01, linux-x86_64, 5e0a4c4518) |
| Codec vs real banks (steps 1–2) | Validator/Runtime | linux-x86_64 | local differential: public `kontra_stream::decode` vs reference decoder, index-weighted checksum per sample | 22/22 samples bit-identical (Avatar banks 1/8/11/13, SD3 Electronic) | PASS (2026-12-01, linux-x86_64) |
| Codec vs vendor render | Validator/Runtime | linux-x86_64 (wine oracle) | render one hit in SD3 and null against KONTRA's decode | Null below −120 dBFS | PENDING |
| Translator, kit UI, mixer (steps 3–10) | Validator/Runtime | linux-x86_64 | per step, named in the Plan | Per step | PENDING |
| Full PR verification gate | Validator/Runtime | linux-x86_64 | `matari check origin/main --project kontra` | fmt, tests, clippy, ratchets green | PENDING |

## Unverified Boundaries & Promotion Gate

- The user's libraries are not in CI: real-bank checks run on the author's host only.
- The vendor-render oracle runs under wine on the author's host only.

## Open questions
- SD3-era banks use the same `ttpw` layout (`SL-SD3_Electronic`: 50/50 samples pass the F4 invariants with format tag 3 and 18-bit source; `SL-Perc`: same head layout). `SL-Perc` holds a later top-level chunk the parser must skip by size; identify it.
- The `oidx` group header between articulations, and how a bank maps to its mic group (F4b).
- Bit-exactness: confirm the decode against an SD3 render of one hit (oracle) before claiming parity.
