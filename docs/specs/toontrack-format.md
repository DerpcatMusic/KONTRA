---
status: draft
project: kontra
owner: claude
created: 2026-12-01
updated: 2026-12-02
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
| B8 | **Pad keyword arguments.** `laylim a b c`: three integers (soft, gradual, hard layer limits). `velocityknee L n` and/or `H n` (defaults L 20, H 127; L is clamped to ≤ H). `velocitycutoff n` (must be > 1). `softlev f` (default 1) and `softlevoff`. `cycle` tokens: `NOT` makes the letters after it clear their flag, `ALL` sets both, and the letters `H` and `S` set (after `NOT`: clear) two independent flags (B12). `random n`, `randomseed n`, `semimax n` (default 4), `velvolsoft n`. `leakvolume <mic> [level] <mic> [level] …`: a level is a numeric token, a mic without one reuses the last level, and a level on the left mic of a stereo pair also sets the right mic. Mic modes: `closemic`, `usemic`, `stereomic`, `phasemic`, `mutemic`. `noload 0..2`. | `[ref]` |
| B9 | **Velocity → layer map** (built at load as a 128-entry table). With the knee `[L, H]` and `N` layers above it, layer `k` (0 = softest) covers velocities `L + ⌊k·w⌋ … L + ⌊(k+1)·w − 0.005⌋`, where `w = (H − L)/N`. Its nominal velocity is `L + ⌊(k + ½)·w⌋`. The soft layer's nominal is `L'` and the hard layer's is `H`. With soft and hard layers and no main layer, they meet at `M = ⌊(L' + H)/2⌋`: soft plays below `M`, hard from `M`, both with nominal `M`. Velocities below `L` split evenly among the layers kept below the knee (layer 0 when there are none). A second table, used when `H` and `S` are both off (B12), splits each layer's core evenly among its kept takes in the same way (soft core `0…L'−1`, main cores as above, hard core from its nominal to 127). A velocity under a layer's core plays its first take. In a pad without a hard layer, a velocity at or above `H` plays the loudest layer's last take. Soft level moves the knee: `L' = round((H + 1)·t/(1 + t))`, with `t = L/(H − L + 1) − log(softlev)/s` (`s` defaults to 10), clamped to 1…126. With `softlev = 1`, `L' = L`. | `[ref]` |
| B10 | **Layers, regions and `laylim`.** At load, a hit's takes are grouped into layers by the layer number in their names (1–99); the takes of one layer are its slots. When the layers carry the region tags soft, main and hard (at most three groups), they fill B9's three velocity regions: below the knee (`v < L'`), the main range `L' ≤ v < H` (B9's last main layer ends at `H − 1`), and the hard region `H ≤ v ≤ 127`. Untagged hits: with `n` layers, the top layer becomes the hard layer when `n ≥ 3`, then the bottom layer becomes the soft layer when at least 3 remain; the rest are main. The soft and hard regions are not velocity-layered: their velocity span is split evenly among that one layer's takes (B9's second table). Note that with the default `H = 127` the hard layer sounds only at velocity 127. `laylim a b c` caps the takes kept per layer in the soft, main and hard regions (the highest-numbered takes are dropped). The cap is `min(pad value, global layer limit)`; a negative or absent value means 128 (no cap), and `0` unloads that region's layers. So `N` in B9 is the number of main layers left after this step, and the slots are the kept takes. | `[ref]`; `layerlimitpresetconf` uses `0 0 0` to drop whole articulations and `4 2 4`/`6 4 6` caps; presets use `laylim 6 4 6`, `4 2 4`, `2 2 4` |
| B11 | **Velocity → gain (`velvol`).** Only pads with `velvol` scale gain by velocity (10,969 of the census pads have it). With `v` the played velocity and the chosen layer's nominal velocity `v_k` (B9): (1) `v < velocitycutoff c`: `g ×= (v − 1)/(c − 1)`. (2) `v` above the top layer's nominal: `v` is held at that nominal, then step (4) still runs, so a borrowed layer (B12) still moves towards the played velocity. (3) `v` below the lowest layer's nominal `v_0`, or `normalized n ≠ 0` (then for any `v` up to the top nominal): with `velvolsoft` on (default on; presets write `velvolsoft 0` to turn it off), `g ×= exp(k·(v − v_0)/(H − L' + 1))` with `k` the same constant as softlev's `s` (default 10; 4 when the pad has no main layers), then with `normalized n ≠ 0` `g ← (n + 1)·g/(n·g + 1)`, and the law stops here. With `velvolsoft` off, `v` is held at `v_0` and step (4) runs. (4) Then, between `v_k` and the nominal `v_j` of the next layer towards `v`: `g ×= (E_j/E_k)^(½·(v − v_k)/(v_j − v_k))`, where `E` is each layer's first-take level statistic from `soundstats` (read as the `_intensity` value). This is applied only when `E` grows towards `v`. `velvoldown` makes a played velocity just under a layer use the louder layer and scale it down. | `[ref]`; `_intensity` rises with layer in 227 of 380 Avatar hit groups |
| B12 | **Take choice (`cycle`, `random`, `semimax`).** Three pad flags: `H` (cycle through a layer's takes), `S` (borrow neighbouring layers) and random. Defaults: `H` on, random on, `S` off, `randomseed 1`. All randomness uses one per-pad LCG, `x ← (5108197·x + 7033231) mod 15485863`. *In-layer pick:* each layer keeps a cursor `c` over its `n` takes. The pick is take `c`; then `c ← c + 1`, plus `(x >> 3) mod (n − 1)` when random is on, wrapped mod `n`. Random order therefore never repeats the take just played. With `H` off, the layer's first take always plays. *Layer borrowing (`S`)*: active only if the pad has ≥ 2 main layers, the same layer was hit less than 0.5 s ago, and (with `H` on) the layer has fewer than `semimax` takes (default 4). The candidates are the layer's own takes plus one slot for each adjacent layer (`nohardsemi` limits the top neighbour). The layer played on the previous hit loses its slot, then the candidate is drawn as `(x >> 2) mod count`: a neighbour never plays twice in a row, and a layer with one take always changes. With one own take and one neighbour, hits alternate; one draw in four (`x & 0x18 = 0`) repeats the last layer once, never twice. B11 then rescales the borrowed layer to the played velocity. | `[ref]`; census: `cycle S` 11,090 pads (adds `S`), `cycle NOT H` 378, `cycle NOT S` 510; no preset writes `random`/`randomseed` (defaults hold) |
| B13 | **Mic levels and bleed.** Each pad has a per-mic table: a use flag (`usemic`), `closemic` (the pad's own mic), `stereomic` (left of a pair), `phasemic` (polarity flip) and `mutemic`, plus a level. A hit starts one voice per used mic with gain `pan × velocity gain (B11) × level` (negated if `phasemic`). The level is a **linear amplitude factor** (1 = unity, 0 = silent); `leakvolume` sets it (B8). A non-close mic does not start a voice at all when its mixer channel's bleed is muted. Mixer channels carry `leakvol f` (linear bleed level, default 1) and `nobleed 0/1`; `nobleed 1` is the older spelling of `leakvol 0`. At run time `leakvol` is a linear gain on the sum of the channel's bleed (non-close) voices; close voices do not get it. | `[ref]`; 709 distinct level values in the presets span 0.025–2.07 (−32 … +6.3 dB), and only 92 of them fall on 0.1 dB steps, so they are stored linear, not in dB |
| B14 | **Note-off and aftertouch fades.** Pad keys: `fade 0/1`, `fadestart 0/1`, `fadetime t` (s), `fadexambient t` (s), `faderelaxtime t` (s), `faderatio 0/1`, `blocknoteoff 0/1`, `aftertouchrelay`, `noteoffrelay`, `aftertoucher <pad>`. With `fade 1`, `fadestart 0` and `fadetime > 0`, an event fades **every still-sounding hit of the same pad**. The event is a note-off when `blocknoteoff 0`, or aftertouch when `blocknoteoff 1` (the cymbal grab). Channel pressure grabs every pad of its channel the same way polyphonic aftertouch grabs its own key. The grab is a fixed threshold, not a curve: pressure that rises from 64 or less to above 64 (65–127) starts the fade; the pressure value does not change the fade time. The fade is a **linear amplitude ramp to silence** over `fadetime × samplerate` samples, starting at once. Ambience mics fade over an extra `fadexambient` seconds, and each mic adds its own pre-delay. A new fade on a voice that is already fading keeps the current level and ends at the earlier end point. If the voices end before the fade would finish, nothing happens. `faderelaxtime r > 0` caps the length at `23.03·r` s (that is `−r·ln 10⁻¹⁰`); the `fadexambient` extension is added after the cap, so an ambience fade can exceed it. `faderatio 1` measures time in the hit's own time base instead of the sample rate. The mixer channel's `xtrafade x` changes every fade of its mic: `x < 0` adds `−x` seconds to each fade (after the cap, like `fadexambient`); `x > 0` fades every hit of that channel from its start to silence over `x` times the pitched sample length. With `fadestart 1`, the fade is set up when the note starts, so the hit is cut to `fadetime`. `aftertouchrelay` (aftertouch) and `noteoffrelay` (note-off) do not fade. They forward the event as a note to the `aftertoucher` pad (B15 *TailMute*). | `[ref]`; presets: `fade 1` 1,986, `blocknoteoff 1` 2,186, `fadestart 0` 2,054, `fadetime` mostly 0.35 / 0.8 / 0.2 s, `fadexambient` and `faderelaxtime` rare |
| B15 | **Cross-pad chokes, hi-hat and mute groups are data**, written as `group <TYPE> <name> { … }` blocks in the library `GM-padconf` (`SET NAME v` defines `$NAME`, and `TEMPLATE … END` / `USE T args` expand `$1`…). The types are `MUTE`, `BEAT`, `TRANSMUTE`, `BUNDLE`, `COLLECTOR`, `RECEIVER`, `KEEPER`, `RELEASER`, `SENDER`, `MAP` and `DISTRIBUTION`. Every group takes `member <pad or group>` (a group may not join itself), `valuekind n` and `inactive`. A trigger climbs from the pad through the groups that hold it. `RECEIVER` and `KEEPER` do not pass it up; `MUTE` and `BEAT` act without passing it up; `TRANSMUTE` and transmute `DISTRIBUTION` act and pass it up. A `MUTE` does not reach a `SENDER` member, and a transmute does not reach a `SENDER`, `KEEPER`, `COLLECTOR` or nested transmute member; it also spares the triggering member. So a choke is directional: one pad can stop another without the other stopping it. `MUTE` `fade` defaults to 0.003 s. Transmute-type keys: `crossfade t` (s, default 0.003), `loss f`, `velloss f`, `time`/`timeix`/`level`, `matchatstart`, `matchphase`, `volvel`, `skipfrontal`. Distribution keys: `transmute`, `startaction`, `transition`, `split`, `ignore0`, `velocity n`, `timelimit t`, `start2`, `blockctrltm`, `skip up\|down`. A `DISTRIBUTION X` also creates the controller pads `XCtrl` and `XTrig`. `MAP` lists `map n` thresholds over a controller pad. In the Avatar data: (a) the hi-hat is `DISTRIBUTION distHats` (tight, closed, open 1–4, open), selected by `MAP hatsCtrlMap` with thresholds `126 120 90 60 30 8` on `hatsCtrl` (CC4 in presets), so it has **seven discrete openness steps**. Each threshold is the inclusive lower edge of its step, and higher CC 4 is more closed: member `i` plays for `map_i ≤ v ≤ map_{i−1} − 1` (`map_{−1}` = 128, the last member down to 0), so tight is 126–127 and open is 0–7. A change of step while a hit rings transmutes it with a 0.02 s crossfade. (b) The pedal chick (`hatsPL`) releases all ringing hat articulations through `TRANSMUTE hatsPedalizer` (0.02 s). (c) `MUTE mutecrashN { fade 0.18 }` chokes crash N when its muted articulation plays. (d) `TailMute`: aftertouch on a crash relays to a gathered tail pad sourced from the muted take (`loss 0.5`). Presets add `HatsSplash on sens` and `HatsPedalMode` (`hhLibDefault`, `hhEDrum`, `hhLegacy`, `hhNeverTM`). | grammar `[ref]`; group roles from the Avatar `GM-padconf` text |
| B16 | **Mixer effects (G4).** Slot grammar: `effect <slot> { sidechain "<ch>" effect <type> active 0/1 [presetname s] [linked] [reset] [prog n] <param-index> <value> … }`. Values are **normalised 0–1**. Type `0` is an empty slot, and `6` is an external plugin (`effectFUID`/`effectstring`). Legacy types remap: `1`,`2` → 10, `3` → 28, `4` → 44, `5` → 15; SD2's `1` (five-band EQ) and `2` (filter) keep their own parameter rows, which SD3 converts into the ten-band EQ. Types 10–44 index a built-in table in order: 10 EQ (10 bands × 13 params), 11 Classic Compressor, 12 Multiband Compressor, 13 Creative Filter, 14 1981 Classic Reverb, 15 Transient (attack, sustain), 16 Punch Exciter 180, 17 Tape Simulator, 18 Bitcrusher, 19 Valve Distortion Box, 20 Plate Reverb, 21 Room Reverb, 22 Hall Reverb, 23 Inverse Reverb, 24 Spring Reverb, 25 Distortion, 26 Filter Delay, 27 Phaser, 28 Frequency Gate, 29 Punch Exciter 361, 30 Tremolo, 31 1981 Classic Echo, 32 Auto-Wah, 33 String Machine Chorus, 34 Limiter Pedal, 35 Chorus, 36 Vibrato, 37 Flanger, 38 Dimension T, 39 Tape Delay, 40 Comp 76, 41 Comp 670, 42 EQ84, 43 Fat Muff, 44 Compressor/Limiter (threshold, ratio, attack, release, makeup, auto-makeup). The table also gives each parameter's index, label, unit class and natural default. | `[ref]`; preset type census: 10 ×1,532, 44 ×375, 15 ×263, 29 ×220, 17 ×174, 11 ×162, 40 ×158, all inside 10–44 |
| B17 | **Mixer routing.** A channel block is named by its mic (`"<mic>" { … }`) with `pan` (0–1; a stereo pair's halves sit at 0 and 1), `volume` (linear), `phasereverse`, `solo`, `mute`, effect slots (B16), `leakvol`/`nobleed`/`xtrafade` (B13), `route …` and `send n { … }`. `route output n` targets hardware output `n`. `route buss n` targets bus `n`, and buses are numbered after the outputs (target = output count + `n`). `route n` is a raw target, and `track n` sets the channel's own index and its target. Send keys: `active`, `blocked`, `pan`, `volume`, `pre`, `post [fader]`, `visible`. A channel has 64 send slots: the first 32 send its own (close) voices to bus pairs 0–31, the last 32 send its bleed voices to the same pairs. `send n [count] { … }` lists the first `count` slots (16 when the line gives none) as `0…count−1`, and a later `n` names the bleed bank: `send 22` in a 16-slot file is the bleed send to pair 6. `output 0`/`output 1` are the main pair's halves, with their own level, pan and effect slots. A `.s20` `bleed { "<position>" { leakvolume … } }` block gives a position's pads their per-mic bleed levels. | `[ref]`; Area 33 preset: 72 `route buss`, 60 `route output`, 20 `send`; 54 of 67 bleed-bank sends in the local presets equal their own-voice send |
| B18 | **KitLayout grammar** (all values integers unless noted). `Position "<name>" <ix> { Type, Coords x y, StandCoords x y, Angle n, BackgroundZ z, StandZ z, PosColorCorrection r g b, StandColorCorrection r g b, Brightness a b, Opacity n, Drum … }`. `Drum <id> <alt> { Background "<png>", Animation …, AnimationCoords x y, StateAnimCoords x y, PropButtCoords x y, EdgeDetection a b (defaults 220 7), CropSmallImage x0 y0 x1 y1 (corners sorted on read), BackgroundZ, StandZ, StandCoords, Art <pad> { Hilite, GenerateHilite 0/1, GenerateHiliteValue n, HiliteCoords x y, HitAreaCoords x y, Velocity f } }`. `<alt>` numbers the alternative drums for a position (`None -1` = empty). Resolved drawing laws (empirical against SL-Avatar PNGs and kit render): `Coords x y` is measured from the center of `Background.png` (`+X` right, `+Y` down; drums center on `(cx + x, cy + y)` and `StandCoords sx sy` aligns stand center horizontally at `cx + x + sx` and top edge vertically at `drum_top + sy`); `Angle` (`1..=3`) selects perspective PNG suffix (`1` = `_L45`/`_L`, `2` = `_C`/`_C45`/plain, `3` = `_R45`/`_R`); `EdgeDetection a b` uses alpha threshold `alpha >= a` (excluding soft drop shadows) with contour step `b`. | `[ref]`; Avatar `KitLayout`: 19 positions, 78 drums, `EdgeDetection` first value 116–250 (mostly 220), `Angle` ∈ {1, 2, 3}, 0 unknown keys |

Still open from the binary. Each needs its own trace, so they are not
claimed here:
- Run-time meaning of each group type in B15 beyond the data's use: hysteresis, and how `HatsPedalMode` gates a step change.
- Whether the B11 level statistic is exactly `_intensity`.

Readings chosen for these where the translator needs one: plan step 4b.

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
| choke (`fade`, `fadetime`, hi-hat close) | one `VoiceGroup` per choked or choking pad (`fade_ms`), `Group::off_by` lists the voice groups that stop it (directed) | none |
| `maxpoly` per pad | `VoiceGroup { voices, per_note: true }` | none |
| hi-hat openness (CC4) | `StartRule::Controller` | none for discrete steps; continuous openness morph is out of scope v1 |
| `blocknoteoff 1` (cymbal grab) | `Group::pressure_stop`: poly aftertouch above it ends the group's voices through their release | ✅ G1 (step 9); `aftertouchrelay`/`noteoffrelay` forward through `Group::relays` |
| `.obw` audio | `ir::Sample` + `stream/src/file.rs` layouts (PCM, NCW, FLAC) | **G2:** `Layout::Toontrack` decoder (the critical path) |
| mic channels to separate outputs | `Bus::output`: `route output n` plays on stem `n / 2` | none |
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
   MUTE/TRANSMUTE and `transmute` DISTRIBUTION groups choke (each pad in a
   choke gets a voice group; `off_by` lists the senders that stop it, so
   one-way chokes stay one-way); bleed is a sound in another position's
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
4b. **Playback laws (B9–B17).** `laws`, `fx`, `translate`. Status per law:
   - ✅ B9/B10 layers: letter order softest first; soft/main/hard regions
     (tags `L`/`S`/`H`, else top hard from 3 layers, bottom soft when 3
     remain); knee table with `softlev`; `laylim` caps takes per layer and
     region (min of pad and kit, 0 unloads). One group per (pad, mic, layer).
   - ✅ B11 velocity gain: per-layer velocity table (cutoff, soft exp law,
     `normalized`, half-way log interpolation towards the neighbour's
     `_intensity` ratio) as a `Shaped` volume route; peak in the group level.
   - ✅ B12 take choice: per layer, `Cycle` in turn or at random with no
     immediate repeat; `cycle NOT H` plays the first take; `cycle`
     statements accumulate. ≈ The vendor LCG sequence is not reproduced
     (same law: uniform over the other takes). ✅ `S` layer borrowing
     (step 9): `StartRule::Recent { group, ms }` (the group started a voice
     less than `ms` before this note). A layer with fewer than `semimax`
     takes (default 4, `H` on) in a pad with two main layers gets one borrow
     group per adjacent layer (`nohardsemi` drops a hard one above): on a
     re-hit under 500 ms one per-note draw picks the layer's own takes or one
     neighbour, each candidate equally likely; the neighbour's takes play at
     the layer's velocities with the neighbour's `velvol` level at the played
     velocity (B11). The pick follows the pad's LCG from `randomseed`
     (default 1) and the last-layer exclusion (B12): the translator runs 32
     draws ahead and gives each candidate group the per-key round-robin
     steps it wins; any candidate's hit restarts the 500 ms window. ≈ The
     sequence repeats every 32 hits on a key, and a borrowed layer does not
     step that neighbour's own take cursor.
   - ✅ B13 bleed: linear `leakvolume`/`leakvol`; any mic that is not the
     pad's own (`close`, `closemic`) is bleed; `nobleed`/`leakvol 0` start
     no voice there; `phasemic` flips the group; `mutemic` starts none.
   - ✅ B14 fades: note-off fade = linear release over `fadetime`
     (`fadetime` capped by `faderelaxtime`, then
     +`fadexambient` in a non-close ambience mic and −`xtrafade` for a
     negative channel `xtrafade`, after the cap); `fadestart 1` cuts each
     hit, and a positive `xtrafade` cuts each hit of its channel over that
     fraction of the pitched sample length. ✅ Shared `Group::release_group` scopes both note-off fades and aftertouch grabs across every still-sounding hit of the same pad (all keys mapped to the pad). ✅ Aftertouch fades
     (`blocknoteoff 1`, step 9): the same linear release, started by
     polyphonic aftertouch (MIDI or a note's pressure expression) above
     `GRAB_PRESSURE` (64) on any key of the pad; note-off plays on. ✅ **Note Length:** per-part live engine option (`Engine::set_note_length`, persisted in `SavedPart::note_length`, toggled from every open part's header bar across all formats) that stops any voice — one-shot, long envelope release, AHD, or release-trigger — over `NOTE_LENGTH_FADE_SECONDS` on note-off without reloading. ✅ `aftertouchrelay`/`noteoffrelay`:
     `ir::Group::relays` (`ir::Relay { on: NoteOff | Aftertouch { threshold }, key,
     velocity }`) on the source pad's groups; the `aftertoucher` pad resolves
     through `soundsource` to its first key. The engine compiles them to a
     sorted `Plan::relays` table and, on the source key's note-off or on
     pressure rising past the threshold, plays the target key as one hit
     (down and straight up) at the source hit's velocity. Relayed hits do
     not relay again. No allocation or lock on the audio path. Proof:
     `tests/translate.rs` `aftertouchrelay_…` and `noteoffrelay_…`.
   - ✅ B15 chokes: `MUTE`/`TRANSMUTE`/`transmute` groups as exclusive voice
     groups with their fade (crash mute 0.18 s, pedal chick 0.02 s); hi-hat
     seven CC 4 steps. ✗ Transmuting a ringing hit on a step change
     (continuous openness) is a v1 non-goal. `TailMute` relays play through
     `ir::Group::relays` (B14).
   - ✅ B16 effects: types 10–44 (and 1–5) onto the closest unit on the
     channel's bus inserts, listed and swappable in the mixer; types without
     a close unit (gate, tremolo, auto-wah) and unknown or external ones are
     bypass-safe placeholders with a diagnostic, never dropped. Knobs map
     through each parameter's own curve (`fx::param_spec`: linear, exponential,
     stepped, floored dB faders and the units' special laws) `[ref]`; the
     table test checks points of every curve against closed forms. The
     ten-band EQ keeps its band modes (high/low-pass as 12 dB/oct
     `ir::Shape::HighPass`/`LowPass`, shelves, peaks) and on/off switches and
     keeps the four bands that change the sound most (cuts first). SD2's
     `effect 1` (low shelf, three peaks, high shelf as `[gain, freq, Q]`) has
     its own frequency and Q laws: low shelf 28·8^x − 1 Hz, peaks 20·600^x,
     20·1000^x and 270·(200/3)^x Hz, high shelf 1000·(8.9·ln(4·5^x + 1.8) − 10)
     Hz, peak Q (0.43 + 0.0317·|gain dB|)·(0.4 + 3.6x). ✗ SD2 `effect 2`
     (filter) is a flat placeholder with a diagnostic.
   - ✅ B17 routing: SD buses are mono halves; `route buss p`, `route 16 + p`
     and `send p` feed the bus of pair `p`, each pair bus after every bus
     feeding it (a pair may route to a lower pair); a pair the preset does
     not hold makes no bus. `route output -1` leaves main, `route output n`
     plays on stem `n / 2`. `output 0`/`1` set the instrument's fader, pan
     and main effects. Mute and solo are the buses' starting mixer state
     (the player can lift them; the host resolves solo). ≈ Bleed-bank sends:
     a mic bus carries close and bleed voices together, so its sends carry
     both; a channel whose bleed sends differ from its own is reported.
   Chosen readings for the open items: effect knobs are linear over
   each parameter's natural range (levels ±18 dB, frequencies 20 Hz·1000^x,
   times log); the B11 statistic is the first take's `_intensity`; `fade`
   defaults off; soft and hard layers cycle their takes like main layers.
   Proof: `laws` unit tests (map covers 1..127 monotonically, regions,
   even knee split, caps, gain law), `fx` tests (every type a unit or a
   reported placeholder), `tests/translate.rs` (per-layer groups, lockstep,
   linear bleed, fades reach zero at `fadetime`, routes and sends) and
   `an_installed_library_keeps_the_layer_and_lockstep_laws` on SL-Avatar.
5. **Oracle parity.** Extend `tools/oracle` to drive the SD3 plugin with the
   same MIDI (velocity sweep, RR runs, hi-hat CC4, chokes) and null-test.
   Record rows on the parity board.
6. **G9 and G3 are `mixers.md`** (rack mixer dock, patch mixer, bus
   outputs), shared with Kontakt and UVI. Here: **G4 effect table** only.
   Proof: bypassing the SD reverb send nulls against SD with its reverb off.
7. **Kit view ✅** in `face/src/toontrack.rs`: positions, Z order, angles,
   per-drum pictures, highlights, with **G7** and **G8**.
   Implemented via `format/toontrack/src/layout.rs` (`KitLayout` parser and
   `GraphicsIndex` `Angle` 1–3 resolver), `face/src/toontrack.rs` → generic
   `kontra_ui_model::Interface` (`Source::Kit`), generic **G7**
   (`Binding::Note { key, velocity: VelocityFrom }`) and **G8**
   (`HitShape::Alpha { threshold }`, `Role::Highlight`, `highlight_boost`) in
   `ui-model` / `ui-pictures` / `ui-view` / `ui` (no Toontrack branch in the
   renderer, axiom A3). Proof: `ui/tests/kit_view.rs` verifies solid alpha hit,
   shadow fall-through, center vs. rim velocity scaling, hover highlight pixel
   diff, and right-click context swap menu; `face/src/toontrack.rs` verifies
   every loaded SL-Avatar pad maps to a sounding zone; headless `app_shot`
   renders inspected at `940×600`, `1180×780`, and `2124×1404` (~0.99 ms/frame;
   hover highlight and swap popup verified visually).
8. **G6 drum swap ✅.** Re-translate on option change (`Binding::Rebuild { option, value }`,
   `LoadOptions::overrides`, `SavedPart::load_overrides`, `Rack::rebuild_option`,
   and per-library config/bank-head cache in `format/toontrack/src/format.rs`).
   Preserves mixer edits (`slots()`, bus levels/pan/mute) and refreshes the kit
   view; alternatives listed per position from `uberconf` and `instrumentgroups`
   (accessible via the swap tray under the kit or right-clicking any drum).
   The tray is editor chrome, not part of the scaled kit picture: one
   labelled dropdown per position at the interface's own type size (`TEXT`),
   a grid that reflows with the width (cells at least `TEXT × 15`), long
   names ellipsized with the full name on hover; the kit picture fits the
   room the tray leaves. Proof:
   `host/tests/toontrack_kit.rs` proves unchanged samples stay resident in
   `kontra_stream::Store` (0 pinned bytes read on unchanged rebuild) and mixer
   edits + `SavedPart` overrides survive swap. Measured on SL-Avatar
   `EZDrummer.s20` (`--release`): initial load `1351.0 ms` (`2096.9 MiB`),
   Snare swap `14ROG → 14LBB1` `438.2 ms` (`286.0 MiB`, 86.4% resident),
   second swap `14LBB1 → 14SLL` `607.0 ms` (`343.3 MiB`, 83.6% resident);
   sub-second without a partial-swap path (axiom A4).
9. **G1 pressure choke and layer borrowing ✅.** Generic IR:
   `Group::pressure_stop: Option<u8>` (voices of the key end through their
   release when polyphonic aftertouch rises above it) and
   `StartRule::Recent { group, ms }` (per-group last-start stamps in the
   behaviour state, two per group so a note's own starts do not count; no
   allocation on the audio thread). `blocknoteoff 1` pads use the first,
   `cycle S` borrow groups the second (B12, B14 above). Engine lines fell
   (the timed-target helpers moved to `kontra-plan`), cap 15,479 → 15,406.
   Proof: `tests/translate.rs`
   `a_grab_fades_a_blocknoteoff_pad_to_silence_at_fadetime` (translated kit
   through the engine: note-off and pressure at the threshold ring on,
   pressure above it is half way down at `fadetime`/2 and silent from
   `fadetime`, for two fadetimes),
   `a_fast_repeat_can_borrow_a_neighbour_take_and_a_slow_one_cannot`,
   `prepare` `a_recent_rule_answers_only_fast_repeats`, and the `laws`
   borrow tests; each engine test fails with the engine change disabled.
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
| Playback laws (step 4b) | Compile/ABI | linux-x86_64 | `matari fast kontra -p kontra-format-toontrack` (`KONTRA_TOONTRACK_REQUIRE=1 KONTRA_TOONTRACK_PATH=<SDX root>` for the library test) | Exit 0; laws, fx and translator tests pass, SL-Avatar law test runs | PASS (2026-12-01, linux-x86_64, 49/49) |
| Kit view & alpha/note primitives (step 7, G7/G8) | Compile/ABI | linux-x86_64 | `matari fast kontra -p kontra-ui-model -p kontra-face -p kontra-ui-pictures -p kontra-ui-view -p kontra-ui` | Exit 0; `KitLayout` parse, alpha hit/shadow fall-through, velocity scaling, hover highlight, right-click menu, SL-Avatar pad→zone mapping pass | PASS (2026-12-02, linux-x86_64) |
| Kit view visual shots (step 7) | Validator/Runtime | linux-x86_64 | `KONTRA_SHOT_KIT=<SL-Avatar>/SampleProjs/EZDrummer.s20 KONTRA_SHOT_KIT_ONLY=1 build-slot cargo run --release -p kontra-ui --example app_shot -- /tmp/kontra-kit-shots` | `940×600`, `1180×780`, `2124×1404` kit, hover, and swap shots inspected; aligned stands/drums, no clipping, ~0.99 ms/frame | PASS (2026-12-02, linux-x86_64) |
| Drum swap & store reuse (step 8, G6) | Validator/Runtime | linux-x86_64 | `build-slot cargo test --release -p kontra-host --test toontrack_kit -- --nocapture` | Exit 0; unchanged samples stay resident (0 B on no-op, 286/343 MiB vs 2097 MiB on SL-Avatar swaps in 438–607 ms), mixer edits & `SavedPart` survive | PASS (2026-12-02, linux-x86_64) |
| Pressure choke & layer borrowing (step 9) | Compile/ABI | linux-x86_64 | `matari fast kontra -p kontra-format-toontrack -p kontra-prepare -p kontra-behaviour` | Exit 0; grab fade, borrow and `Recent` rule tests pass | PASS (2026-12-02, linux-x86_64, 77/77) |
| Note Length (forced 0-release) & pad-scoped fades | Validator/Runtime | linux-x86_64 | `matari fast kontra -p kontra-engine -p kontra-format-toontrack -p kontra-format-native -p kontra-prepare -p kontra-host -p kontra-ui -p kontra-plugin` + `app_shot` at `940×600`, `1180×780`, `2124×1404` | Engine 0-release (one-shot, long release, AHD, release triggers), alias-key pad note-off/grab fades, `SavedPart` persistence & reinstall survival, UI toggle & kit click release pass; `arch_guards`, `tokens`, clippy `-D warnings` clean; PNGs inspected | PASS (2026-12-02, linux-x86_64) |
| Oracle parity & effect null (steps 5, 6) | Validator/Runtime | linux-x86_64 | per step, named in the Plan | Per step | PENDING |
| Full PR verification gate | Validator/Runtime | linux-x86_64 | `matari check origin/main --project kontra` | fmt, tests, clippy, ratchets green | PENDING |

## Unverified Boundaries & Promotion Gate

- The user's libraries are not in CI: real-bank checks run on the author's host only.
- The vendor-render oracle runs under wine on the author's host only.

## Open questions
- SD3-era banks use the same `ttpw` layout (`SL-SD3_Electronic`: 50/50 samples pass the F4 invariants with format tag 3 and 18-bit source). `SL-Perc` has no extra top-level chunk: 8,488 of its 10,200 takes are 8 bytes longer in `oidx` than their RIFF (near-silent values after it); the RIFF size bounds the read.
- Bit-exactness: confirm the decode against an SD3 render of one hit (oracle) before claiming parity.
