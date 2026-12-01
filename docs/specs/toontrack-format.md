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
| F4b | **Banks are per mic group, not per hit.** Bank 8 starts with a 17752-frame mono sample (Kick), bank 11 with 49059-frame stereo (AmbMid), bank 12 with 27009-frame stereo (AmbNear), exactly `soundstats`' per-mic lengths for `KD01-01_FK_FH_R_A`. **`oidx` grammar (decoded, `format/toontrack/src/bank.rs`):** `u8 n` + `n` header bytes, `u8 mics` + mic names; then per hit `name\0, u32 (unread), u8 groups`, per group `u8 mic, u8 count`, per take `u32 stored offset, u8 layer, u8 rr, u32 size`. Takes tile `data` in index order. SL-Avatar stores the offset itself; SD3 banks store it XOR a per-bank constant (`0x374` Electronic, `0x3f4` Perc). All 16 banks parse to the exact chunk end: 150,520 SL-Avatar takes, 0 offset mismatches. | `oidx` parse vs RIFF walk of `data` |
| F13 | Hit names are `<drum id>_<position nn>_<tool>_<articulation>` (`KD01_01_FK_FH_R`), tool from the kit's sticks/kick tool or the position's/pad's `tool`; an `ANY` position's drum id carries its `nn`. It names a `soundstats` hit for every sounding pad of all 18 SL-Avatar kits except `snareV` (brush swirl), which the padconf's `substitute snareSL` covers. `#` lines in `soundstats` comment out a layer (`CR01_04_DS_CR_R_A`) whose takes stay in the banks: `soundstats` decides what plays. | resolver over 18 kits |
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
3. **Config parser ✅ #445.** One tokenizer for the shared grammar (F1, F2) to a typed
   AST; unknown keys go to `cx.diag`, never dropped silently. Proof: round-trip
   census over the shipped configs (0 unknown-structure errors).
   Done in `crates/format/toontrack` (`text`, `config`, `ttfs`, `bank`, `stats`,
   `library`). Measured with `examples/census.rs` over SL-Avatar, the three SD3
   banks and the 86 user presets: 4 libraries, 123 config files, 104 presets,
   4,196 soundstats layers, 16 banks, 161,060 takes, 0 offset mismatches,
   0 structure errors. 3,680 unknown keys stay reported (mostly SD3 `xpad`
   blocks, `macros`, `midilearn`, pad `attack`/`decay`/`sustain`); UI-only
   mixer keys (`guiix`, `hidden`, `presetname`, `username`, `latcomp`) are
   cosmetic. Open: Avatar `instrumentgroups` has top-level `group` blocks
   grading hi-hat and ride articulations 0..1 (`CL_R 0.05` … `O5_R 1.0`); not
   read yet.
4. **Translator.** `FormatId::Toontrack` (open/closed: register in `Registry`,
   no edits to other formats). Builds samples from `oidx`, groups per
   (pad, mic), velocity ranges from intensity, chokes, polyphony, bleed gains.
   Proof: Avatar `EZDrummer.s20` loads; every pad sounds; zone/velocity map
   matches soundstats-derived expectation.
   ✅ #449. `kit` (the kit as a document), `laws`, `chokes`, `translate`,
   `format`. Chosen readings, each marked `verify vs RE facts` in code:
   `laylim`'s first value caps layers, kept layers spread by rank (layers
   ordered by mean `_intensity`); velocity, shaped by `curve` (x, y), plays
   the knee table from the binary findings (`velocityknee` L/H, default
   20/127, moved by `softlev`), with no layers below the knee (velocities
   under L play the softest); a `leakvolume` mic without a level reuses
   the last one;
   MUTE/TRANSMUTE and `transmute` DISTRIBUTION groups choke (classes of
   same-partner pads become voice groups, one exclusive set per connected
   set; extra pairs are reported); bleed is a sound in another position's
   close mic, scaled by the channel's `leakvol`, none on `nobleed`;
   `fadestart` without `blocknoteoff` fades on note-off; DISTRIBUTION `dTrig`
   pads play member *i* on CC 4 in [MAP*i*, MAP*i−1* − 1]; `velvol` spans
   10 dB. `ALL NOT` naming either side of a stereo pair drops the pair.
   A mic a later bank repeats for a hit is skipped: in SL-Avatar all 79
   repeated (hit, mic, layer, rr) takes are byte-identical to the first.
   Measured (`examples/kit.rs`, release, warm cache): all 18 SL-Avatar
   kits load in 24–958 ms over two runs beside other lanes' builds (3.3 s cold); every pad sounds; every pad's mic
   groups share one (velocity, slot, key) map; velocity ranges tile 1..127.
   `EZDrummer.s20`: 282 groups, 28,259 zones, 4,134 samples, 26 buses.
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
   ✅ #452. An SDX folder is a library of format `Toontrack`, named by its
   `Name` title, vendor Toontrack; `.s20`/`.sd3p` are presets; Toontrack
   install folders (ProgramData, the Wine prefix, `Documents/Toontrack`)
   are discovery starts; the browser shows an `SD` badge and a Toontrack
   chip. Measured on this machine: SL-Avatar is found with its 18 kits and
   the 86 user presets as a Toontrack folder, in 14 ms. Open: SD3 banks
   ship no preset files (their kits live in `Configs`), so they are not
   listed until the loader can open a library kit by name.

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
| Config parser unit tests (step 3) | Compile/ABI | linux-x86_64 | `build-slot cargo nextest run -p kontra-format-toontrack` | Exit 0; grammar, bank index, soundstats and config views pass | PASS (2026-12-01, linux-x86_64, fc73421637) |
| Config census (step 3) | Validator/Runtime | linux-x86_64 | `cargo run -p kontra-format-toontrack --example census -- <SDX roots> <preset roots>` | 0 structure errors, 0 offset mismatches (observed over 123 configs, 104 presets, 161,060 takes) | PASS (2026-12-01, linux-x86_64, fc73421637) |
| Translator tests (step 4) | Compile/ABI | linux-x86_64 | `build-slot cargo nextest run -p kontra-format-toontrack` | Exit 0; synthetic library: every pad sounds, RR lockstep across mics, chokes, hi-hat CC, bleed, missing library named | PASS (2026-12-01, linux-x86_64, ccce873181) |
| Avatar kits load (step 4) | Validator/Runtime | linux-x86_64 | `cargo run --release -p kontra-format-toontrack --example kit -- SL-Avatar/SampleProjs/*.s20` | Exit 0 (18/18 kits, every pad lockstep and tiled) | PASS (2026-12-01, linux-x86_64, ccce873181) |
| Library scan (step 10) | Compile/ABI | linux-x86_64 | `build-slot cargo nextest run -p kontra-library` | Exit 0; an SDX folder is a Toontrack library offering its kits | PASS (2026-12-01, linux-x86_64, ec54d544c9) |
| Translator, kit UI, mixer (steps 5–9) | Validator/Runtime | linux-x86_64 | per step, named in the Plan | Per step | PENDING |
| Full PR verification gate | Validator/Runtime | linux-x86_64 | `matari check origin/main --project kontra` | fmt, tests, clippy, ratchets green | PENDING |

## Unverified Boundaries & Promotion Gate

- The user's libraries are not in CI: real-bank checks run on the author's host only.
- The vendor-render oracle runs under wine on the author's host only.

## Open questions
- SD3-era banks use the same `ttpw` layout (`SL-SD3_Electronic`: 50/50 samples pass the F4 invariants with format tag 3 and 18-bit source). `SL-Perc` has no extra top-level chunk: 8,488 of its 10,200 takes are 8 bytes longer in `oidx` than their RIFF (near-silent values after it); the RIFF size bounds the read.
- Bit-exactness: confirm the decode against an SD3 render of one hit (oracle) before claiming parity.
