# Changelog

Newest first. Every release, with its full notes, is also on the
[releases page](https://github.com/DerpcatMusic/KONTRA/releases). The editor's
About box shows this file, embedded when the plugin is built.

- **Versions** follow SemVer (`MAJOR.MINOR.PATCH`). Every release raises PATCH;
  MINOR rises for major features; MAJOR marks milestone releases. "v3" names
  the engine architecture, not the version.

See [how changes reach the release notes](CONTRIBUTING.md#pull-requests-commits-and-releases).
The hand-written notes of the 0.3 series (the previous engine) live in git history (`docs/history/CHANGELOG-0.3.md`).

## 1.6.2 (2027-01-02)

> Major release delivering a 50%+ audio-thread CPU overhaul (sub-1 ms worst-case callbacks), a unified Perform/Sound/Mod/FX redesign, signed in-app auto-updates, custom Luau UI layers, and broad format parity fixes.

### Features
- feat: **Signed in-app auto-updates** — KONTRA now checks its own DerpcatMusic releases with embedded Ed25519 signature verification (open Settings or About -> Updates).
- feat: **Native instruments & Luau UI** — Tagged recording rules with mic trims and MIDI-controlled dynamic blends, plus custom Luau controls with vector layers alongside native maps.
- feat: **Signal graph, mixer rail & Health** — Trace groups to mixer channels, compare bus effects side-by-side, inspect 1-minute CPU history, and separate dormant samples from real load errors.

### Performance
- optimization: **Polyphonic playback & latency tails** — Cut audio-thread median time up to 54% and worst-case callback spikes by 88–93% across dense multi-mic, brass, wavetable, and voice-steal workloads.
- optimization: **Voice & filter engine** — Accelerated unity-pitch playback, sine oscillators, granular clouds, wavetables, envelopes, fades, and resonant/ladder/one-pole filters across portable x86-64 and AVX2/AVX-512 CPUs.
- optimization: **Compressed samples & streaming** — Over 2× faster NCW decoding, up to 4.8× faster 24-bit PCM mixdown, direct cross-block cache hits, and 1.5× faster wavetable prep.
- optimization: **Scripted instruments** — Over 2× faster Luau callbacks with zero audio-thread allocations, plus faster KSP execution, event handling, and host queries.
- optimization: **Effect racks & editor speed** — Skip silent buses, effect chains, and idle meters during playback; partial UI redraws and cached styling cut per-frame rendering overhead.

### Interface & Workflow
- improvement: **Unified bottom Modulators dock** — Persistent LFO, Env, Play, and Macro bank shared across Sound and Mod with high-contrast active keycaps across all 16 slots and dim vacant positions.
- improvement: **Welded Perform & Sound layout** — Replaced floating cards with hairline-welded bands, thinned Macros into a top strip, and tucked Amp Env and filter titles inside their curve plots.
- improvement: **Compact horizontal FX chains** — Redesigned group and bus inserts into wrapping ~1/3-size cards with aligned signal arrows and horizontal drag-reordering.
- improvement: **Mod indicators, Browser & Settings** — Compact top-half mod depth pies, vector script menu chevrons, folder-scoped browsing with direct snapshot loading, and crisp fractional-scale alignment.

### Format Compatibility & Fixes
- fix: **Kontakt effects & modulation** — Fixed tempo-sync decoding and unsyncing (EP Preamps, Reverb Delight, Ring Mod), live compressor retention, 3-band EQ scripting, and poly/channel aftertouch separation.
- fix: **Kontakt libraries & scripts** — Added support for older wavetable presets, large archived wallpapers (up to 48 MiB), `_pgs_changed` callbacks, trailing-point reals, and reliable Time Machine / array recall.
- fix: **Toontrack effects** — Fixed silent 0%-repeat slapback and stereo balance on delays, plus accurate rate scaling, tempo-sync divisions, and color range on chorus, vibrato, and flanger.
- fix: **UVI instruments** — Full static and live Digital EQ support (overall gain, transpose, band-pass, notch), stacked oscillator layer settings, and accurate control-to-insert routing.
- fix: **Ample instruments & portable builds** — Wired explicit play modes (Instrument/Keyboard/Solo), envelope decay/sustain, pedal tone stack, multi-tap stereo delay, and portable x86-64 release compilation.

## 1.6.1 (2027-01-02)

> Massive audio-thread CPU overhaul (50%+ faster polyphonic playback, sub-1 ms worst-case callbacks), principled UI redesign across Perform/Sound/Mod/FX, and broad Kontakt, UVI, Toontrack, and Ample format parity fixes.

### Performance
- optimization: **Polyphonic playback & latency tails** — Cut audio-thread median time up to 54% and worst-case callback spikes by 88–93% across dense multi-mic, brass, wavetable, and voice-steal workloads.
- optimization: **Voice & filter engine** — Accelerated unity-pitch playback, sine oscillators, granular clouds, wavetables, envelopes, fades, and resonant/ladder/one-pole filters for lower CPU at high voice counts.
- optimization: **Compressed samples & streaming** — Over 2× faster NCW sample decoding, up to 4.8× faster 24-bit PCM streaming mixdown, direct cross-block streaming cache hits, and 1.5× faster wavetable prep.
- optimization: **Scripted instruments** — Over 2× faster Luau script callbacks with zero audio-thread allocations, plus faster KSP script execution, event handling, and host queries.
- optimization: **Effect racks & idle playback** — Skip silent buses, effect chains, and idle meter updates during playback while cutting UI snapshot and host editing overhead.
- optimization: **Editor responsiveness** — Cut per-frame editor rendering overhead and repeated layout work across complex instruments.

### Interface & Workflow
- improvement: **Unified bottom Modulators dock** — Persistent LFO, Env, Play, and Macro bank shared across Sound and Mod with high-contrast active keycaps across all 16 slots and quiet dim empty positions.
- improvement: **Welded Perform & Sound layout** — Replaced heavy cards with hairline-welded bands, thinned Macros into a top strip, and tucked Amp Env and filter titles neatly inside their curve plots.
- improvement: **Compact horizontal FX chains** — Redesigned group and bus insert chains into space-efficient wrapping cards (~1/3 size) with aligned signal arrows and horizontal drag-reordering.
- improvement: **Cleaner modulation indicators & controls** — Shrunk modulation depth pies to compact top-half indicators, replaced broken script menu glyphs with vector chevrons, and fixed tight-window clipping.
- improvement: **Signed in-app updates & release notes** — Embedded KONTRA's independent personal update verification key and upgraded release notes to clean, grouped changelogs.

### Format Compatibility & Fixes
- fix: **Kontakt effects & modulation** — Fixed tempo-sync decoding and unsyncing on EP Preamps, Reverb Delight, and Ring Mod, live compressor parameter retention, 3-band EQ scripting, and poly/channel aftertouch separation.
- fix: **Kontakt libraries & scripts** — Imported community fixes for older wavetable presets, large archived wallpapers (up to 48 MiB), `_pgs_changed` script callbacks, and trailing-point real numbers.
- fix: **Toontrack effects** — Fixed silent 0%-repeat slapback and stereo balance on delays, plus accurate rate scaling, tempo-sync divisions, and color range on chorus, vibrato, and flanger.
- fix: **UVI Digital EQ** — Added full static and live script support for overall output gain, frequency transpose, band-pass, and notch band modes.
- fix: **Ample instruments** — Wired explicit play modes (Instrument/Keyboard/Solo), envelope decay and sustain, overdrive pedal tone stack, and stereo multi-tap delay routing.

## 1.6.0 (2027-01-02)

- feat: Write one rule for a collection of tagged recordings, with microphone trims and live MIDI-controlled dynamic blends in native instruments.
- feat: Build custom Luau controls with vector layers and use performance scripts alongside native instrument maps.
- feat: Trace a group to its mixer channel, compare bus effects in a grid and edit numbered modulators alongside the sample. Load reports identify interrupted imports, missing material and skipped controls.
- improvement: Browse only selected folders, scroll through every format, and open snapshots directly. Edit modulation routes, add or remove LFOs and envelopes, scroll large scripts, and review a minute of CPU use in Health.
- improvement: Health reports now distinguish dormant samples from loading failures and include script locations, unsupported operations and affected mappings.
- improvement: Improve rapid-note playback, script editing across formats, Kontakt sample playback and delay feedback, UVI event routing, and instrument artwork.
- improvement: Serve self-hosted body and display fonts with OpenType pair interlocks on the KONTRA website.
- improvement: KONTRA checks its own releases and offers signed plug-in updates from DerpcatMusic. Check manually in Settings or open Updates in About.
- fix: Keep knob modulation connected after script edits, update the intended Kontakt array element and route UVI controls to the correct oscillators and inserts.
- fix: Repair failed imported scripts, keep new script values after reopening, and refresh dependent scripts together. Improve dense-note playback and include host and renderer details in diagnostics.
- fix: Restore saved Time Machine speeds and tempo divisions, apply layer settings to every waveform in stacked UVI oscillators and keep file-loaded KSP arrays fresh on reload.
- optimization: Large instrument interfaces respond faster: turning, hovering, showing or hiding one control redraws only the part of the page around it, in every format.
- optimization: Make large scripts scroll more smoothly while instrument settings change and reduce repeated work during playback.

## 1.5.1 (2026-12-30)

- improvement: Streamlined Settings with top tabs, aligned preference rows, a single Library scroll view, About/Diagnostics links, clickable wordmark, and automatic theme contrast.
- fix: Keep the editor aligned with the host window at fractional display scales.
- fix: Fix UVI VoiceModulator per-voice stepping and consistent script array out-of-bounds reporting.
- fix: Keep Editor structure tree group names legible on compact windows while preserving full-width mapping canvas spacing.
- fix: Fixed root Samples drive scans, linked script loading, Time Machine Pro loops, quiet-gap release cutoffs, runtime group reload, KSP parity edge cases, and UVI script bypass.

## 1.5.0 (2026-12-28)

- feat: Redesigned the KONTRA interface around a single active part and three dedicated workspaces (Perform, Edit, and Mix) with a compact Parts rail, unified single-flow browser with explicit Add/Replace/Recall targets, streamlined 4-tool editor (Map, Sound, Mod, Script) with a resizable and expandable sample editor, live Perform macros on initial load, wired Duplicate/Velocity/MIDI Thru/Articulation controls, unified Health diagnostics, and cleaner visual hierarchy across native chrome and instrument views.
- improvement: Eliminated multi-mic drum onset CPU spikes (up to 20x faster block peaks on dense drum kits), cut average playback CPU up to 18% and worst-case spikes up to 32%, accelerated compressed sample decoding, preset loading, and library scanning, fixed Ample Guitar Neck pickup selection, honored UVI sample interpolation quality settings, restored drum hi-hat/snare CC controller routing, fixed Conflux native UI and scale queries, cleared reverb tails cleanly across all topologies on reset, protected note-off and pedal releases under heavy MIDI bursts, wired native Scala microtuning on preset load, and surfaced unsupported MODO Drum packs during library scanning.
- fix: Fixed seek, gapless playback, and preload boundary accuracy across FLAC, Ogg Vorbis, MP3, WAV, AIFF, NCW, and Toontrack decoders, added library-scoped application-data script lookup (fixing missing library .nka settings files), wired live cross-slot native UI control updates and gesture routing, enabled per-slot sample interpolation quality, reduced audio-callback page faults up to 98%, and accelerated instrument loading and drum sample decoding.

## 1.4.1 (2026-12-28)

- fix: Fix KSP ui_table declarations with runtime channel-count ranges, continuous looping when playback starts inside a loop, relative and case-insensitive legacy wallpaper loading, separate unsupported-format reporting for legacy encrypted UFS v2 banks, macOS 11+ standalone compatibility, and background file-manager reveal.
- optimization: Eliminated audio clicks, feedback runaway, and real-time CPU spikes when playing UVI / Falcon soundbanks by skipping muted layers and inactive convolution sends, spreading convolution FFT work across blocks, accelerating multi-voice filters, enabling native script execution, and stabilizing high-feedback delay shelving.

## 1.4.0 (2026-12-27)

- feat: The FX page has a mixer of all buses with real meters under the effects. Effects show what they do and you drag the curve: a four-band EQ with numbered points (drag for frequency and gain, wheel for Q, double-click for 0 dB), filter, compressor, limiter, gate, multiband, transient, reverb, delay, stereo and drive. The same editors open on the Play page and in the mixer. One undo takes back a whole drag. Map > Lanes shows one line per sample with search, key and velocity filters, sorting and a time ruler, and stays fast with thousands of samples. Waveforms no longer stay blank or get read again in large instruments.
- feat: Major Kontakt compatibility, performance, and diagnostics overhaul: fixed Replika Delay loading on Kontakt 6 instruments (removing false warnings), preserved AET spectral morphing during live control movement, fixed silent instruments caused by group purge/unpurge limits and Windows-style script data paths, added multi-part .nkc catalog and Kontakt 2-4 monolith/.nks/.nkm support, fixed KSP panel clipping/Z-order blocking clicks and hiding controls, added multi-slot performance view switching, fixed .nckp XY pad compilation, UTF-16 picture sidecars, and large animated strip decoding, eliminated multi-group twin rack CPU spikes and synchronous audio-thread disk IR loading, and added honest per-script/runtime-fault diagnostics with 1-click Copy Report and Save Report directly in the plugin.
- improvement: Buses and groups in the editor's tree fold away and big instruments scroll fast. Setup lists every bus in one row with its output, level, pan, solo and mute. The part header shows its artwork fading out again and a slim pan with a reading, and the wheel moves Tune.
- fix: The sample editor shows the true waveform with its plus and minus sides, and much more detail in the open sample, so a zoomed-in view stays sharp and short clicks show. Snap now moves loop points and new slices to real zero crossings, even in samples that are still on disk.
- optimization: Significantly reduced audio CPU load during dense orchestral glissandos and high-polyphony passages. Overhauled Ample Sound guitar playback (tighter note onset, per-fret tuning, polyphonic chords, balanced mic routing, and authentic Original view) and fixed hanging notes in VWinds flutes. Fixed missing interfaces on UVI Starter and Falcon patches, Kontakt multi loading with uninstalled MIDI tools, relative wallpaper resolution, and legacy K2 XML patches. Improved UI responsiveness in Conflux and Analog Strings, added scroll-wheel support in scripted preset browsers, wired header Tune editing end-to-end, fixed discarding unsaved Edit changes when closing an instrument, and stopped library discovery from scanning temporary system folders.

## 1.3.0 — 2026-12-26

> Major studio UI redesign, live Modulation Studio with drag-to-modulate, native Superior Drummer & Ample Sound integration, HiDPI library crispness overhaul, lossless `.kontra` v2 format, Apple Silicon SIMD parity, and deep Kontakt 8.13 / UVI Falcon / SFZ v2 / SF2 / DecentSampler accuracy & performance upgrades across 100+ pull requests.

### Studio UI, Editor Workbench & Mixer Redesign
- feat: **From-zero graphite studio workspace:** Rebuilt the shell, browser, rack, modals, and editor on a calm, consistent graphite plane hierarchy with flush studio chrome, machined tactile knobs, breathable parameter grids, unipolar level bars, and steady full-window reflow resizing without DAW host freezes.
- feat: **Play view & Edit Setup signal-flow overhaul:** Rebuilt the Play view around an ordered signal-chain hierarchy (`Sound → FX → Output`) and rebuilt **Edit → Setup** as a clear `Source & Amp → Group FX → Output` flow with direct inline editing, undo/redo, and real A/B state comparison.
- feat: **Phase-style stacked Edit FX & unified Console Mixer:** Replaced duplicate side-by-side mixer bays inside **Edit → FX** with active stacked effect modules, a signal-hierarchy breadcrumb, and the shared Console Mixer channel strip reused everywhere a mixer appears, paired with a single searchable `+` effect picker across Play, Edit, and the Console Mixer.
- feat: **Split Map & Wave editors:** Separated the **Zone Mapping** inspector (key/velocity ranges, fades, root, volume, pan, tuning) beside the 2D key/velocity grid from **Sample / Loop / Slice** controls attached directly to the multi-lane Waveform editor, with drag editing and loop mode controls.
- feat: **3-pane Script IDE with KSP & Luau syntax highlighting:** Upgraded the Script view with KSP and Luau syntax highlighting, inline row editing, live parameter tables, and explicit compile feedback.
- improvement: **Shared About, Settings & Diagnostics + accessibility:** Unified About, Settings, and Diagnostics onto one shared shell, added native macOS folder dialogs, improved screen-reader and high-contrast support, and upgraded the compact preset browser with recursive multi-format scanning and right-click reveal in file manager.

### Modulation Studio & Drag-to-Modulate
- feat: **Live-thumbnail Modulator Dock (up to 16 LFOs):** Replaced the cramped side-by-side LFO/Envelope wall with a compact live-thumbnail modulator dock supporting up to **16 LFOs per group** and a single full-width precision curve editor for the selected modulator.
- feat: **Live drag-to-modulate & depth badges:** Drag directly from any modulator onto any legal parameter with live cable routing, legal-target highlighting, magnetic snap, per-parameter modulation depth badges, all **16 modulation routes**, live macros, and direct **effect parameter modulation** targets.
- feat: **Playable MSEG curves & Smooth Random LFOs:** Added real playable multi-segment envelope generator (MSEG) LFOs with interactive curve editing and a **16-shape preset bank**, plus **Smooth Random (Perlin) LFOs** and full preservation of parameterized LFO waves.

### HiDPI Library Face Crispness & Zero-Clipping
- feat: **Content-classified hybrid HiDPI upscaler:** Added an intelligent HiDPI upscaler that distinguishes crisp pixel text/glyphs, icons, and artwork so legacy library panels, knobs, and labels stay sharp instead of blurry on Retina/4K displays.
- improvement: **Vector stock controls & Lanczos-2 downscaling:** Routed stock library labels and classic Kontakt knobs to sharp vector rendering, upgraded image downscales to Lanczos-2 with transparent-edge halo clamping, isolated glyph rasterization to eliminate neighboring character bleed, and added safe integer-scale snapping.
- fix: **Zero-clipping library panels:** Fixed Kontakt button/switch 1 px bottom-edge clipping (including Areia switches and toggles) and fractional-scale icon blur, fixed UVI menu & NumBox alignment, vertical pill/label centering, font metrics, Shreddage widget z-order, and skipped redundant legacy wallpapers when Kontakt 8 native UI is active.

### Native Drum Kit & Ample Sound Integration
- feat: **Superior Drummer / Toontrack right-click workflow & inspector:** Right-click any drum directly on the kit to swap drums (or clear to Empty), switch sticks/beater, audition, solo/mute close mics, or reset; replaced the cramped tray with a focused one-drum inspector for per-drum **tune, bleed, and decay**, with Shift+click soft audition.
- fix: **Superior Drummer preset loading & kit parity:** Fixed `CombinedPresets` discovery and loading (including deeper library folder layouts and Wine registry paths), fixed `SL-Perc` 98% sample truncation, hid uninstalled SDX packs from the browser, skipped building silent/disabled bleed groups, and added SD3 sidechain, `pad.autoattack`, `loadpitch`, and `micconf.mic` support.
- feat: **Native graphite Ample Sound view & real `.a*state` presets:** Rebuilt Ample Sound's interface in KONTRA's native graphite design with machined knobs, an interactive logarithmic fretboard, keyswitches, strummer/mechanics controls, and FX bays; added full `.a*state` XML preset parsing (amps, pedals, cabinets, mics, 8-band EQ, 6-tap delay, reverb) and fixed 6-string / FretNoise stacking clipping (`+13.4 dBFS`).

### Library Folder Management & `.kontra` v2 Format
- feat: **Overhauled Library Folder Manager & cross-OS auto-detect:** Easily add, replace, and deduplicate library root directories with automatic nested-root cleanup and cross-platform auto-detection for installed Kontakt, UVI, Toontrack, Ample Sound, and SFZ libraries (plus faster Wine and Native Access 2 discovery).
- feat: **Lossless `.kontra` v2 native format:** Full round-trip serialization for all 56 effects, 16 generators, custom UI schemas, seekable sample bundles, and delta/undo persistence.

### DSP Engines, Kontakt 8.13 Accuracy & Runtime Fixes
- feat: **3-band OTT Multiband Compressor & live FX metering:** Added a 3-band OTT Multiband Compressor effect and real-time audio-thread gain-reduction telemetry across dynamics effects.
- fix: **Calibrated multi-stage Amps, 12-model Cabinet & Kontakt FX accuracy:** Calibrated multi-stage guitar/bass preamp gain staging, BassTube clean sub-bass blend, and Twang/ACBox tone-stack corners; replaced legacy proxies with de-proxied multi-stage amps, 12-model Cabinet, `SurroundPanner` routing, Pro Compressor envelope/lookahead, Lo-Fi byte-8 truncation, Convolution IR volume envelopes, and live EQ1/2 + Formant I/II controls.
- fix: **Source modes & wavetable parity:** Wired Time Machine II, Time Machine Pro HQ, Tone Machine, and Beat Machine (256 slices) source parameters; verified all 34 wavetable warp/shaper pairs; fixed wavetable sine→saw mip-mismatch silence, AVX2/AVX-512 wavetable warp ramp drift, and restored bit-exact IEEE-754 phaser determinism.
- fix: **Real-world Kontakt library & KSP fixes:** Fixed silent patches caused by inverted automation links (e.g. `Vista - 3 Violins FFF Overlay`), eliminated silent-cull zombie voice leaks, fixed parallel-bus latency compensation and delayed bus-tail runaway/NaN blowups (`Alarm Shimmers` and multi-bus send cascades), fixed `.nkm` multi `LoadArray` and slot loading, `$ENGINE_PAR_OUTPUT_CHANNEL` bus fallback, runtime `load_ir_sample` disk paths, `stop_wait(0)` with `wait_async`, KSP coroutine/binding limits, live voice-group mono tracking and steal priority, MPE pitch bend, and tempo-synced LFO rate modulation.

### UVI / Falcon Parity & Lua Scripting
- feat: **Live UVI FX & modulation parity:** Wired live `SampledReverb` damping/width and `Convolver.NormalizePower`, `SampleStartMillisecond`, `XpanderFilter` modes, `Drive` modes, 8-band `ParametricEQ`, `DualDelay` ratio/EQ, `GateReverb`, `SparkVerb` live smooth parameter ramping, `GainMatrix` >2-channel routing, `DigitalEq` Q, `Layer.NumVoicesPerNote`, `StepEnvelope.Levels`, `UserTable`, and `MultiEnvelope` loop/sustain.
- fix: **UVI Lua scripting & host playback fixes:** Fixed Lua `releaseVoice` under sustain, layer-scoped `playNote`, `changeNote`, tempo-integrated `getRunningBeatTime`, `fade2` ramps, host mute/main-bus gain preservation, empty image/font path guards, script sample path normalization, and multi-bus send cascade clipping on VWinds presets.

### SFZ v2 / ARIA, DecentSampler, SoundFont & Codecs
- feat: **SFZ v2 / ARIA upgrade:** Added `#define` macro preprocessing, `<curve>` tables, `*_oncc*` modulation, v1 + v2 LFOs, pitch/filter EGs, 3-band EQ, keyswitches (`sw_*`), `rt_decay`, `on_locc`/`on_hicc`, and `<control> set_ccN` initial CC states.
- feat: **SF2/SF3, DecentSampler & MP3 streaming:** Added SoundFont 2 custom modulators, SF3 Ogg Vorbis streaming, MP3 header probing and streaming decode, and DecentSampler multi-tag/choke/binding support.
- fix: **Eliminated silent SFZ & DecentSampler patches:** Added cached case-insensitive sample path resolution on Unix, preserved `//` inside SFZ `sample=` paths during comment stripping, and fixed FLAC/Ogg streaming seek fallbacks.

### Performance, Apple Silicon SIMD & Cross-Platform Reliability
- optimization: **Apple Silicon (ARM64) SIMD & DSP throughput:** Added ARM64 NEON SIMD parity across DSP kernels, unified cross-CPU effects and reverb kernels, added SIMD reverb and zero-copy pre-amp voice batching, and moved CC/EQ hot paths to O(1) lookup.
- optimization: **Faster loading & lower audio-thread CPU:** Sped up large patch preparation up to **38×**, sped up `.nkm` multi slot loading **1.9×–3×**, cached keystreams and unrolled UVI transforms, cut UVI Lua audio-thread overhead by **28–42%**, optimized KSP/VM hot paths, and moved zone indexing off the audio thread.
- fix: **Real-time audio safety & release validation:** Fixed offline-bounce stream `settle()` cache-publication ordering, hardened real-time audio-thread allocators and cross-platform RAM/file I/O, and wired automated `clap-validator`, `vst3validator`, and `pluginval` checks into multi-OS release builds.

## 1.2.1 — 2026-12-23

- optimization: Keep upcoming sample audio available during dense retriggers on heavily layered instruments.
- optimization: Reduce CPU use in parallel effects buses, layered script controls, and pitched sample playback.
- optimization: Reduce repeated work in layered instruments with smoothed modulation, moving sends, pitch shifting, script-driven parameter changes, and linked compression.
- optimization: Avoid a first-use allocation on dense notes, reduce repeated CPU work during serial playback, and reduce voice selection work when large stacks of layers hit the polyphony limit.
- fix: Reduce extra work when triggering layered sounds and reading loop boundaries, fix false missing-frame reports on streamed loops, and hold one-shot modulation at its final value when a matching looping oscillator is active.
- improvement: Welded sidebar settings, aligned mixer baselines, and responsive rack header layout polish.

## 1.2.0 — 2026-12-22

- **Reworked mixer console** — Rebuilt the docked mixer with per-strip dynamic level meters, stepped sub-channel expansion, mono/stereo routing toggles, batch rerouting across selected strips, and full right-click context menus.
- **Crisp native vector SVG artwork & UVI caption parity** — Instrument faces with SVG artwork now render as sharp GPU vector graphics at any HiDPI scale, and imaged UVI buttons no longer double-draw duplicate white text captions over button graphics.
- **Faster library panel loading & lower idle UI CPU** — Switched panel artwork sizing to fast header-prefix reads (avoiding full asset decompression during library layout) and added a persistent page index that dramatically cuts idle and hover UI overhead.
- **Lock-free state snapshots & rock-solid capture/macOS dialogs** — Rebuilt undo/snapshot capture around lock-free state journals, guarded capture/close races, moved macOS library folder dialogs off the blocking UI thread, and added VST3 factory integrity checks.
- **Calm tonal borders, unified color picker & studio icons** — Replaced harsh overlapping borders and redundant dividers with subtle tonal hairlines, added clean color swatches with a Hex/OKLCH popup color picker in Settings, and migrated toolbar and browser chrome onto crisp studio icons.
- **Native floating Settings window, studio typography & console-free Windows standalone** — Settings now open in a native floating OS window (with automatic in-window fallback), adopted Google Sans Flex and Geist Mono across the chrome, and removed the background console window on Windows standalone launches.

## 1.1.0 — 2026-12-18

<!-- Categories: feat: | fix: | improvement: | optimization: -->
- feat: **Hydrogen drumkits and 88.2–192 kHz** — Hydrogen drumkits load natively, and filters and effects keep their response at 88.2 to 192 kHz.
- feat: **Older Kontakt instruments** — Kontakt 2 to 4.2 instruments now load their panels and sound, and their round robin buttons work.
- fix: **Clicks on Linux** — Clicks and double-clicks in the editor no longer get lost on GNOME and other X11 desktops (Zorin, Ubuntu), so patches load from the browser again.
- fix: **Projects keep what library panels set** — Microphone loads, group levels and round robin switches a library panel made are saved with the project and come back on reopen.
- fix: **Library fixes** — GGD Modern & Massive and OKW libraries load and switch faster, large drum graphics stay on the GPU renderer, library artwork beside presets and in split libraries is found, and pictures keep their own size on panels.
- fix: **Notes no longer crackle** at some sample start offsets, and drag-out MIDI files keep their names.
- improvement: **Automatic problem reports** — Crashes on Linux and macOS, editor freezes, audio stalls, an editor that stops responding to the mouse, and failed preset or state loads are now reported automatically, so they can be fixed without a bug report.

## 1.0.4 — 2026-12-16

<!-- Categories: feat: | fix: | improvement: | optimization: -->
- fix: **Live UI scale switching & cross-platform HiDPI window resizing** — Fixed changing UI Scale in Settings double-scaling the plugin window instead of resizing smoothly to the target percentage, updated host minimum window bounds dynamically across UI scale levels, fixed Windows CLAP and HiDPI DAW hosts leaving an unscaled border during window drags, preserved initial window dimensions on Retina/HiDPI displays, and prevented XWayland double-scaling on Linux.
- improvement: **Accurate crash & startup-freeze diagnostics** — Eliminated false startup-freeze diagnostics after normal rendering, embedded exact build commit IDs, and deduplicated GPU fallback reports to one event per session.
- improvement: **Cross-platform release packaging & macOS arm64 cross-builds** — Cross-compile macOS arm64 releases on Intel macOS runners to avoid free-tier capacity stalls (#928), and fix Windows standalone packaging flag and `winhttp.dll` allowlist (#927).

## 1.0.3 (2026-12-15)

<!-- Categories: feat: | fix: | improvement: | optimization: -->
- fix: **Windows 10 & 11 GPU rendering, standalone DPI scaling, and keyboard focus** — Fixed embedded window presentation and blank/frozen standalone rendering on Windows 10/11, forwarded standalone Win32 DPI scaling cleanly, restored reliable VST3/Win32 keyboard focus, and fixed Windows 10 opaque backdrop and dark titlebar handling.
- optimization: **Display-synced frame pacing across Windows, macOS, and Linux** — Switched editor refresh to monitor-synced VBlank pacing on Windows, ProMotion-aware DisplayLink pacing on macOS, and Wayland frame callbacks on Linux for smoother UI interaction and lower CPU usage.
- improvement: **Sharper UI typography** — Added cross-platform pixel-grid font hinting for crisper small instrument labels and controls on standard and HiDPI displays.
- improvement: **Expanded graphics & stability diagnostics** — Crash, freeze, and software-fallback diagnostics now capture GPU adapter, graphics API, driver, and display details across all platforms.

## 1.0.2 — 2026-12-15

- fix parallel temp file race and cloud-VM wake latency flake in kontra-stream tests (#919)

## 1.0.1 — 2026-12-14

- fix: **Native Direct3D 11 Windows GPU rendering & DAW stability** — Switched Windows GPU rendering to Direct3D 11 with host-thread editor timers and improved DPI/resize handling, fixing editor freezes and crashes in Bitwig Studio and other Windows DAWs.
- improvement: **Improved crash & freeze diagnostics** — Added lightweight host-safe lifecycle and crash diagnostics to catch UI freezes and unexpected errors across DAW hosts.

## 1.0.0 — 2026-12-13

- **Kontakt 8.13 Full-Stack Parity (Zero Real L0 Gaps across 1,487 Registered ABI Symbols)**:
  - feat: Kontakt 8 host runtimes — NKS2 hardware navigation (`set_nks_nav_name`, `set_nks_nav_par`, `reset_nks_nav`, live `$CONTROL_PAR_NKS_*` parameter metadata), Komplete UI `.kscript` parser and sandboxed live session (`load_komplete_ui`, `load_native_ui`), MIDI Tools (`Chords`, `Arp`, `Transpose/Quantize`) + Leap `.nkl` kit/performance FX runtime, and Master Editor Scala `.scl`/`.kbm` microtuning
  - feat: wired all 82 remaining modulation targets (source-mode grain/formant/play-direction, per-bus sidechain triggers, and full filter/FX modulation addresses), 43 `$ENGINE_PAR_*` parameters, `$EVENT_PAR_*` / `$CONTROL_PAR_*` parameters (including `CONTROL_PAR_IDENTIFIER` live lookup), MIDI 2.0 per-note controllers, and KSP runtime commands (`set_voice_limit`, `set_global_key`/`scale`, `dont_use_machine_mode`, `will_never_terminate`, `subscribe_async`, `show_library_tab`)
  - feat: real Kontakt DSP engines replacing legacy approximations — `Raum` (Grounded/Airy/Cosmic + Freeze), `Replika Delay` (Modern/Vintage/Analogue/Tape/Diffusion), `Dirt`, `Wow/Flutter`, `Reverb Delight`, `AC Box`, `Bass Pro`, `Bass Invader`, `Superfast 100`, `Cat`, `Chainsaw`, `EP Preamps`, `Fuzz`/`Big Fuzz`, `Hot Solo`, `Jump`, `Twang`, `Van51`, `Skreamer Deluxe`, `Kolor`, `Beat Masher`, `Gater`, `Beat Slicer`, `Reverse Grain`, `Transpose Stretch`, 256-tap FIR `Cabinet`, `Convolution` ER/LR controls, `AET` ERB spectral morphing, and `Group Send Levels` routing
  - feat: full sampler source modes (`Beat Machine`, `Time Machine II/Pro`, `Tone Machine`, `Vintage S1200/MP60`), HQI resampling tiers, pedal sustain/sostenuto/half-pedaling, polyphonic vs. channel aftertouch isolation, per-group amp modulation, and Bus `-2` direct bypass routing
  - feat: `.nkb` bank program-change switching (128 programs per part, background prepare + click-free swap), 64-part `.nkm` multi support, 512 host automation slots, interactive MIDI CC Learn menus, `.nksn` snapshot recall, Kontakt 1–4.1 XML `.nki` & Kontakt 8 `Kon8` container schemas, legacy `.bmp` skin artwork decoding, and `ui_label` MIDI drag-out export
  - fix: KSP semantic fixes including invalid group index isolation (no longer aliasing `$ALL_GROUPS`), Send FX dry-bleed elimination, runtime `$ENGINE_PAR_EFFECT_SUBTYPE` Monark switching, and `O(1)` flat polyphonic lookup tables
  - improvement: machine-attested `L0`–`L4` proof ledger (`docs/parity/PARITY-LEDGER.md`) with real-`Engine` L2 audio oracle suites covering all 78 Kontakt DSP/modulator modules (`Kontakt L0: 175 -> 2 unregistered-only`, `L2: 887/1489`)
- **UVI Workstation 4.0.9 & Falcon 3 Parity (Zero L0 Gaps across 467 Official ABI Symbols)**:
  - feat: all 12 synthesis oscillators (`Additive`, `HyperSaw`, `BuchlaOscillator`, `PdOscillator`, `FmExplorerOscillator`, `VosimOscillator`, `PluckOscillator` with exact waveguide phase-delay pitch compensation, `BowedStringOscillatorModal`, `HarmonicResonatorsOscillator`, `OmegaOscillator`, `SuperVPScrub`, `TextureOscillator`) plus `<Synth>` and `<Part>` multi-part container translation
  - feat: all 90 remaining UVI FX, Legacy FX, Analyzer, `Diffusion`, and `<Engine>` XML elements (`122` registered UVI DSP modules, `182/182` official ABI elements covered with zero fabricated attributes)
  - feat: closed all 67 UVI Lua API gaps — `onProgramChange`, `polyAfterTouch`, `enable_nrpn_as_cc`/`enable_rpn_as_cc`/`enable_data_entry_as_cc`, `setPlaybackOptions`, `fadein`/`fadeout`, `sendScriptModulation`, `beat2ms`/`getBeatTime`/`getBarDuration`, `waitForRelease`, `FileSelector`, layer/group string resolution, and live widget color syncing (`UVI L0: 211 -> 0`, `L2: 324/467`)
- **Universal Cross-Platform UVI Library Scanning & `.ufs` Loading**:
  - fix: decode XML-escaped JUCE `UVIWorkstation.settings`/`Falcon.settings` search paths, UTF-16LE BOM Windows config files, and macOS binary `bplist00` preferences (`plutil`) so UVI libraries auto-discover reliably on Windows, macOS, and Linux
  - fix: scan all standard per-OS `UVISoundBanks` locations, split multi-bank directories cleanly without locked banks poisoning sibling `.ufs` archives, and support `.uvim` and `.m5p` presets
  - fix: fresh-machine `.ufs` mode-2 deferred WAV/AIFF and `<UVI4>`/`<UVI_SOUNDBANK_D` key recovery without requiring pre-cached local keys
  - fix: resolve Windows `\\?\` verbatim path mismatches, preserve broad root folders containing stray top-level presets, replace destructive Windows `remove_file` fallback with rollback-safe atomic backup swap, prevent `scan.lock` truncation, and re-check protected banks on incremental scans
- **Click-Free Real-Time Audio Engine & Performance**:
  - fix: eliminated audio clicks and pops across batched AVX-512/AVX2 LP2/LP4 SVF transitions (per-block coefficient ramping and `prev_g`/`prev_damping` sync), `BusSend` gain ramping, voice-steal fade-outs, patch switches, `Wow/Flutter` and `Kolor` DC bias offsets, `Raum` Fade/Cosmic Freeze continuity, `Replika` ring-buffer flush, and `DualTexture` Nyquist SVF stability
  - optimization: eliminated `RtPool` priority inversion, futex unpark syscalls, and unbounded RT-thread spinning on `SCHED_OTHER` workers; zero audio-thread heap allocations, locks, or stack blowups across all new synthesis cores, source modes, and Kontakt 8 runtimes
- **Newer Format UIs, Interactivity & Viewport Performance**:
  - feat: DecentSampler `<ui>` parser & native face (tabs, knobs, controls, multi-state buttons, menus, strip slicing, keybed colors), Falcon `InfoPage`, Ample Sound & Superior Drummer 3 UI interactivity, SFZ `Binding::Cc`, live MIDI meters, and NUI scroll-wheel support
  - improvement: interactive 2D scrollbars with wheel chaining/coalescing, post-layout scroll clamping, overlay-bleed prevention, `ImageFit::Linear` & `Pictures` LRU off-lock trimming, target-change hover gating, and memoized editor rects for responsive, zero-lag UI rendering

## 0.7.3 — 2026-12-13

- monorepo: global neon-rigor plugin, parallel lease unblock, mirror/release & changelog hygiene (#866)

## 0.7.2 — 2026-12-11

- improvement: Compact overview layout, refreshed support copy, and updated community links (#841).
- improvement: Native Linux file dialog integration via XDG desktop portals.
- fix: Cleaned up license attribution and public release hygiene (#829, #836).

## 0.7.1 — 2026-12-11

- Unified MORF 1 and MORF 2 dependency resolution onto a single repository (`v1`/`v2` branches)
- Faster parity-board identifier indexing (46.8s -> 9.3s, 5.0x speedup)
- Updated release and verification workflows to Rust 1.100.1 for MORF 2 compatibility

## 0.7.0 — 2026-12-08

- **Edit Tab Pro**: non-destructive live instrument editing with group/zone mapping, modulation routing, A/B comparison, undo/redo history, and pipelined `ReadEdit` state synchronization (#777)
- **Major UI & Rendering Overhaul (MORF 2)**: incremental subtree layout caching, 4096×4096 LRU image atlas, dynamic Vulkan staging, nested memoization with `El::nudge` & outer opacity, `GpuState` fallback breaker, PNG strip caching, and event-driven audio-to-UI wakeups with zero idle polling (#776, #777)
- **Format & Library Parity Overhaul**:
  - **Ample Sound**: native Ample UI face, `.acpf` preset support, VoiceGroup string/choke stealing fixes, and automatic directory detection (#777)
  - **Falcon / UVI**: interactive macro pages, UFS archive caching, O(1) Lua UI dirty revisions, geometry/page runtime sync, and single-owner lock-free TLSF Lua arenas with heap-growth-gated incremental GC (#777)
  - **Kontakt (KSP / NUI)**: KSP grid/panel/z-layer/wallpaper/TGA fixes, NUI layout & leak fixes, and 537/537 Kontakt 8 oracle probe parity (#777)
  - **Superior Drummer 3**: accurate kick/hi-hat/cowbell kit positioning, packed TTF & image header decoding, and load caching (#777)
- **DSP Performance & Click-Free Audio Engine**:
  - Real-time thread pool (`RtPool`) with parallel voice rendering & multi-bus convolution, plus AVX-512 / AVX2 / NEON SIMD kernels with block-size-invariant bit-exact Hermite/Sinc resampling (#777)
  - Seven filter families (`Huovilainen`, `ArFilter`, `DaftFilter`, `MonarkLadder`, `SimpleLpHp`, `DualSkf`, `SvDual`) unboxed inline for zero RT heap allocations on note-on (#777)
  - Eliminated polyphony-transition filter clicks (PreAmp exact batching), added `HalfCosine` quietest-voice steal fade-outs, ramped stereo/master rack mixer gains to stop pan/mute/volume clicks, FTZ+DAZ denormal guard across all audio paths, and clamped on-screen keyboard pointer drags (#777)
- **Shared Controls & Cross-Platform Windowing**: cohesive fader-meter, pan wedge, and keybed controls (#767); native 4-OS desktop edge docking (#741); cross-platform outbound drag-and-drop (#719); and Metal/D3D12 HAL parity (#685)

## 0.6.31 — 2026-12-03

- Time-stretched notes keep a steady level instead of pulsing at every grain (#423)
- Time-stretched notes keep a steady level instead of pulsing at every grain (#420)
- morf-kits: music art — Face::Music, Shape::Glyph at its SMuFL origin, art in a w×h view, palette inks (K10–K13) (#595)
- Image derives PartialEq only, as morf::Image is no longer Eq (#563)
- morf-next: GPU outline text, native backdrop blur, no fallback caps (#558)
- morf-next: design-system kit tier, tokens, lint and core controls (#476)
- SD3 effect curves, note relays and a readable swap tray (#521)
- import SVF band-pass gain and DSP rate contract from DerpcatMusic/KONTRA #1606, #1608 (#534)
- Toontrack velocity nominals, velvol, takes, directional chokes and codec edges follow SD3 (#529)
- port the editor to MORF 2 with the kit and kontra-design (#527)
- Toontrack master bus, bleed blocks, swaps, bus routing and mutes translate right (#515)
- drums can play only for the note length (#510)
- every bus is editable, strips can add effects, user presets keep drum swaps (#514)
- Toontrack grab, borrowing, hi-hat and fade laws follow SD3 (#509)
- Toontrack cymbal grab (G1) and layer borrowing (cycle S) (#487)
- a swapped drum draws its new artwork; a released kit click ends its note (#483)
- Toontrack kit view and drum swap (G6-G8) (#472)
- every slot offers the same neutral effect kinds, whatever the format (Unit 8) (#464)
- every effect unit on a track is listed and editable in the mixer (Unit 7) (#463)
- morf-next: MORF 2 GPU present path, Visage encoder, and relay as the first migrated plugin (#443)
- Toontrack playback laws (layers, take choice, bleed, fades, chokes, effects) (#465)
- mixer edits save with the part and come back on reload (Unit 6) (#461)
- Toontrack playback laws from the binary (B10-B18) (#462)
- Toontrack config parser, bank index and library reader (#445)
- mixer bus outputs, one plugin port per bus stem (Unit 5) (#450)
- ttpw decodes stereo and difference-coded Toontrack samples right (#447)
- mixer inserts and sends (Unit 4) (#444)

## 0.6.30 — 2026-11-29

- The project site has one generated Progress page and real docs (#411)
- Under the hood: the UI framework is now called MORF; builds on the pinned nightly compiler again (#416, #417)

## 0.6.29 — 2026-11-28

- Faster interface drawing: the live renderer redraws only what changed (#410)
- Under the hood: interface spacing and corner tokens (#409)

## 0.6.28 — 2026-11-28

- The editor opens on Windows 10 with older graphics cards (#408)
- Release builds run on older x86-64 CPUs (x86-64-v2) (#407)

## 0.6.27 — 2026-11-27

- DSP v4: effects and voices rebuilt, restored sessions wake without an open editor, and a Bitwig project migrator (#395)

## 0.6.26 — 2026-11-26

- The 18 missing Kontakt effect modules, every live Kontakt effect wired, and 23 modules calibrated against Kontakt 8.13.1 (#362, #363, #366)
- Lower CPU: voices, DSP kernels and racks optimized; whole-semitone pitch uses polyphase sinc kernels (#365, #337)
- UVI: keyboard zones play only mapped keys; sounds, mappings and effects swap live (#361, #364, #367)
- KSP: zone slices, 28 modulator controls and script parameters display as Kontakt shows them (#359)
- Mouse-wheel scrolling everywhere, and scrollable popovers (#360)
- Resizing the window reflows the editor; the browser drills into folders (#343, #345)
- Big multis load without hanging; a relinked library reloads with its samples (#357, #346)

## 0.6.25 — 2026-11-25

- Two looks: Original and KONTRA (#199)
- Effect and control readouts show what Kontakt 8.13 shows (#203, #219, #237, #239, #250)
- Loads and restores read on a loader thread, never on the control tick (#274, #276)
- Faster Kontakt loads: one sample search per archive, samples decode in tight loops (#304, #306, #314)
- Voices below -140 dB stop using CPU (#320)
- UVI mono samples pan with UVI's half-sine law (#201)
- 2,985 more scripts load: empty and very long strings read as Kontakt reads them (#243, #244)

## 0.6.24 — 2026-11-24

- About shows the version, the build's date and time, its target and formats, and this changelog
- Settings in clear sections; dropdown arrows drawn as icons instead of missing glyphs
- Appearance: theme presets, a tint control and per-colour editing, saved with your preferences; the default is neutral grey again
- Toggles, knobs, sliders, and latches switch instantly instead of easing; restored classic panner, mod/pitch wheels, and VLC-style master volume
- Preset browser redesign with format tabs, sort in the filter menu, and card grid
- Persistent event-driven library index with automatic library discovery, visible scan diagnostics, and auto-relocation of moved libraries
- A standalone KONTRA app (`KONTRA` / `KONTRA.exe` in Linux and Windows release archives)
- Kontakt parity improvements: Conflux fast snapshots & double-open fix, Analog Strings audio fix, start-condition precedence, wavetable routes, and unified Module/ModelId IR
- The plugin's version follows the release line (0.6.x) instead of 3.0.0-dev

## 0.6.23 — 2026-11-24

- kontra: Kontakt StepMod/GroupDynamics translation, ni-file hardening, and #132/L4 parity (Wave 1B) (#144)
- kontra: unified library UI IR (U1-U3), protection lock badge, and Conflux UX fixes (#145)
- ci,docs: move mirrors & moose-conformance to self-hosted runner, sync stack plan (#136)

## 0.6.22 — 2026-11-23

- morf,kontra: flat slider look for any plugin; quiet horizontal sliders stay horizontal (#131)
- fix(moose): harden AU and AAX host integration (#127)
- Fix KONTRA plugin load checks and idle editor updates (#126)
- moose,morf: Wave 1A + 1B — retire legacy GUI/truce/winit/wgpu 29, archive 4 plugins & sync lockfiles (#121)

## 0.6.21 — 2026-11-22

- fix(kontra-decentsampler): carry every documented effect type with its documented defaults (#116)
- kontra: audit and fix Kontakt translation stack (ni-file, effects, translator) (#115)
- feat(kontra-host): multi-stem AudioGraph output routing in RackAudio and lock-free Rack::set_param(ParamAddr) (#114)
- feat(kontra): real-time granular voice engine, AudioGraph sidechain detector routing, and Engine::set_param(ParamAddr) (#113)
- feat(kontra): IR vNext Phase 3 — AudioGraph DAG, unified Generator/EffectFamily, and polyBLEP Oscillator (#112)
- feat(kontra): IR vNext Phase 2 — compact SoA ZoneMatch/ZonePlay, L2-hot ZoneIndex pre-filter, and native .kontra format (#111)
- feat(kontra): IR vNext Phase 1B — PerNoteCc, NoteExpr (Vibrato/Expression), RrScope::Key, ParamAddr/ModRoute (#110)
- feat(kontra): IR vNext Phase 1A — separate decay/release curves, equal-power & CC crossfades, lorand/hirand random start rules (#109)
- fix(ci): drop Python 3.11 tomllib and unset CARGO_TARGET_DIR when installing cargo-moose (#108)
- fix(ci): drop Python 3.11 tomllib and unset CARGO_TARGET_DIR when installing cargo-moose (#108)
- feat(kontra,moose): complete new MORF + MOOSE cross-device migration (AU multi-out, Wayland resize, X11 dialog parenting, cancel/log hooks, morf::audit) (#107)
- feat(kontra): browse .sfz, .dspreset, and multi-preset .sf2 banks (Bank.sf2/BBB:PPP Name.sf2p) (#106)
- fix(ci): run mirror-locks.sh from exported dest dir so monorepo .cargo/config.toml does not mask public Cargo.lock (#105)
- moose: AU ABI v14, modernized AAX, wait-free audio entry, and 4-format plugin wiring (#104)
- fix(kontra): fix public mirror/nightlies, unpin stale moose, wake Tick when DAW suspends audio, surface Linux portal errors (#103)
- Deliver one signed notarized universal macOS installer ([#20](https://github.com/DerpcatMusic/KONTRA/pull/20) by @DerpcatMusic)
- engine(k-timemachine): Time Machine gap table; TM2/Pro laws waiting on Kontakt 8 READY ([#102](https://github.com/DerpcatMusic/KONTRA/pull/102) by @DerpcatMusic)
- Document the one-engine architecture ([#96](https://github.com/DerpcatMusic/KONTRA/pull/96) by @DerpcatMusic)
- Fix pending notes, channel stop timing and library load completion ([#3](https://github.com/DerpcatMusic/KONTRA/pull/3) by @DerpcatMusic)
- ci: streamline checks and verify daily snapshots ([#5](https://github.com/DerpcatMusic/KONTRA/pull/5) by @DerpcatMusic)
- Shared dsp::biquad coefficient designs (bit-exact, step 1) ([#91](https://github.com/DerpcatMusic/KONTRA/pull/91) by @DerpcatMusic)
- Expand channel KSP effects format and browser compatibility ([#4](https://github.com/DerpcatMusic/KONTRA/pull/4) by @DerpcatMusic)
- Apply scripted source routing and retain preset UI resources ([#65](https://github.com/DerpcatMusic/KONTRA/pull/65) by @DerpcatMusic)
- Fix step-envelope edits, script arrays and stale artwork completion ([#57](https://github.com/DerpcatMusic/KONTRA/pull/57) by @DerpcatMusic)
- Script state, UVI MIDI and library/editor fixes (0.3.403) ([#53](https://github.com/DerpcatMusic/KONTRA/pull/53) by @DerpcatMusic)
- Fix Kontakt readers, callback persistence and piano release (0.3.381) ([#51](https://github.com/DerpcatMusic/KONTRA/pull/51) by @DerpcatMusic)
- Accept shipped UI font licenses in Nightly bundles ([#49](https://github.com/DerpcatMusic/KONTRA/pull/49) by @DerpcatMusic)
- Fix cold explicit-target packaging for 0.3.306 ([#42](https://github.com/DerpcatMusic/KONTRA/pull/42) by @DerpcatMusic)
- Ship only the universal macOS installer ([#36](https://github.com/DerpcatMusic/KONTRA/pull/36) by @DerpcatMusic)
- Adopt current MORF native host, browser layout and portal dialogs ([#32](https://github.com/DerpcatMusic/KONTRA/pull/32) by @DerpcatMusic)
- docs: make README ultra concise ([#30](https://github.com/DerpcatMusic/KONTRA/pull/30) by @DerpcatMusic)
- Expose safe macOS signing phase diagnostics ([#28](https://github.com/DerpcatMusic/KONTRA/pull/28) by @DerpcatMusic)
- Ship reviewed 0.3.123 core fixes and native VST3 bridge completion ([#26](https://github.com/DerpcatMusic/KONTRA/pull/26) by @DerpcatMusic)
- Release 0.3.115 with reviewed host, processing and crash-recovery fixes ([#24](https://github.com/DerpcatMusic/KONTRA/pull/24) by @DerpcatMusic)
- Handle duplicate Developer ID chain certificates safely ([#19](https://github.com/DerpcatMusic/KONTRA/pull/19) by @DerpcatMusic)
- Release 0.3.83: processing, source metadata and notarized Mac delivery ([#17](https://github.com/DerpcatMusic/KONTRA/pull/17) by @DerpcatMusic)
- Harden large interfaces, transport, articulation restores and sample loops ([#11](https://github.com/DerpcatMusic/KONTRA/pull/11) by @DerpcatMusic)
- Fix nightly CLAP and VST3 manifest selection ([#7](https://github.com/DerpcatMusic/KONTRA/pull/7) by @DerpcatMusic)
- Versioned diagnostics, support reports and verified nightly releases ([#6](https://github.com/DerpcatMusic/KONTRA/pull/6) by @DerpcatMusic)

## 0.6.20 — 2026-11-17

- Scripts now hear the release of notes they end themselves, as in Kontakt, so script-driven release samples and legato bookkeeping follow the instrument. ([#1597](https://github.com/DerpcatMusic/KONTRA/pull/1597) by @DerpcatMusic)
- Native-page hover now works (Conflux shows its macro assign toggles), and file drops find a library's drop areas, with over-long paths left out. ([#1598](https://github.com/DerpcatMusic/KONTRA/pull/1598) by @DerpcatMusic)
- Augmented Orchestra's LFO shape, speed, sync and trigger controls, and its step modulator speed, now change the sound; matching modulators no longer move together. ([#1599](https://github.com/DerpcatMusic/KONTRA/pull/1599) by @DerpcatMusic)
- Augmented Orchestra's amp, filter and pitch envelope knobs now shape the notes you play. ([#1594](https://github.com/DerpcatMusic/KONTRA/pull/1594) by @DerpcatMusic)
- UVI arpeggiators and step modulators keep running while you move controls. ([#1591](https://github.com/DerpcatMusic/KONTRA/pull/1591) by @DerpcatMusic)
- Scripts now read the highest playing zone's ID, and change_vol/change_pan mode 2 sets an absolute level as the KSP manual describes. ([#1600](https://github.com/DerpcatMusic/KONTRA/pull/1600) by @DerpcatMusic)
- feat(host): onsets example; host block sizes ruled out for Areia ([#1596](https://github.com/DerpcatMusic/KONTRA/pull/1596) by @DerpcatMusic)

## 0.6.19 — 2026-11-15

- Vibrato/Chorus plays Kontakt's circuit, with COLOR 1 and 2 at last; script-made convolutions start with Auto Gain and survive a recall. ([#1595](https://github.com/DerpcatMusic/KONTRA/pull/1595) by @DerpcatMusic)
- Kontakt instruments keep their own voice limit and stealing mode, and SFZ polyphony, note_polyphony, off_mode and choke groups now play as sfizz plays them. ([#1571](https://github.com/DerpcatMusic/KONTRA/pull/1571) by @DerpcatMusic)
- Supercharger GT compresses when a script or knob raises COMPRESS; Freak's Radio and Sidechain modes and feedback play; scripts can load an impulse into a Convolution they created. ([#1588](https://github.com/DerpcatMusic/KONTRA/pull/1588) by @DerpcatMusic)
- Kontakt Glide follows its intensity and 12-semitone range, release-trigger Monophonic cuts repeated keys, DFD script offsets beyond S.Mod play from the start, and wavetable glides stay smooth. ([#1593](https://github.com/DerpcatMusic/KONTRA/pull/1593) by @DerpcatMusic)
- Audio, MIDI and array files dropped on a Kontakt library's drop areas reach its script; Conflux's empty and chosen FX slots draw and pick correctly. ([#1592](https://github.com/DerpcatMusic/KONTRA/pull/1592) by @DerpcatMusic)
- Kontakt snapshots now restore key tracking, reverse, release triggers and interpolation quality per group, and KONTRA can save a loaded snapshot back as a Kontakt snapshot file. ([#1586](https://github.com/DerpcatMusic/KONTRA/pull/1586) by @DerpcatMusic)
- feat(inspect): per-voice envelope trace for onset checks ([#1590](https://github.com/DerpcatMusic/KONTRA/pull/1590) by @DerpcatMusic)

## 0.6.18 — 2026-11-15

- Supercharger GT's compressor now plays, and scripts can load Psyche Delay, Vibrato/Chorus, Freak, Bite, Distortion, Stereo Modeller, Solid G-EQ and Convolution. ([#1579](https://github.com/DerpcatMusic/KONTRA/pull/1579) by @DerpcatMusic)
- Kontakt amplitude envelopes respect their volume intensity, and UVI envelope delays now hold before the attack. ([#1573](https://github.com/DerpcatMusic/KONTRA/pull/1573) by @DerpcatMusic)
- Conflux knobs and faders turn again, its assign toggles show on hover, and VWinds' Virtual Space highlights the seat you pick. ([#1576](https://github.com/DerpcatMusic/KONTRA/pull/1576) by @DerpcatMusic)
- KSP scripts read an effect module's starting settings as soon as they load it, and tempo-unit controls read the unit the instrument saved. ([#1584](https://github.com/DerpcatMusic/KONTRA/pull/1584) by @DerpcatMusic)
- KSP scripts read an effect module's saved settings even when KONTRA doesn't play that module yet. ([#1582](https://github.com/DerpcatMusic/KONTRA/pull/1582) by @DerpcatMusic)
- Augmented Orchestra's Maximizer now looks ahead, blends its slow release and limits its recovery rate like UVI's, instead of clipping onsets. ([#1581](https://github.com/DerpcatMusic/KONTRA/pull/1581) by @DerpcatMusic)
- Augmented Orchestra's Play Mode menu and Glide slider now change how notes play; VWinds' pitch-bend crossfades step as in UVI. ([#1578](https://github.com/DerpcatMusic/KONTRA/pull/1578) by @DerpcatMusic)
- a UVI preset loaded from a note while a control callback waits now loads paced, instead of landing all at once. ([#1575](https://github.com/DerpcatMusic/KONTRA/pull/1575) by @DerpcatMusic)
- VWinds' seat and room changes keep the new seat when the room size is applied with them. ([#1572](https://github.com/DerpcatMusic/KONTRA/pull/1572) by @DerpcatMusic)
- KSP scripts read back the controls they set on effect modules KONTRA doesn't play yet. ([#1574](https://github.com/DerpcatMusic/KONTRA/pull/1574) by @DerpcatMusic)
- UVI scripts' sample offsets, fades and note durations now act like UVI's, and a preset picked in the editor loads at once. ([#1569](https://github.com/DerpcatMusic/KONTRA/pull/1569) by @DerpcatMusic)
- VWinds' seat, microphone pair, room and room size, and Augmented Orchestra's convolution IR, Time and PreDelay now change the sound. ([#1566](https://github.com/DerpcatMusic/KONTRA/pull/1566) by @DerpcatMusic)
- KSP scripts that only read an effect module's settings now get the instrument's saved values. ([#1585](https://github.com/DerpcatMusic/KONTRA/pull/1585) by @DerpcatMusic)
- Presets keep their exact knob values; snapshots restore each group's source and modulators, not only its effects. ([#1580](https://github.com/DerpcatMusic/KONTRA/pull/1580) by @DerpcatMusic)
- switching a layer to mono while a chord is held now leaves only the new note sounding. ([#1583](https://github.com/DerpcatMusic/KONTRA/pull/1583) by @DerpcatMusic)
- Omni parts keep each port's and channel's pedal, bend and CCs apart, as Kontakt does; snapshots group by the library's own Snapshots folder. ([#1570](https://github.com/DerpcatMusic/KONTRA/pull/1570) by @DerpcatMusic)
- fix: clear the clippy errors main carries ([#1577](https://github.com/DerpcatMusic/KONTRA/pull/1577) by @DerpcatMusic)

## 0.6.17 — 2026-11-14

- Portamento now plays: UVI mono, legato and slide layers glide and keep their voice like UVI, and Kontakt Glide modulators glide at their Time or Speed setting. ([#1568](https://github.com/DerpcatMusic/KONTRA/pull/1568) by @DerpcatMusic)
- Supercharger GT plays its saved modes, Replika's Analogue, Vintage and Tape modes saturate and hiss like Kontakt's, and scripts can load four more effects. ([#1567](https://github.com/DerpcatMusic/KONTRA/pull/1567) by @DerpcatMusic)
- Kontakt envelopes start their attack 33 samples in, as Kontakt does, and saved sustain levels below full now play at Kontakt's level (they were far too quiet). ([#1562](https://github.com/DerpcatMusic/KONTRA/pull/1562) by @DerpcatMusic)
- Replika's Analogue, Tape and Vintage modes now play, Distortion's Tube sounds like Kontakt 8's, and DStortion and Supercharger GT are new. ([#1561](https://github.com/DerpcatMusic/KONTRA/pull/1561) by @DerpcatMusic)
- Replika's Modern mode now modulates its delay with DEPTH and RATE as Kontakt does. ([#1556](https://github.com/DerpcatMusic/KONTRA/pull/1556) by @DerpcatMusic)
- Conflux, VWinds and Augmented Orchestra panels draw as in their manuals: meters, key ranges, menus, arpeggiator steps and hidden knobs. ([#1564](https://github.com/DerpcatMusic/KONTRA/pull/1564) by @DerpcatMusic)
- Library file browsers list, scroll and pick files as in Kontakt; XY pads and text fields run their callbacks when Kontakt does. ([#1557](https://github.com/DerpcatMusic/KONTRA/pull/1557) by @DerpcatMusic)
- KSP controls report their type, size and grid position like Kontakt; ctrl-click resets and drags continue from the default. ([#1559](https://github.com/DerpcatMusic/KONTRA/pull/1559) by @DerpcatMusic)
- Conflux lists all its snapshots, Augmented Orchestra presets keep their LFO shape, and parts listen on Kontakt's ports A–D (A1–D16). ([#1565](https://github.com/DerpcatMusic/KONTRA/pull/1565) by @DerpcatMusic)
- UVI layers that limit their notes (VWinds sustain, Augmented Orchestra mono leads) now steal voices like UVI, and Augmented Orchestra presets load about 20% faster. ([#1560](https://github.com/DerpcatMusic/KONTRA/pull/1560) by @DerpcatMusic)
- Snapshots sit under their instrument in the header and restore as Kontakt does; scripts' automatable controls show in your DAW under Kontakt's names. ([#1555](https://github.com/DerpcatMusic/KONTRA/pull/1555) by @DerpcatMusic)
- UVI scripts no longer allocate on the audio thread when a knob or controller moves. ([#1523](https://github.com/DerpcatMusic/KONTRA/pull/1523) by @DerpcatMusic)
- ci(release): release twice a day, not every third PR ([#1554](https://github.com/DerpcatMusic/KONTRA/pull/1554) by @DerpcatMusic)

## 0.6.16 — 2026-11-14

- Library meters, waveforms, wavetables and text fields draw as Kontakt does, and small library text stays readable at 50 %. ([#1538](https://github.com/DerpcatMusic/KONTRA/pull/1538) by @DerpcatMusic)
- UVI widgets follow their mapper and unit; hierarchical menus open as sub-menus; the flute's path matching is linear. ([#1553](https://github.com/DerpcatMusic/KONTRA/pull/1553) by @DerpcatMusic)
- Heavy controls on UVI flutes stall the audio less when moved, about 5 ms at worst instead of about 6 ms. ([#1552](https://github.com/DerpcatMusic/KONTRA/pull/1552) by @DerpcatMusic)

## 0.6.15 — 2026-11-14

- The KSP coverage report ranks open rows by library use; get_ui_wf_property works. ([#1549](https://github.com/DerpcatMusic/KONTRA/pull/1549) by @DerpcatMusic)
- Moving a heavy control, such as the jazz harmonics knob on UVI flutes, no longer stalls the audio for about 100 ms. ([#1550](https://github.com/DerpcatMusic/KONTRA/pull/1550) by @DerpcatMusic)
- The KSP coverage table no longer shows a command as done when real library calls to it fail. ([#1551](https://github.com/DerpcatMusic/KONTRA/pull/1551) by @DerpcatMusic)

## 0.6.14 — 2026-11-14

- Wavetable quality settings now sound like Kontakt's, and scripts that read the date or time now work. ([#1547](https://github.com/DerpcatMusic/KONTRA/pull/1547) by @DerpcatMusic)
- Internal tool fix; no change for players. ([#1548](https://github.com/DerpcatMusic/KONTRA/pull/1548) by @DerpcatMusic)
- Morphology Evolved's snapshots play again: 100 of its 101 snapshots were silent, and now all 101 sound. ([#1545](https://github.com/DerpcatMusic/KONTRA/pull/1545) by @DerpcatMusic)

## 0.6.13 — 2026-11-14

- Wavetable instruments such as Conflux now follow their script's modulator wave shape, tuning and phase, so they sound closer to Kontakt. ([#1544](https://github.com/DerpcatMusic/KONTRA/pull/1544) by @DerpcatMusic)
- Multis now keep each instrument's MIDI channel, output, volume and pan, and run their own multi script, so split multis play each part on its own channel. ([#1539](https://github.com/DerpcatMusic/KONTRA/pull/1539) by @DerpcatMusic)
- Heavy controls in UVI library scripts, such as jazz harmonics on the VWinds flutes, now work instead of stopping with a script error. ([#1546](https://github.com/DerpcatMusic/KONTRA/pull/1546) by @DerpcatMusic)

## 0.6.12 — 2026-11-14

- Knobs and sliders no longer jump back and forth while you drag them, in every library and in the part header. ([#1543](https://github.com/DerpcatMusic/KONTRA/pull/1543) by @DerpcatMusic)
- UVI script knobs follow LFO, mapped, inverted and multiplicative routes; Xpander Algorithm II plays zero-delay; UVIScript Param* widgets and ParameterValue work. ([#1531](https://github.com/DerpcatMusic/KONTRA/pull/1531) by @DerpcatMusic)
- Libraries whose snapshots pick unloaded sounds, such as Morphology Evolved, play again instead of staying silent. ([#1541](https://github.com/DerpcatMusic/KONTRA/pull/1541) by @DerpcatMusic)

## 0.6.11 — 2026-11-14

- Preset names in the browser no longer repeat their folder's name, so snapshot and patch lists are easier to read. ([#1540](https://github.com/DerpcatMusic/KONTRA/pull/1540) by @DerpcatMusic)
- Scripts can now create user zones, load samples and loops into them, and set more zone parameters. ([#1535](https://github.com/DerpcatMusic/KONTRA/pull/1535) by @DerpcatMusic)
- Library knobs and sliders no longer jump back and forth while you drag them in a DAW. ([#1542](https://github.com/DerpcatMusic/KONTRA/pull/1542) by @DerpcatMusic)

## 0.6.10 — 2026-11-14

- Kontakt scripts can analyse samples (key, pitch, tempo, loudness), react to incoming MIDI and per-note controllers, and set voice limits. ([#1534](https://github.com/DerpcatMusic/KONTRA/pull/1534) by @DerpcatMusic)
- UVI scripts can delay controllers they post, and Kontakt multis now load a part per slot and reopen with a project. ([#1536](https://github.com/DerpcatMusic/KONTRA/pull/1536) by @DerpcatMusic)
- fix(engine): midi_in event params without indexing ([#1537](https://github.com/DerpcatMusic/KONTRA/pull/1537) by @DerpcatMusic)

## 0.6.9 — 2026-11-14

- Library dropdowns open as popups, and the window scales down to 50 % for small monitors. ([#1533](https://github.com/DerpcatMusic/KONTRA/pull/1533) by @DerpcatMusic)
- UVI scripts now change or hold back controllers, bend and aftertouch the way UVI does, and Kontakt scripts can set pitch bend and pressure. ([#1532](https://github.com/DerpcatMusic/KONTRA/pull/1532) by @DerpcatMusic)
- VWinds' breath, pitch-bend and transport handling now runs, and Kontakt scripts hear pitch bend and channel pressure. ([#1517](https://github.com/DerpcatMusic/KONTRA/pull/1517) by @DerpcatMusic)

## 0.6.8 — 2026-11-14

- Script and control changes to a group's filter or EQ after load are now heard, such as Una Corda's velocity-dependent tone. ([#1519](https://github.com/DerpcatMusic/KONTRA/pull/1519) by @DerpcatMusic)
- UVI libraries show their own artwork, the browser shows about ten libraries at once in a grid, and presets can be starred. ([#1530](https://github.com/DerpcatMusic/KONTRA/pull/1530) by @DerpcatMusic)
- Scripts can now use the MIDI object, read zone samples and loops, and detect a sample's pitch, key, loudness and tempo. ([#1529](https://github.com/DerpcatMusic/KONTRA/pull/1529) by @DerpcatMusic)

## 0.6.7 — 2026-11-14

- Conflux's Edit page lays out its modules and FX slots correctly, and its tabs and captions no longer show grey boxes. ([#1528](https://github.com/DerpcatMusic/KONTRA/pull/1528) by @DerpcatMusic)
- Kontakt scripts that read key-range names and notes, set poly aftertouch, colour map-editor events or load a Komplete UI now work. ([#1527](https://github.com/DerpcatMusic/KONTRA/pull/1527) by @DerpcatMusic)
- docs: KSP data and file side coverage table ([#1526](https://github.com/DerpcatMusic/KONTRA/pull/1526) by @DerpcatMusic)

## 0.6.6 — 2026-11-14

- The preset browser shows library pictures edge to edge, drops repeated names, finds presets by abbreviation such as tpt leg, highlights hits and works from the keyboard. ([#1525](https://github.com/DerpcatMusic/KONTRA/pull/1525) by @DerpcatMusic)
- Una Corda's mechanical noise (and any purged group a script turns on) now loads and plays. ([#1524](https://github.com/DerpcatMusic/KONTRA/pull/1524) by @DerpcatMusic)
- Libraries with smoothed LFO routes (Augmented Orchestra) use about a third less audio-thread CPU per voice. ([#1522](https://github.com/DerpcatMusic/KONTRA/pull/1522) by @DerpcatMusic)

## 0.6.5 — 2026-11-13

- UVI controllers that move script knobs (filter drive, MIDI curve) now play. ([#1518](https://github.com/DerpcatMusic/KONTRA/pull/1518) by @DerpcatMusic)
- Missing Kontakt and SFZ sample folders can be relinked too, and the Kontakt readers survive damaged chunk payloads. ([#1521](https://github.com/DerpcatMusic/KONTRA/pull/1521) by @DerpcatMusic)
- Loading a library now reports every stored setting the translators do not carry. ([#1516](https://github.com/DerpcatMusic/KONTRA/pull/1516) by @DerpcatMusic)

## 0.6.4 — 2026-11-13

- Kontakt script labels in the pixel font look like Kontakt's at 150 %, and grey fonts 20, 21 and 23 get their real weight. ([#1514](https://github.com/DerpcatMusic/KONTRA/pull/1514) by @DerpcatMusic)
- docs(perf): the 300-voice gap, measured ([#1520](https://github.com/DerpcatMusic/KONTRA/pull/1520) by @DerpcatMusic)
- feat(inspect): census runtime script faults across Kontakt libraries ([#1512](https://github.com/DerpcatMusic/KONTRA/pull/1512) by @DerpcatMusic)

## 0.6.3 — 2026-11-13

- The one-pole high-pass filter now cuts at the same frequency as in Kontakt. ([#1511](https://github.com/DerpcatMusic/KONTRA/pull/1511) by @DerpcatMusic)
- fix(engine): name the memo slot's aged value so clippy passes ([#1513](https://github.com/DerpcatMusic/KONTRA/pull/1513) by @DerpcatMusic)
- ci(release): say why notarization failed; skip 'none (…)' notes ([#1510](https://github.com/DerpcatMusic/KONTRA/pull/1510) by @DerpcatMusic)

## 0.6.2 — 2026-11-13

- Host tempo and transport changes reach scripts at the exact sample, and per-note pressure runs a script's poly-aftertouch callback. ([#1509](https://github.com/DerpcatMusic/KONTRA/pull/1509) by @DerpcatMusic)
- UVI instruments' Maximizer releases at UVI's rate, so busy passages pump less. ([#1503](https://github.com/DerpcatMusic/KONTRA/pull/1503) by @DerpcatMusic)
- step-envelope Smooth now follows the host tempo. ([#1500](https://github.com/DerpcatMusic/KONTRA/pull/1500) by @DerpcatMusic)
- Per-note pressure and brightness now reach each voice, and host macro automation lands on the exact sample. ([#1498](https://github.com/DerpcatMusic/KONTRA/pull/1498) by @DerpcatMusic)
- Una Corda plays in its stretched tuning again, instead of 5–6 cents off on most keys. ([#1497](https://github.com/DerpcatMusic/KONTRA/pull/1497) by @DerpcatMusic)
- tempo-synced LFO rate modulation and comb Q modulation now play in Augmented Orchestra. ([#1493](https://github.com/DerpcatMusic/KONTRA/pull/1493) by @DerpcatMusic)
- Convolution reverbs now honour their early and late Size settings, including Una Corda's Size slider. ([#1483](https://github.com/DerpcatMusic/KONTRA/pull/1483) by @DerpcatMusic)
- Augmented Orchestra Xpander, comb and flanger-feedback modulations now play. ([#1481](https://github.com/DerpcatMusic/KONTRA/pull/1481) by @DerpcatMusic)
- Wavetable instruments saved with a modulation oscillator (FM, PM, ring, mix) now play it, matching Kontakt. ([#1477](https://github.com/DerpcatMusic/KONTRA/pull/1477) by @DerpcatMusic)
- Augmented Orchestra's keygroup comb filters now sound, with their frequency following the controls. ([#1465](https://github.com/DerpcatMusic/KONTRA/pull/1465) by @DerpcatMusic)
- Augmented Orchestra's smoothed step sequences glide between steps instead of jumping. ([#1459](https://github.com/DerpcatMusic/KONTRA/pull/1459) by @DerpcatMusic)
- Augmented Orchestra's pulsing FX sends are steady across host block sizes and tempo changes. ([#1456](https://github.com/DerpcatMusic/KONTRA/pull/1456) by @DerpcatMusic)
- Augmented Orchestra's flanger, phaser and shaper mixes now follow their LFOs and step envelopes. ([#1445](https://github.com/DerpcatMusic/KONTRA/pull/1445) by @DerpcatMusic)
- Conflux's Raum reverb and Wow/Flutter now process sound, and its wavetable modulation oscillator (FM, PM, ring, mix) plays. ([#1447](https://github.com/DerpcatMusic/KONTRA/pull/1447) by @DerpcatMusic)
- UVI scripts now switch effect racks on and off and move effect settings such as EQ frequencies and reverb decay. ([#1446](https://github.com/DerpcatMusic/KONTRA/pull/1446) by @DerpcatMusic)
- Augmented Orchestra's LFO- and step-driven FX sends now pulse in time instead of sitting still. ([#1441](https://github.com/DerpcatMusic/KONTRA/pull/1441) by @DerpcatMusic)
- UVI instruments' effect on/off switches now change the sound. ([#1438](https://github.com/DerpcatMusic/KONTRA/pull/1438) by @DerpcatMusic)
- Conflux's Inharmonic control now works from its presets and modulation, not only when saved in the instrument. ([#1436](https://github.com/DerpcatMusic/KONTRA/pull/1436) by @DerpcatMusic)
- Wavetable instruments (Conflux) now play their Inharmonic mode, stretching or squeezing partials away from the harmonic series as Kontakt does. ([#1431](https://github.com/DerpcatMusic/KONTRA/pull/1431) by @DerpcatMusic)
- Shreddage's Slide Speed knob now changes how fast slides play, at their own pitch. ([#1426](https://github.com/DerpcatMusic/KONTRA/pull/1426) by @DerpcatMusic)
- Wavetable instruments (Conflux) now play at Kontakt's level (they were 7 dB too loud) and start each note at a random point in the cycle when Phase Random is up. ([#1424](https://github.com/DerpcatMusic/KONTRA/pull/1424) by @DerpcatMusic)
- Script labels in Kontakt's stock fonts match Kontakt's size, weight and placement. ([#1507](https://github.com/DerpcatMusic/KONTRA/pull/1507) by @DerpcatMusic)
- Learnt host macros carry the control's name, and Lua panel controls follow automation at the exact sample. ([#1506](https://github.com/DerpcatMusic/KONTRA/pull/1506) by @DerpcatMusic)
- Script switch and button pictures line up with Kontakt's to the pixel. ([#1502](https://github.com/DerpcatMusic/KONTRA/pull/1502) by @DerpcatMusic)
- Move any library panel control and it becomes host-automatable as Macro 1–8. Bounces no longer drop sample pages. ([#1495](https://github.com/DerpcatMusic/KONTRA/pull/1495) by @DerpcatMusic)
- Escape closes menus and Settings; part headers no longer repeat the preset's name. ([#1490](https://github.com/DerpcatMusic/KONTRA/pull/1490) by @DerpcatMusic)
- Menus and the loading indicator no longer cut their text short. ([#1487](https://github.com/DerpcatMusic/KONTRA/pull/1487) by @DerpcatMusic)
- Conflux's Edit and Settings tabs now switch the page. Any native page tab whose press re-renders it now works too. ([#1474](https://github.com/DerpcatMusic/KONTRA/pull/1474) by @DerpcatMusic)
- A library's view now fits the rack without scrolling the whole editor. ([#1471](https://github.com/DerpcatMusic/KONTRA/pull/1471) by @DerpcatMusic)
- Smoother library panels while turning knobs. ([#1467](https://github.com/DerpcatMusic/KONTRA/pull/1467) by @DerpcatMusic)
- Escape closes menus, and the list of a library's saved files fills its sheet. ([#1463](https://github.com/DerpcatMusic/KONTRA/pull/1463) by @DerpcatMusic)
- A library's own Save and Load buttons now open KONTRA's file sheet, and what they save is kept on disk for that instrument. Long preset names in menus read in full. ([#1453](https://github.com/DerpcatMusic/KONTRA/pull/1453) by @DerpcatMusic)
- UVI text too wide for its box narrows to fit and keeps its height, as in UVI. ([#1448](https://github.com/DerpcatMusic/KONTRA/pull/1448) by @DerpcatMusic)
- A UVI instrument's own Save/Load preset menu and a Kontakt script's file save/load now save and load back. Presets in the part header that share a name show the folder that tells them apart. ([#1440](https://github.com/DerpcatMusic/KONTRA/pull/1440) by @DerpcatMusic)
- Saving a preset: type the name and press Enter; the More button's tip no longer covers its menu. ([#1433](https://github.com/DerpcatMusic/KONTRA/pull/1433) by @DerpcatMusic)
- UVI menus keep their text clear of the dropdown arrow, and UVI single-line text draws at its full size. ([#1428](https://github.com/DerpcatMusic/KONTRA/pull/1428) by @DerpcatMusic)
- Morphology's LFO rate readouts show the rate in Hz. ([#1422](https://github.com/DerpcatMusic/KONTRA/pull/1422) by @DerpcatMusic)
- Clicking in KONTRA's window lets keys like Escape and typing reach it in your DAW. ([#1421](https://github.com/DerpcatMusic/KONTRA/pull/1421) by @DerpcatMusic)
- UVI labels with several lines space them as UVI does. ([#1419](https://github.com/DerpcatMusic/KONTRA/pull/1419) by @DerpcatMusic)
- Kontakt panels show the strip above their top controls as Kontakt does: Pacific's "Mic Mixer" and "Additional Controls" headings are no longer cut off. ([#1418](https://github.com/DerpcatMusic/KONTRA/pull/1418) by @DerpcatMusic)
- Kontakt 8 instruments draw their own curves and shapes: Conflux's velocity and aftertouch curves are no longer empty boxes. ([#1415](https://github.com/DerpcatMusic/KONTRA/pull/1415) by @DerpcatMusic)
- Escape closes the Settings and preset sheets. ([#1417](https://github.com/DerpcatMusic/KONTRA/pull/1417) by @DerpcatMusic)
- UVI instruments that move or resize a control after building their page now draw it in its new place: V Winds' ADV PITCH BEND and USE MPE menus no longer draw over other rows. ([#1416](https://github.com/DerpcatMusic/KONTRA/pull/1416) by @DerpcatMusic)
- UVI instruments draw their text at the size UVI does: V Winds' preferences no longer run words into their boxes. ([#1414](https://github.com/DerpcatMusic/KONTRA/pull/1414) by @DerpcatMusic)
- In UVI instruments, text labels line up where the instrument places them instead of drifting to the centre (Augmented Orchestra's sound browser, V Winds settings). ([#1413](https://github.com/DerpcatMusic/KONTRA/pull/1413) by @DerpcatMusic)
- Missing sample folders are reported once, and a moved library can be relinked from the Report tab. ([#1505](https://github.com/DerpcatMusic/KONTRA/pull/1505) by @DerpcatMusic)
- Kontakt scripts reading the Convolution, Chorus depth and Jump knob labels now get their text. ([#1499](https://github.com/DerpcatMusic/KONTRA/pull/1499) by @DerpcatMusic)
- Augmented Orchestra's FX macros no longer report as unplayed; their saved settings sound as saved. ([#1434](https://github.com/DerpcatMusic/KONTRA/pull/1434) by @DerpcatMusic)
- V Winds' EQ peaks now play at the right order, with no gap reported. ([#1430](https://github.com/DerpcatMusic/KONTRA/pull/1430) by @DerpcatMusic)
- Augmented Orchestra's FX layer (feedback comb, drive, filter) now sounds. ([#1425](https://github.com/DerpcatMusic/KONTRA/pull/1425) by @DerpcatMusic)
- a second instance of the same instrument uses much less memory. ([#1491](https://github.com/DerpcatMusic/KONTRA/pull/1491) by @DerpcatMusic)
- instruments with many voices use less memory. ([#1486](https://github.com/DerpcatMusic/KONTRA/pull/1486) by @DerpcatMusic)
- switching instruments gives memory back to the system instead of keeping every instrument ever loaded. ([#1479](https://github.com/DerpcatMusic/KONTRA/pull/1479) by @DerpcatMusic)
- loading an instrument no longer randomly pins several times more sample memory when part of the library is on a slower drive; instrument switches are measured. ([#1469](https://github.com/DerpcatMusic/KONTRA/pull/1469) by @DerpcatMusic)
- Script group-count and event-note reads cost less per call. ([#1466](https://github.com/DerpcatMusic/KONTRA/pull/1466) by @DerpcatMusic)
- Script host calls skip a redundant pure-op lookup. ([#1464](https://github.com/DerpcatMusic/KONTRA/pull/1464) by @DerpcatMusic)
- Note starts pick their zones from a per-key index, trimming chord-block CPU spikes. ([#1462](https://github.com/DerpcatMusic/KONTRA/pull/1462) by @DerpcatMusic)
- notes played while an instrument's samples are still loading start from their first frame instead of joining mid-sample. ([#1460](https://github.com/DerpcatMusic/KONTRA/pull/1460) by @DerpcatMusic)
- wavetable instruments keep their tables when the plugin loads their samples in the background. ([#1458](https://github.com/DerpcatMusic/KONTRA/pull/1458) by @DerpcatMusic)
- patches with many zones use much less CPU per block (Areia's median block 25 → 7 us). ([#1457](https://github.com/DerpcatMusic/KONTRA/pull/1457) by @DerpcatMusic)
- instruments become playable before their sample heads finish loading. ([#1451](https://github.com/DerpcatMusic/KONTRA/pull/1451) by @DerpcatMusic)
- UVI programs with scripts load faster again. ([#1454](https://github.com/DerpcatMusic/KONTRA/pull/1454) by @DerpcatMusic)
- ANALOG STRINGS and other big-script patches no longer take a 10-15 ms audio block while loading, and voices cost less CPU. ([#1449](https://github.com/DerpcatMusic/KONTRA/pull/1449) by @DerpcatMusic)
- Kontakt libraries with many archives open their sample archives in parallel. ([#1450](https://github.com/DerpcatMusic/KONTRA/pull/1450) by @DerpcatMusic)
- Instruments that aren't in memory yet load several times faster (ANALOG STRINGS from about a minute to under half a minute). ([#1444](https://github.com/DerpcatMusic/KONTRA/pull/1444) by @DerpcatMusic)
- Kontakt instruments with large sample archives read their member headers with fewer disk calls. ([#1432](https://github.com/DerpcatMusic/KONTRA/pull/1432) by @DerpcatMusic)
- ANALOG STRINGS and other patches with a send delay use less CPU while the delay is idle. ([#1427](https://github.com/DerpcatMusic/KONTRA/pull/1427) by @DerpcatMusic)
- KONTRA's editor uses the graphics card again after an earlier graphics crash, instead of staying on the CPU. ([#1412](https://github.com/DerpcatMusic/KONTRA/pull/1412) by @DerpcatMusic)
- a damaged or foreign project state now says so and starts with an empty rack; a fault in the audio render is silence plus a message instead of an unwind into the host. ([#1501](https://github.com/DerpcatMusic/KONTRA/pull/1501) by @DerpcatMusic)
- Pressing an instrument's own preset arrow twice quickly now leaves KONTRA's header on the second preset. ([#1492](https://github.com/DerpcatMusic/KONTRA/pull/1492) by @DerpcatMusic)
- Sustain-pedal releases now run the instrument's release scripts again when the pedal lifts, as Kontakt does. ([#1489](https://github.com/DerpcatMusic/KONTRA/pull/1489) by @DerpcatMusic)
- ANALOG STRINGS' own next and previous preset arrows change the preset in KONTRA's header again. ([#1482](https://github.com/DerpcatMusic/KONTRA/pull/1482) by @DerpcatMusic)
- Presets can now be saved from UVI instruments. ([#1437](https://github.com/DerpcatMusic/KONTRA/pull/1437) by @DerpcatMusic)
- docs(census): effect and filter law coverage, probed against Kontakt ([#1508](https://github.com/DerpcatMusic/KONTRA/pull/1508) by @DerpcatMusic)
- test(oracle): script_trace adds a mod-wheel sweep and retries zones ([#1504](https://github.com/DerpcatMusic/KONTRA/pull/1504) by @DerpcatMusic)
- docs(census): Kontakt census of 682 instruments; inspect action counts ([#1496](https://github.com/DerpcatMusic/KONTRA/pull/1496) by @DerpcatMusic)
- perf(memory): heap example splits a second instance's memory by site ([#1494](https://github.com/DerpcatMusic/KONTRA/pull/1494) by @DerpcatMusic)
- perf(reverb,engine): flat convolver tail, one voice pass per CC ([#1488](https://github.com/DerpcatMusic/KONTRA/pull/1488) by @DerpcatMusic)
- perf(reverb): spread the convolver's partition sum over its block ([#1484](https://github.com/DerpcatMusic/KONTRA/pull/1484) by @DerpcatMusic)
- fix(engine): zone index prefix sum without indexing ([#1485](https://github.com/DerpcatMusic/KONTRA/pull/1485) by @DerpcatMusic)
- perf(engine): refresh a callback's written notes once at its end ([#1480](https://github.com/DerpcatMusic/KONTRA/pull/1480) by @DerpcatMusic)
- perf(engine): memo LFO/envelope reads within a voice refresh ([#1478](https://github.com/DerpcatMusic/KONTRA/pull/1478) by @DerpcatMusic)
- perf(racks): skip voice-unit retunes to unchanged settings ([#1476](https://github.com/DerpcatMusic/KONTRA/pull/1476) by @DerpcatMusic)
- perf(dsp): cache halfband design; outlier blocks 134 to 43 ([#1475](https://github.com/DerpcatMusic/KONTRA/pull/1475) by @DerpcatMusic)
- perf(plan,filter): lazy LFO sine, skip unchanged tan ([#1472](https://github.com/DerpcatMusic/KONTRA/pull/1472) by @DerpcatMusic)
- perf(voice): zero only uncovered window frames; count voices ([#1470](https://github.com/DerpcatMusic/KONTRA/pull/1470) by @DerpcatMusic)
- feat(inspect): load vs play block timing, mean block ([#1468](https://github.com/DerpcatMusic/KONTRA/pull/1468) by @DerpcatMusic)
- perf(vm): fused compare/mask ops, direct num_groups and key_down ([#1461](https://github.com/DerpcatMusic/KONTRA/pull/1461) by @DerpcatMusic)
- feat(ui): KONTRA_FRAME_TIMES=1 prints editor frame stage times ([#1452](https://github.com/DerpcatMusic/KONTRA/pull/1452) by @DerpcatMusic)
- fix(load): the header warm-up builds on Windows again ([#1455](https://github.com/DerpcatMusic/KONTRA/pull/1455) by @DerpcatMusic)
- feat(inspect): slow blocks report the script work they ran ([#1442](https://github.com/DerpcatMusic/KONTRA/pull/1442) by @DerpcatMusic)
- build: raise the size caps to 1,500 lines per file and 15,000 per crate ([#1443](https://github.com/DerpcatMusic/KONTRA/pull/1443) by @DerpcatMusic)
- feat(inspect): per-block max and p99 audio-thread time ([#1439](https://github.com/DerpcatMusic/KONTRA/pull/1439) by @DerpcatMusic)
- refactor(kontakt): move eight effect families into their own crate ([#1435](https://github.com/DerpcatMusic/KONTRA/pull/1435) by @DerpcatMusic)
- fix(engine): plain voices play the same at every host block size again ([#1429](https://github.com/DerpcatMusic/KONTRA/pull/1429) by @DerpcatMusic)
- refactor(ui): move the library-face view into its own crate ([#1423](https://github.com/DerpcatMusic/KONTRA/pull/1423) by @DerpcatMusic)
- build: every release raises only the patch number ([#1420](https://github.com/DerpcatMusic/KONTRA/pull/1420) by @DerpcatMusic)

## 0.6.1 — 2026-11-13

- Settings › Size now makes the editor window 100 %, 125 %, 150 % or 200 % of its normal size. ([#1410](https://github.com/DerpcatMusic/KONTRA/pull/1410) by @DerpcatMusic)
- Scrolling a library's list past its end no longer scrolls the rack. ([#1409](https://github.com/DerpcatMusic/KONTRA/pull/1409) by @DerpcatMusic)
- Library panels stay smooth while you hold or drag a control; the editor no longer burns a CPU core doing it. ([#1411](https://github.com/DerpcatMusic/KONTRA/pull/1411) by @DerpcatMusic)

## 0.6.0 — 2026-11-13

- Scrolling lists in library panels stay inside their box and scroll with the wheel or their scrollbar. ([#1408](https://github.com/DerpcatMusic/KONTRA/pull/1408) by @DerpcatMusic)
- Vector icons in library panels stay sharp at every size. ([#1407](https://github.com/DerpcatMusic/KONTRA/pull/1407) by @DerpcatMusic)
- Number boxes on Kontakt 8 panels (Conflux's Settings: key range, pitch bend, velocity, aftertouch) show their real values. ([#1406](https://github.com/DerpcatMusic/KONTRA/pull/1406) by @DerpcatMusic)

## 0.5.0 — 2026-11-13

- Library panels look sharp at every size; UVI art uses the library's high-resolution pictures. ([#1404](https://github.com/DerpcatMusic/KONTRA/pull/1404) by @DerpcatMusic)
- See what an instrument is loading, how far it is and how much sample memory it takes, as it loads. ([#1405](https://github.com/DerpcatMusic/KONTRA/pull/1405) by @DerpcatMusic)
- test(oracle): drive every panel control, rank breaks by mechanism ([#1374](https://github.com/DerpcatMusic/KONTRA/pull/1374) by @DerpcatMusic)

## 0.4.1 — 2026-11-13

- Conflux's shaper menus now change the wavetable's shape. ([#1402](https://github.com/DerpcatMusic/KONTRA/pull/1402) by @DerpcatMusic)
- Short notes on Kontakt instruments release the way Kontakt releases them. ([#1403](https://github.com/DerpcatMusic/KONTRA/pull/1403) by @DerpcatMusic)
- Attack curves start slowly or quickly the same way as in Kontakt again. ([#1401](https://github.com/DerpcatMusic/KONTRA/pull/1401) by @DerpcatMusic)

## 0.4.0 — 2026-11-13

- Kontakt instruments that vary pan, pitch or level at random per note, or let one modulator drive another (Conflux and others), now play those movements. ([#1395](https://github.com/DerpcatMusic/KONTRA/pull/1395) by @DerpcatMusic)
- Short, fast notes on instruments with a slow attack play at full level, as in Kontakt. ([#1397](https://github.com/DerpcatMusic/KONTRA/pull/1397) by @DerpcatMusic)
- Recalling a Kontakt snapshot into a playing instrument now sounds the same as opening it (Conflux's presets no longer keep the previous patch's filters). ([#1393](https://github.com/DerpcatMusic/KONTRA/pull/1393) by @DerpcatMusic)
- Library LFOs whose panel switches between a tempo-synced and a free rate now follow that switch. ([#1392](https://github.com/DerpcatMusic/KONTRA/pull/1392) by @DerpcatMusic)
- Solid G-EQ boosts and cuts now match Kontakt's level, about 1 dB less than before at full boost. ([#1386](https://github.com/DerpcatMusic/KONTRA/pull/1386) by @DerpcatMusic)
- Compressor and transient knobs on library panels now change the sound, not only the level. ([#1382](https://github.com/DerpcatMusic/KONTRA/pull/1382) by @DerpcatMusic)
- Equalizer knobs on library panels (for example Una Corda's Bass, Mid and Air) and stereo width knobs now change the sound. ([#1381](https://github.com/DerpcatMusic/KONTRA/pull/1381) by @DerpcatMusic)
- Short notes in Kontakt libraries no longer play a soft extra attack before the real one (Areia Spiccato Fast and others that use a curved attack). ([#1373](https://github.com/DerpcatMusic/KONTRA/pull/1373) by @DerpcatMusic)
- Scripts' fade_in and fade_out now honour Kontakt 8's fade curves (equal power, S-curve, exponential, logarithmic). ([#1369](https://github.com/DerpcatMusic/KONTRA/pull/1369) by @DerpcatMusic)
- The algorithmic reverb uses about a third less CPU on dense string patches, with identical sound. ([#1365](https://github.com/DerpcatMusic/KONTRA/pull/1365) by @DerpcatMusic)
- Starting notes and script UI updates no longer allocate memory on the audio thread, removing a source of dropouts under load. ([#1362](https://github.com/DerpcatMusic/KONTRA/pull/1362) by @DerpcatMusic)
- Deleting the preset a part plays now shows the part's instrument name, marked changed, instead of the deleted preset's name. ([#1359](https://github.com/DerpcatMusic/KONTRA/pull/1359) by @DerpcatMusic)
- Flair (Kontakt's comb flanger) now sounds when an instrument's script loads it: Morphology Evolved, Conflux and Shreddage can switch its chords and modes and sweep it as Kontakt does. ([#1352](https://github.com/DerpcatMusic/KONTRA/pull/1352) by @DerpcatMusic)
- Dolce's reverb and ANALOG's echo cost less CPU while playing; the sound is unchanged. ([#1344](https://github.com/DerpcatMusic/KONTRA/pull/1344) by @DerpcatMusic)
- Conflux and other Kontakt 8 native_ui pages show their interface again. ([#1342](https://github.com/DerpcatMusic/KONTRA/pull/1342) by @DerpcatMusic)
- none (internal). ([#1343](https://github.com/DerpcatMusic/KONTRA/pull/1343) by @DerpcatMusic)
- Scripts can move zones to other groups and key ranges (`set_zone_par`), and a knob's declared range reads back: Conflux's wavetable selector now changes the sound. ([#1335](https://github.com/DerpcatMusic/KONTRA/pull/1335) by @DerpcatMusic)
- Kontakt instruments whose scripts divide by zero now set the same values as in Kontakt (Dolce's release samples start where Kontakt starts them; the tail no longer runs 2–5 dB quiet). ([#1333](https://github.com/DerpcatMusic/KONTRA/pull/1333) by @DerpcatMusic)
- UVI instruments: chords played within a millisecond keep every note on scripted legato instruments (VWinds). ([#1331](https://github.com/DerpcatMusic/KONTRA/pull/1331) by @DerpcatMusic)
- Skreamer, Saturation, Distortion and Lo-Fi now play in instrument and bus effect racks too (Una Corda's Vintage page). ([#1329](https://github.com/DerpcatMusic/KONTRA/pull/1329) by @DerpcatMusic)
- Legato scripts that release chords play their release samples like Kontakt (louder, fuller chord tails), and very short script waits no longer slow script timing down. ([#1324](https://github.com/DerpcatMusic/KONTRA/pull/1324) by @DerpcatMusic)
- Release tails of Pacific and Dolce strings now fade like Kontakt's instead of ringing on, and fast repeated notes keep their level. ([#1323](https://github.com/DerpcatMusic/KONTRA/pull/1323) by @DerpcatMusic)
- Lua scripts in UVI programs no longer stall the audio thread while another script or instance loads, and Augmented Orchestra's scripts no longer fall back to the system allocator during playback. ([#1318](https://github.com/DerpcatMusic/KONTRA/pull/1318) by @DerpcatMusic)
- Notes no longer go missing when a script plays more notes in one go than the instrument's note table holds. ([#1305](https://github.com/DerpcatMusic/KONTRA/pull/1305) by @DerpcatMusic)
- Una Corda's sustain pedal holds notes again; script slots' conditions follow the KSP manual. ([#1303](https://github.com/DerpcatMusic/KONTRA/pull/1303) by @DerpcatMusic)
- none (internal refactor). ([#1269](https://github.com/DerpcatMusic/KONTRA/pull/1269) by @DerpcatMusic)
- none (internal). ([#1264](https://github.com/DerpcatMusic/KONTRA/pull/1264) by @DerpcatMusic)
- Scripted stutter and legato crossfades that fade notes out and back in now play; stolen and choked notes fade out in a straight 10 ms line. ([#1229](https://github.com/DerpcatMusic/KONTRA/pull/1229) by @DerpcatMusic)
- Libraries whose scripts play their own release samples, such as Afflatus Brass, now fade release samples with the script's release time instead of letting them ring at full level. ([#1253](https://github.com/DerpcatMusic/KONTRA/pull/1253) by @DerpcatMusic)
- none (internal). ([#1259](https://github.com/DerpcatMusic/KONTRA/pull/1259) by @DerpcatMusic)
- Trumpets and other libraries that play release samples from their scripts no longer start each release sample several times; note onsets are on time again. ([#1243](https://github.com/DerpcatMusic/KONTRA/pull/1243) by @DerpcatMusic)
- Curved modulation crossfades follow the saved shape more closely. ([#1228](https://github.com/DerpcatMusic/KONTRA/pull/1228) by @DerpcatMusic)
- Pacific's short and repeated notes play their release samples at the right level, and Shreddage no longer loses notes. ([#1210](https://github.com/DerpcatMusic/KONTRA/pull/1210) by @DerpcatMusic)
- Sampled reverbs retain their intended level when their response uses a different sample rate. ([#1199](https://github.com/DerpcatMusic/KONTRA/pull/1199) by @DerpcatMusic)
- Stereo sampled reverbs now keep the intended level when their channels have different strengths. ([#1197](https://github.com/DerpcatMusic/KONTRA/pull/1197) by @DerpcatMusic)
- Legacy Chorus now produces its delayed, animated sound. ([#1191](https://github.com/DerpcatMusic/KONTRA/pull/1191) by @DerpcatMusic)
- Conflux's panel lays out its Settings and Edit pages and its macro names properly, and switching pages no longer marks the preset changed. ([#1394](https://github.com/DerpcatMusic/KONTRA/pull/1394) by @DerpcatMusic)
- Settings → Kontakt snapshots lets you choose the folder your Kontakt user snapshots are in, and says when none is set. ([#1372](https://github.com/DerpcatMusic/KONTRA/pull/1372) by @DerpcatMusic)
- Double-clicking a snapshot or your own preset in the browser now plays it in the focused part, as Kontakt does; instruments still open in a new part. ([#1371](https://github.com/DerpcatMusic/KONTRA/pull/1371) by @DerpcatMusic)
- The wheel over an open menu or dialog scrolls it and no longer turns the instrument's controls underneath; long preset lists scroll and follow the arrow keys. ([#1363](https://github.com/DerpcatMusic/KONTRA/pull/1363) by @DerpcatMusic)
- Kontakt's own user snapshots appear under "User Content" in the browser. ([#1357](https://github.com/DerpcatMusic/KONTRA/pull/1357) by @DerpcatMusic)
- Conflux's interface responds: its tabs switch pages, its knobs and the Mod strip move their controls, and its knob pointers turn. ([#1349](https://github.com/DerpcatMusic/KONTRA/pull/1349) by @DerpcatMusic)
- Conflux and other Kontakt 8 libraries with a native_ui page now show their own interface. ([#1336](https://github.com/DerpcatMusic/KONTRA/pull/1336) by @DerpcatMusic)
- UVI instrument menus that change their items (preset and layer lists) update in the editor without reloading the instrument. ([#1330](https://github.com/DerpcatMusic/KONTRA/pull/1330) by @DerpcatMusic)
- Augmented Orchestra shows its own face (layer art, crossfaders, single tab captions); UVI level meters animate; Kontakt waveform displays and status messages show. ([#1321](https://github.com/DerpcatMusic/KONTRA/pull/1321) by @DerpcatMusic)
- Kontakt library headings and controls more closely match their original appearance. ([#1271](https://github.com/DerpcatMusic/KONTRA/pull/1271) by @DerpcatMusic)
- Kontakt library controls have clearer text and more faithful stock artwork. ([#1267](https://github.com/DerpcatMusic/KONTRA/pull/1267) by @DerpcatMusic)
- Level meters fall smoothly and hold their peak like Kontakt's; holding a value field's arrow keeps stepping. ([#1261](https://github.com/DerpcatMusic/KONTRA/pull/1261) by @DerpcatMusic)
- Value edits show Kontakt's step arrows on hover when a script enables them; level meters use Kontakt's scale and show their own channel and instrument bus; text fields show the text a script writes. ([#1256](https://github.com/DerpcatMusic/KONTRA/pull/1256) by @DerpcatMusic)
- Centered Kontakt labels better match the installed library interface. ([#1257](https://github.com/DerpcatMusic/KONTRA/pull/1257) by @DerpcatMusic)
- Kontakt value fields use the installed stock artwork when available. ([#1254](https://github.com/DerpcatMusic/KONTRA/pull/1254) by @DerpcatMusic)
- Library pictures stay clearer when enlarged. ([#1250](https://github.com/DerpcatMusic/KONTRA/pull/1250) by @DerpcatMusic)
- none (internal crate split). ([#1247](https://github.com/DerpcatMusic/KONTRA/pull/1247) by @DerpcatMusic)
- Kontakt articulation labels display tabbed text cleanly. ([#1245](https://github.com/DerpcatMusic/KONTRA/pull/1245) by @DerpcatMusic)
- Libraries with built-in arpeggiators or harmonizers now show the notes they play on the keyboard. ([#1240](https://github.com/DerpcatMusic/KONTRA/pull/1240) by @DerpcatMusic)
- Hovering a keyswitch on the keyboard shows the name the library gives it. ([#1236](https://github.com/DerpcatMusic/KONTRA/pull/1236) by @DerpcatMusic)
- Lit stock buttons and their text use the installed artwork when available. ([#1234](https://github.com/DerpcatMusic/KONTRA/pull/1234) by @DerpcatMusic)
- Library knobs, sliders and number boxes now drag at Kontakt's speed, tables can be drawn on, a double-click on a number box lets you type a value, and text fields take typing. ([#1226](https://github.com/DerpcatMusic/KONTRA/pull/1226) by @DerpcatMusic)
- Stock knobs look sharper and their layers line up at high zoom. ([#1231](https://github.com/DerpcatMusic/KONTRA/pull/1231) by @DerpcatMusic)
- Kontakt stock value fields use their installed bitmap font when available. ([#1227](https://github.com/DerpcatMusic/KONTRA/pull/1227) by @DerpcatMusic)
- KONTRA automatically finds installed Kontakt knob artwork and positions its highlight correctly. ([#1220](https://github.com/DerpcatMusic/KONTRA/pull/1220) by @DerpcatMusic)
- Stock knobs can use artwork from your installed Kontakt when configured. ([#1215](https://github.com/DerpcatMusic/KONTRA/pull/1215) by @DerpcatMusic)
- The keyboard shows the key colours a Kontakt instrument sets for its keyswitches and playable range. ([#1212](https://github.com/DerpcatMusic/KONTRA/pull/1212) by @DerpcatMusic)
- Kontakt instrument controls that react to Shift-, Alt- or Ctrl-clicks now see those keys. ([#1207](https://github.com/DerpcatMusic/KONTRA/pull/1207) by @DerpcatMusic)
- Library pictures in loose resource folders load when their names differ only in letter case. ([#1209](https://github.com/DerpcatMusic/KONTRA/pull/1209) by @DerpcatMusic)
- Library buttons show their held artwork and script faces use a consistent drawing plan. ([#1208](https://github.com/DerpcatMusic/KONTRA/pull/1208) by @DerpcatMusic)
- Keyswitch names and other multi-line labels now appear on separate lines. ([#1194](https://github.com/DerpcatMusic/KONTRA/pull/1194) by @DerpcatMusic)
- Hovering a control on a Kontakt instrument's panel shows the instrument's own help text. ([#1193](https://github.com/DerpcatMusic/KONTRA/pull/1193) by @DerpcatMusic)
- Script switches in Kontakt instruments now react when you press the mouse, as in Kontakt. ([#1190](https://github.com/DerpcatMusic/KONTRA/pull/1190) by @DerpcatMusic)
- Wavetable instruments (Conflux) now respond to their modulation of wavetable position and the two forms, per voice, and scripts can move those controls live. ([#1366](https://github.com/DerpcatMusic/KONTRA/pull/1366) by @DerpcatMusic)
- Kontakt instruments' CC 7 volume now follows Kontakt's exact curve for each CC 7 range setting. ([#1364](https://github.com/DerpcatMusic/KONTRA/pull/1364) by @DerpcatMusic)
- Phasis now runs Kontakt's real structure (feedback loop, rounded LFO, level law, Ultra), and its sweep matches Kontakt through a steady tone. ([#1360](https://github.com/DerpcatMusic/KONTRA/pull/1360) by @DerpcatMusic)
- Choral now runs Kontakt's real structure: seven voices, Scatter, the per-voice filters and the second LFO. Its chorus sweep matches Kontakt's sample by sample. ([#1358](https://github.com/DerpcatMusic/KONTRA/pull/1358) by @DerpcatMusic)
- Kontakt user snapshots (User Content) now show in the browser and preset picker with their instruments, read only. ([#1351](https://github.com/DerpcatMusic/KONTRA/pull/1351) by @DerpcatMusic)
- Kontakt snapshots now recall their effects (insert/send/bus/main racks and group effects), without a glitch while notes play. ([#1348](https://github.com/DerpcatMusic/KONTRA/pull/1348) by @DerpcatMusic)
- Kontakt's Tape Saturator now plays, built stage by stage from Kontakt's own processing, with gain, warmth and roll-off responding to instrument scripts. ([#1346](https://github.com/DerpcatMusic/KONTRA/pull/1346) by @DerpcatMusic)
- Choral (Kontakt's chorus) now sounds when an instrument's script loads it: Morphology Evolved, Conflux and Shreddage's effect pages switch its mode and move its voices, width, depth, rate, feedback and mix as Kontakt does. ([#1345](https://github.com/DerpcatMusic/KONTRA/pull/1345) by @DerpcatMusic)
- Phasis (Kontakt's notch phaser) now sounds when an instrument's script loads it: Morphology Evolved, Conflux and Shreddage's effect pages move its notches, centre, spread, rate and mix as Kontakt does. ([#1340](https://github.com/DerpcatMusic/KONTRA/pull/1340) by @DerpcatMusic)
- A key-position (or velocity, or controller) route into a modulation envelope's attack now shapes that envelope per note, as in Kontakt. ([#1339](https://github.com/DerpcatMusic/KONTRA/pull/1339) by @DerpcatMusic)
- Una Corda's Skreamer knobs now move the sound, its presets without a filter load, and UVI programs that rewrite thousands of modulation amounts in one knob move (W Strings Harmonic's pitch-bend range) do it in half the time, without allocating. ([#1338](https://github.com/DerpcatMusic/KONTRA/pull/1338) by @DerpcatMusic)
- none (internal). ([#1337](https://github.com/DerpcatMusic/KONTRA/pull/1337) by @DerpcatMusic)
- Save your own presets from the part header (Save, Save as, Rename, Delete); they appear in the library's User folder and reload with your project. ([#1328](https://github.com/DerpcatMusic/KONTRA/pull/1328) by @DerpcatMusic)
- Fixes an audio dropout when VWinds programs load their default preset; library data files with tabs or accented characters now load. ([#1332](https://github.com/DerpcatMusic/KONTRA/pull/1332) by @DerpcatMusic)
- Script-driven Solid Bus Comp and Solid G-EQ knobs combine correctly in any order. The G-EQ bell switches and gain readouts work. Instruments restore their saved state exactly as Kontakt does on load and on project reload. ([#1327](https://github.com/DerpcatMusic/KONTRA/pull/1327) by @DerpcatMusic)
- The part header follows an instrument's own preset browser (ANALOG STRINGS' arrows name the snapshot in the header), and marks a preset with `*` once you change it; a saved project keeps the mark. ([#1326](https://github.com/DerpcatMusic/KONTRA/pull/1326) by @DerpcatMusic)
- UVI libraries' own preset menus (VWinds, Augmented Orchestra's arpeggiator) now load their presets, and the part header always shows which preset is playing. ([#1320](https://github.com/DerpcatMusic/KONTRA/pull/1320) by @DerpcatMusic)
- Una Corda's compressor page now moves the compressor; scripts that address an effect slot the wrong way no longer count as errors. ([#1322](https://github.com/DerpcatMusic/KONTRA/pull/1322) by @DerpcatMusic)
- Library scripts now find zones by name, read zone settings and slot effect types, and set LFO phase and retrigger. ([#1310](https://github.com/DerpcatMusic/KONTRA/pull/1310) by @DerpcatMusic)
- Libraries with a nested product, picture fields that run together, and scripts that call `hide_inst_icon` or read `%NOTE_DURATION` now load and draw correctly. ([#1307](https://github.com/DerpcatMusic/KONTRA/pull/1307) by @DerpcatMusic)
- Big chords on a full voice limit no longer click, and more library scripts read and set their modulation depths. ([#1306](https://github.com/DerpcatMusic/KONTRA/pull/1306) by @DerpcatMusic)
- Kontakt scripts can load a Solid Bus Comp into an effect slot. ([#1304](https://github.com/DerpcatMusic/KONTRA/pull/1304) by @DerpcatMusic)
- Library scripts that react to polyphonic aftertouch or refresh their panel after a change now work, and scripts that share many values across slots no longer risk audio dropouts. ([#1302](https://github.com/DerpcatMusic/KONTRA/pull/1302) by @DerpcatMusic)
- tests and tools no longer leave saved preset files that change what instruments load; only the plugin saves. ([#1270](https://github.com/DerpcatMusic/KONTRA/pull/1270) by @DerpcatMusic)
- scripts that open a file dialog or save to their Data folder get an answer instead of waiting forever, and an array file larger than its array no longer loads. ([#1268](https://github.com/DerpcatMusic/KONTRA/pull/1268) by @DerpcatMusic)
- Library scripts that ask about effects an instrument doesn't have now get Kontakt's answer, so their panels and logic behave as in Kontakt. ([#1224](https://github.com/DerpcatMusic/KONTRA/pull/1224) by @DerpcatMusic)
- switching snapshots or instruments fades out instead of clicking, a preset save that fails is reported to the instrument's script, and array files a script names are read only up to 32 MiB. ([#1262](https://github.com/DerpcatMusic/KONTRA/pull/1262) by @DerpcatMusic)
- ANALOG STRINGS loads its rhythm presets and its preset browser, CHORUS saves its presets (to KONTRA's own data folder, never into the library), and scripts that re-read saved values after a snapshot switch get the snapshot's values. ([#1255](https://github.com/DerpcatMusic/KONTRA/pull/1255) by @DerpcatMusic)
- Libraries that look for optional user data files at load (such as Areia) now get Kontakt's "file not found" answer instead of no answer. ([#1242](https://github.com/DerpcatMusic/KONTRA/pull/1242) by @DerpcatMusic)
- Instruments can find factory data when a compatible installation is present. ([#1230](https://github.com/DerpcatMusic/KONTRA/pull/1230) by @DerpcatMusic)
- More Kontakt scripts can locate their library folder. ([#1223](https://github.com/DerpcatMusic/KONTRA/pull/1223) by @DerpcatMusic)
- Kontakt scripts can now find the folder containing their instrument. ([#1218](https://github.com/DerpcatMusic/KONTRA/pull/1218) by @DerpcatMusic)
- More Kontakt instruments can load their resource-backed text arrays. ([#1214](https://github.com/DerpcatMusic/KONTRA/pull/1214) by @DerpcatMusic)
- VWinds controls now load in programs with large instrument trees. ([#1213](https://github.com/DerpcatMusic/KONTRA/pull/1213) by @DerpcatMusic)
- Knobs, sliders and number boxes in library scripts start at their lowest setting, as in Kontakt. ([#1202](https://github.com/DerpcatMusic/KONTRA/pull/1202) by @DerpcatMusic)
- Streaming sampled instruments uses about a tenth less CPU, with identical sound and no extra memory. ([#1391](https://github.com/DerpcatMusic/KONTRA/pull/1391) by @DerpcatMusic)
- The Choral chorus uses about 40 % less CPU, and moving its Feedback and Scatter knobs no longer steps. ([#1387](https://github.com/DerpcatMusic/KONTRA/pull/1387) by @DerpcatMusic)
- The Phasis phaser uses about a third of the CPU it did, with no audible change. ([#1385](https://github.com/DerpcatMusic/KONTRA/pull/1385) by @DerpcatMusic)
- The algorithmic reverb uses a little less CPU, with identical sound. ([#1383](https://github.com/DerpcatMusic/KONTRA/pull/1383) by @DerpcatMusic)
- Moving a modulation wheel or a script-driven modulation on a sounding chord costs much less CPU. ([#1334](https://github.com/DerpcatMusic/KONTRA/pull/1334) by @DerpcatMusic)
- Script-heavy instruments (Areia, Dolce, ANALOG STRINGS) spend about half as much CPU running their scripts, so chords and control moves cause far smaller CPU spikes, and Kontakt instruments with saved script values load faster. ([#1325](https://github.com/DerpcatMusic/KONTRA/pull/1325) by @DerpcatMusic)
- Libraries with large script memories (Audio Imperia Areia, Chorus, Dolce) no longer spike the CPU on every tick, project saves are much faster, and the header shows the slowest recent block as Peak. ([#1319](https://github.com/DerpcatMusic/KONTRA/pull/1319) by @DerpcatMusic)
- Instruments with reverbs, convolution or delays use much less CPU when nothing is playing, and Dolce-style legato scripts no longer cause CPU spikes on chords. ([#1317](https://github.com/DerpcatMusic/KONTRA/pull/1317) by @DerpcatMusic)
- Moving a control on a large instrument (Areia, Chorus) no longer costs several CPU cores, and a closed editor costs nothing. ([#1315](https://github.com/DerpcatMusic/KONTRA/pull/1315) by @DerpcatMusic)
- Switching between snapshots of a loaded Kontakt instrument is now near-instant and no longer reloads the instrument. ([#1233](https://github.com/DerpcatMusic/KONTRA/pull/1233) by @DerpcatMusic)
- Releases now come every few changes with a full changelog, numbered 0.4.0 onward. ([#1400](https://github.com/DerpcatMusic/KONTRA/pull/1400) by @DerpcatMusic)
- Send-level knobs on library panels (for example a reverb amount) now change the sound. ([#1384](https://github.com/DerpcatMusic/KONTRA/pull/1384) by @DerpcatMusic)
- Conflux and other Kontakt libraries no longer offer multis as presets that fail to load, and a snapshot opened on its own keeps the instrument's own settings (Conflux's effects stay on). ([#1389](https://github.com/DerpcatMusic/KONTRA/pull/1389) by @DerpcatMusic)
- Install KONTRA on Intel or Apple Silicon Macs with a signed universal installer, and use the included install scripts on Windows and Linux. ([#1239](https://github.com/DerpcatMusic/KONTRA/pull/1239) by @DerpcatMusic)
- Downloads now always give you the newest build, updated with every change. ([#1221](https://github.com/DerpcatMusic/KONTRA/pull/1221) by @DerpcatMusic)
- feat(inspect): show instrument load stage timings ([#1396](https://github.com/DerpcatMusic/KONTRA/pull/1396) by @DerpcatMusic)
- build: restore the Windows graphics dependency versions in the lockfile ([#1398](https://github.com/DerpcatMusic/KONTRA/pull/1398) by @DerpcatMusic)
- ui: CPU snapshots render through morf-headless ([#1390](https://github.com/DerpcatMusic/KONTRA/pull/1390) by @DerpcatMusic)
- deps: lock latest MORF and moose main ([#1388](https://github.com/DerpcatMusic/KONTRA/pull/1388) by @DerpcatMusic)
- docs: a Progress page with measured numbers, plain issue forms, README ([#1375](https://github.com/DerpcatMusic/KONTRA/pull/1375) by @DerpcatMusic)
- chore(tools): count heap allocations inside the audio callback ([#1368](https://github.com/DerpcatMusic/KONTRA/pull/1368) by @DerpcatMusic)
- ci: readable versions, a daily release with history, credited notes ([#1370](https://github.com/DerpcatMusic/KONTRA/pull/1370) by @DerpcatMusic)
- oracle: scoreboard uses this worktree's build, onset against the first note's own peak, per-library score cache ([#1367](https://github.com/DerpcatMusic/KONTRA/pull/1367) by @DerpcatMusic)
- oracle: scoreboard total names its binary, build time and spread root (78 vs 80 was --spread) ([#1361](https://github.com/DerpcatMusic/KONTRA/pull/1361) by @DerpcatMusic)
- oracle: repeats spread moves note-ons within Kontakt's 0-3 ms MIDI spread (Pacific/Una Corda build-up is phase, not a voice rule) ([#1354](https://github.com/DerpcatMusic/KONTRA/pull/1354) by @DerpcatMusic)
- Kontakt loads are deterministic: resource archive members in the file's own order ([#1353](https://github.com/DerpcatMusic/KONTRA/pull/1353) by @DerpcatMusic)
- tools(perf): instructions and cycles per block over one playtest segment ([#1355](https://github.com/DerpcatMusic/KONTRA/pull/1355) by @DerpcatMusic)
- Flair: the 4 Hz LFO pole confirmed by a steady-sine Kontakt render; stimrender sine_steady ([#1356](https://github.com/DerpcatMusic/KONTRA/pull/1356) by @DerpcatMusic)
- ci: no size-count conflicts between PRs; site build only for site changes ([#1350](https://github.com/DerpcatMusic/KONTRA/pull/1350) by @DerpcatMusic)
- Scoreboard: key-up fits at the bound are unfitted; fast repeats scored against v3's own key-up jitter ([#1347](https://github.com/DerpcatMusic/KONTRA/pull/1347) by @DerpcatMusic)
- ci: retire the framework source gate (red since #1316) ([#1341](https://github.com/DerpcatMusic/KONTRA/pull/1341) by @DerpcatMusic)
- Track MORF and moose main instead of pinned revs ([#1316](https://github.com/DerpcatMusic/KONTRA/pull/1316) by @DerpcatMusic)
- Migrate KONTRA to the shared MORF and Moose stack ([#1298](https://github.com/DerpcatMusic/KONTRA/pull/1298) by @DerpcatMusic)
- Laws: the 7 laws with no Kontakt8.exe address read as measured only ([#1265](https://github.com/DerpcatMusic/KONTRA/pull/1265) by @DerpcatMusic)
- Laws: exact inverses replace hand-written unit conversions ([#1263](https://github.com/DerpcatMusic/KONTRA/pull/1263) by @DerpcatMusic)
- Laws: finish the migration, one name per law, binary-verified addresses, kontra-inspect law ([#1258](https://github.com/DerpcatMusic/KONTRA/pull/1258) by @DerpcatMusic)
- Curves are data: every parameter law goes through the Law evaluator ([#1252](https://github.com/DerpcatMusic/KONTRA/pull/1252) by @DerpcatMusic)
- Name Kontakt pitch-index parameter laws ([#1248](https://github.com/DerpcatMusic/KONTRA/pull/1248) by @DerpcatMusic)
- Name Kontakt exponential parameter laws ([#1246](https://github.com/DerpcatMusic/KONTRA/pull/1246) by @DerpcatMusic)
- Name Kontakt integer-power parameter laws ([#1244](https://github.com/DerpcatMusic/KONTRA/pull/1244) by @DerpcatMusic)
- Name UVI key mapping laws ([#1241](https://github.com/DerpcatMusic/KONTRA/pull/1241) by @DerpcatMusic)
- Express UVI fades as a shared sine law ([#1238](https://github.com/DerpcatMusic/KONTRA/pull/1238) by @DerpcatMusic)
- Engine split: the script control store moves into kontra-script-ui (pure move) ([#1237](https://github.com/DerpcatMusic/KONTRA/pull/1237) by @DerpcatMusic)
- ci: CodeRabbit's vendor-name rule matches README rule 2 ([#1235](https://github.com/DerpcatMusic/KONTRA/pull/1235) by @DerpcatMusic)
- Voice lifecycle 2: every early end fades through one function, over Kontakt's steal time ([#1219](https://github.com/DerpcatMusic/KONTRA/pull/1219) by @DerpcatMusic)
- Name the normalized bipolar control law ([#1225](https://github.com/DerpcatMusic/KONTRA/pull/1225) by @DerpcatMusic)
- ci: a running release finishes; only the newest waiting main runs next ([#1222](https://github.com/DerpcatMusic/KONTRA/pull/1222) by @DerpcatMusic)
- ci: CodeRabbit reviews PRs into main and pushes for the stronger design ([#1217](https://github.com/DerpcatMusic/KONTRA/pull/1217) by @DerpcatMusic)
- fix: a library scan that finds nothing new draws no frame (idle-tick flake) ([#1216](https://github.com/DerpcatMusic/KONTRA/pull/1216) by @DerpcatMusic)
- Centralize Kontakt modulation law entries ([#1211](https://github.com/DerpcatMusic/KONTRA/pull/1211) by @DerpcatMusic)
- Link internal changes in nightly notes ([#1206](https://github.com/DerpcatMusic/KONTRA/pull/1206) by @DerpcatMusic)
- Remove the retired v2 workspace ([#1205](https://github.com/DerpcatMusic/KONTRA/pull/1205) by @DerpcatMusic)
- docs: group corpus gaps by feature ([#1204](https://github.com/DerpcatMusic/KONTRA/pull/1204) by @DerpcatMusic)
- docs: rank corpus load gaps by affected libraries ([#1203](https://github.com/DerpcatMusic/KONTRA/pull/1203) by @DerpcatMusic)
- Use v3 evidence for website compatibility ([#1200](https://github.com/DerpcatMusic/KONTRA/pull/1200) by @DerpcatMusic)
- ci: release archives run on Python 3.13 ([#1201](https://github.com/DerpcatMusic/KONTRA/pull/1201) by @DerpcatMusic)
- Remove the v2 DSP benchmark crate ([#1198](https://github.com/DerpcatMusic/KONTRA/pull/1198) by @DerpcatMusic)
- Retire the v2 playback probe ([#1196](https://github.com/DerpcatMusic/KONTRA/pull/1196) by @DerpcatMusic)
- Remove obsolete v2 analysis tools ([#1195](https://github.com/DerpcatMusic/KONTRA/pull/1195) by @DerpcatMusic)
- Retire legacy v2 CI workflows ([#1192](https://github.com/DerpcatMusic/KONTRA/pull/1192) by @DerpcatMusic)
