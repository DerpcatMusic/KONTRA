---
status: implemented
project: kontra
owner: antigravity
created: 2026-12-06
updated: 2026-12-08
proof_scope: internal
evidence_freshness_days: 180
---

# Ample Sound Instrument Format Specification (`.ascf`, `*_DBConfig.cf`, `attack-*.dat`)

Empirical black-box specification verified against the AGM (Ample Guitar M), AGVC (Ample Guitar VC), and AMH (Ample Metal Hellrazer) sample libraries (482 `.ascf` files, 17,101 `aswv` blocks, 7 `*_DBConfig.cf` configuration files, and 3 `attack-*.dat` transient offset tables).

---

## 1. `.ascf` (`aswv`) Sample Container

An `.ascf` file is a back-to-back sequence of self-describing audio blocks with no file-level header, no footer, no central directory, and no padding between blocks. Block `k + 1` begins immediately at `offset_k + 32 + frames_k * channels_k * bytes_per_sample_k`, tiling cleanly to exact EOF across all 482 inspected files.

### 1.1 Block Header (32 bytes)

| Offset | Size | Type / Encoding | Field | Verified Value / Notes |
| --- | --- | --- | --- | --- |
| `0x00` | 4 | ASCII | Magic | Always `b"aswv"` |
| `0x04` | 14 | ASCII | Signature | Always `b"PleaseDontHack"` |
| `0x12` | 1 | `u8` | `channels` | `1` (mono, 11,826 observed blocks) or `2` (stereo, 5,275 observed blocks) |
| `0x13` | 1 | `u8` | `bytes_per_sample` | Always `3` (24-bit) in all 17,101 observed blocks |
| `0x14` | 4 | `u32` LE | `frames` | Sample frames per channel |
| `0x18` | 4 | `u32` LE | `reserved` | Always `0` in all observed blocks |
| `0x1C` | 4 | ASCII | `tag` | Always `b"boom"` in all observed blocks |
| `0x20` | `frames * channels * bytes_per_sample` | PCM | Payload | Raw interleaved PCM |

### 1.2 Audio Payload & Sample Rate

- **Encoding:** Uncompressed, signed, little-endian 24-bit integer PCM, interleaved by channel (`L0, R0, L1, R1, ...` for stereo).
- **Normalization:** `f32::from(sample_i24) / 8_388_608.0` (`2^23`).
- **Sample Rate:** Not stored in the `.ascf` header. Autocorrelation fundamental-frequency measurement across `Sus1..Sus7` open-string recordings against declared `RootNote` MIDI pitches confirms **44,100 Hz** across all libraries (e.g. `RootNote=64` measures `~329.10–331.58 Hz` at 44.1 kHz vs expected `329.63 Hz`; `RootNote=45` measures `~110.53–111.36 Hz` vs expected `110.00 Hz`), and frame counts are multiples of 44,100-based durations (e.g. `352,800 = 8 s`, `441,000 = 10 s`, `705,600 = 16 s`, `1,323,000 = 30 s`).

---

## 2. `*_DBConfig.cf` Library Mapping Container

### 2.1 Outer Container Encoding

`*_DBConfig.cf` is a UTF-8 ASCII text payload encoded with JUCE `MemoryBlock::toBase64Encoding()`:

```text
<decoded_byte_length>.<encoded_chars>
```

1. `<decoded_byte_length>` is an unsigned decimal integer before the first `.` (`0x2E`), giving the exact uncompressed/decoded byte length.
2. `<encoded_chars>` uses the 64-character alphabet:
   ```text
   .ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+
   ```
   (index `0` = `'.'`, `1..=26` = `'A'..='Z'`, `27..=52` = `'a'..='z'`, `53..=62` = `'0'..='9'`, `63` = `'+'`).
3. Every group of `n` characters (`n` in `2..=4`) packs `n` 6-bit indices **LSB-first** into a 24-bit integer `v = sum(idx[k] << (6 * k))`, yielding `n - 1` output bytes `(v >> (8 * k)) & 0xFF` for `k in 0..n - 1`, truncated to `<decoded_byte_length>`.
4. There is no encryption, compression, or obfuscation key: decoding yields plain UTF-8 XML (`<?xml version="1.0" encoding="UTF-8"?>`).

### 2.2 XML Schema (`<DBConfigs>`)

Root element: `<DBConfigs DBName="<library_code>">` with four child sections:

1. **`<SampleConfigs>`** — list of `<sample .../>` elements:
   - `SampleID` (`u32`): 1-based sample identifier.
   - `GroupName` (`str`): articulation + string identifier (see §4).
   - `RootNote` (`u8`): MIDI root pitch (`0` for unpitched noise/percussion groups).
   - `NoteRangeLeft`, `NoteRangeRight` (`u8`): inclusive MIDI key range (`0..=127`).
   - `VelBottom`, `VelTop` (`u8`): inclusive MIDI velocity range (`1..=127`).
   - `VelLayer` (`u8`): 0-based velocity layer index (`0` = loudest layer, ascending toward softer layers).
   - `StartSamplePos`, `EndSamplePos` (`u64`): optional frame trim bounds (`0` = default start/full length).
   - `UseLoop` (`0|1`), `LoopStartPos`, `LoopEndPos` (`u64`): loop enable and loop frame bounds.
   - `UseCue` (`0|1`), `CueStartPos`, `CueOffset`, `CueNumFrames` (`u64`): cue offset metadata.
   - `Tune` (`f64`): fine tuning in cents/semitones (`0` in observed stock libraries).
   - `Gain` (`f32`): linear gain multiplier (`1` in observed stock libraries).
   - `CycleGroupID` (`u32`): references `<cycle CycleGroupID="...">`.
   - `Cycle` (`u32`): 1-based round-robin index within the cycle group.
   - `IsDounblingEnabled` (`0|1`, vendor spelling), `IsTuningEnabled` (`0|1`): engine doubling / auto-tuning eligibility flags.
   - `CompactFileName` (`str`): relative `.ascf` file name (e.g. `AGMCm-1.ascf`).
   - `Offset` (`u64`): exact byte offset of the `aswv` block header inside `CompactFileName` (verified 100% across all 15,356 sample entries in all 7 `.cf` files).

2. **`<GroupConfigs>`** — list of `<group .../>` elements:
   - `GroupID` (`u32`), `Name` (`str`)
   - `Attack` (`f32`, seconds; e.g. `0.005`, `0.2`)
   - `Decay` (`f32`, seconds; e.g. `0.5`)
   - `Sustain` (`f32`, dB; `0` = unity `1.0`, `-99` = silence floor `0.0`, converted via `10^(db/20)`)
   - `Release` (`f32`, seconds; e.g. `0.05`, `0.3`, `0.4`, `20`)

3. **`<CycleConfigs>`** — list of `<cycle .../>` elements:
   - `CycleGroupID`, `NumCycles`, `OwnerGroupID`, `RootNote`, `NoteRangeL`, `NoteRangeR`, `VelBottom`, `VelTop`, `VelLayer`.

4. **`<CompactConfigs CompactFileName1="..." .../>`**:
   - Enumerates all referenced `.ascf` files for the config.

### 2.3 Multi-Config & Mic Perspective Layout

- **AGM (`AGM_Library`)**: `AGMCm_DBConfig.cf` holds `GroupID 0..=74` (shared legatos `HO/PO`, slides `SD/SG/SO/SU`, `FA`, `FR`, `Pop`, `Rel`, `Res`, `Pre`, `ScrD/U`, `Sla`, `VibD/U`, percussion `Hit*`), while `AGMFg_DBConfig.cf`, `AGMPk_DBConfig.cf`, and `AGMSt_DBConfig.cf` each hold `GroupID 75..=103` (`Sus`, `PM`, `NH`, `SI`, `StrD/M/U`) for Finger, Pick, and Stereo/Strum perspectives.
- **AGVC (`AGVC_Library`)**: `AGVCBg_DBConfig.cf` (Bridge pickup, `GroupID 0..=84`) and `AGVCNk_DBConfig.cf` (Neck pickup, `GroupID 0..=84`) each contain a complete instrument.
- **AMH (`AMH_Library`)**: `AMHBg_DBConfig.cf` (Bridge pickup, `GroupID 0..=149`, 9 strings).

---

## 3. `attack-*.dat` Transient Offset Table

Plain-text line-oriented table (`\n` or `\r\n`), one entry per line:

```text
<GroupName>-<RootNote>-<VelLayer1Based>-<Cycle>|<Frame>
```

- `VelLayer1Based` is `sample.VelLayer + 1`.
- `<Frame>` is the post-attack sustain frame index (typically ~2,200–2,900 frames ≈ 50–66 ms at 44.1 kHz), positioned right at/after the initial pick transient peak. Observed in `AGVC_Library/attack-AGVCBg.dat` (1,385 lines), `attack-AGVCNk.dat` (1,373 lines), and `AMH_Library/attack-AMHBg.dat` (1,917 lines).

---

## 4. Guitar/Bass Articulation, Fretboard & Keyswitch Laws

### 4.1 String Tuning & Ranges

Group names ending in digits `1..=N` bind to physical string `1` (highest pitch) through `N` (lowest pitch):

| Library | Strings | Open Tuning (String 1 .. N, MIDI) | Fret Span per String |
| --- | --- | --- | --- |
| `AGM` | 6 | `64 (E4), 59 (B3), 55 (G3), 50 (D3), 45 (A2), 40 (E2)` | 20 frets (`40..=84`) |
| `AGVC` | 6 | `64 (E4), 59 (B3), 55 (G3), 50 (D3), 45 (A2), 40 (E2)` | 22 frets (`40..=86`) |
| `AMH` | 9 | `64 (E4), 59 (B3), 55 (G3), 50 (D3), 45 (A2), 40 (E2), 35 (B1), 30 (F#1), 25 (C#1)` | 24 frets (`25..=88`) |

### 4.2 Articulation & Noise Group Prefixes

| Prefix | Meaning | Trigger / Keyswitch Behavior |
| --- | --- | --- |
| `Sus` | Sustain | Default latching keyswitch (`SusC`) |
| `NH` | Natural Harmonic | Keyswitch `NHC` |
| `PM` | Palm Mute | Keyswitch `PMC` |
| `SI` | Slide In | Keyswitch `SIOC` |
| `SO` | Slide Out | Keyswitch `SIOC` / release-slide |
| `SD` / `SU` | Legato Slide Down / Up | Keyswitch `LSC` (and/or legato) |
| `HO` / `PO` | Hammer-On / Pull-Off | Keyswitch `HPC` (and/or legato) |
| `HOM` / `POM` | Muted Hammer-On / Pull-Off | Keyswitch `HPC` (AMH) |
| `SG` | Slide Guitar | Keyswitch `SGC` (AGM) |
| `Tap` | Fretboard Tapping | Keyswitch `TapC` (AMH) |
| `PH` | Pinch / Artificial Harmonic | Articulation / high-velocity harmonic (`PH`) |
| `Pop` | Pop / Snap | Articulation (`Pop`) |
| `FA` | Finger/Pick Attack | Short-decay attack layer (`Sustain = -99 dB`) |
| `Rel` | Key Release Noise | `Trigger::Release` matching string pitch |
| `Res` | Sympathetic String Resonance | Soft attack (`0.2 s`), resonant tail |
| `FR` | Fret Noise | Unpitched noise / choke |
| `Pre` | Pre-pick / Silent Press | Unpitched noise / choke |
| `StrD` / `StrU` / `StrM` | Strum Down / Up / Mute | Unpitched chord/mute noise (`StrM` chokes ringing strings) |
| `ScrD` / `ScrU` / `ScrP` | Pick Scratch Down / Up / Scrape | Unpitched FX noise |
| `Sla` | Slap | Unpitched FX noise |
| `VibD` / `VibU` | Vibrato / Body Noise | Unpitched noise |
| `HitRimOpen` / `HitTopMute` / `HitTopOpen` | Acoustic Body Percussion | Unpitched percussion (AGM) |
| `SFX` | Special FX | Unpitched FX (AMH) |

### 4.3 Keyswitch Placement & Per-String Polyphony

- **Keyswitches (Yamaha C3 = 60 convention):**
  - 6-string guitars (`lowest pitched root >= 40`): articulation keyswitches sit at `C0 = 24` (`Sus=24, NH=25, PM=26, SIO=27, LS=28, HP=29, SG/Tap=30`), cleanly below E2 (`40`).
  - Extended-range / 7–9-string guitars or basses (`lowest pitched root < 40`, e.g. AMH down to `25`): articulation keyswitches shift down one octave to `C-1 = 12` (`12..=18`) so no keyswitch collides with playable strings.
- **Per-string monophony:** Each physical string `s in 1..=N` receives a dedicated `VoiceGroup` with `voices = 1` (single note per string; playing a new note on string `s` chokes the prior ringing note on string `s`).

---

## 5. Presets & Built-in FX

Ample Sound presets (`.aspreset`, `.amp`, `.xml`) store XML (either plain UTF-8 or JUCE-base64 encoded) containing global tuning/capo/mic perspective levels and FX rack state:
- **Amp & Cab** (`AMP-*` parameters) -> `ir::EffectKind::AmpStack` + `ir::EffectKind::Cabinet` + `ir::EffectKind::Overdrive`.
- **Compressor** (`FX-Comp-*`) -> `ir::EffectKind::Compressor`.
- **Parametric EQ** (`FX-EQ-*`) -> `ir::EffectKind::Eq`.
- **Delay** (`FX-Delay-*`) -> `ir::EffectKind::Delay`.
- **Reverb** (`FX-Reverb-*`) -> `ir::EffectKind::Reverb`.

---

## 6. Out-of-Scope Notes

- **Riffer / Tab sequences (`.griff`, `.briff`, `.gp*`)** and **Strummer chord patterns**: sequencer/pattern formats outside static `ir::Instrument` zone translation.
- **Amp tube lookup caches (`*.lktable.dat`)**: proprietary runtime precomputed waveshaper tables; translated instead via standard `ir::AmpStack` voicings.
- **`UseCue` / `CueOffset` / `CueNumFrames`**: observed as `0` in all 7 stock `*_DBConfig.cf` files; parsed and validated, with non-zero cue regions reported via diagnostics when encountered.

## Verification Matrix

| Check | Tier | Target / OS | Exact Command | Pass Criterion | Status / Observed Evidence |
|---|---|---|---|---|---|
| Spec proof gate | Doc | any | `python3 tools/check-spec-proof.py plugins/kontra/docs/specs/ample-format.md` | Exit 0, zero proof errors | PASS (2026-12-08, linux-x86_64, `a30fa33185`) |
| Ample format crate tests | Validator/Runtime | linux-x86_64 | `build-slot cargo test --manifest-path plugins/kontra/Cargo.toml -p kontra-format-ample` | Exit 0, all parser/translation tests pass | PASS (2026-12-07, linux-x86_64, `a30fa33185`) |
| Host integration & UI tests | Validator/Runtime | linux-x86_64 | `build-slot cargo test --manifest-path plugins/kontra/Cargo.toml -p kontra-host --test ample` | Exit 0, `.acpf` preset & per-string VoiceGroup tests pass | PASS (2026-12-07, linux-x86_64, `a30fa33185`) |

## Unverified Boundaries & Promotion Gate

None — all in-scope container, config, preset, and voice-group boundaries verified in the matrix above.
