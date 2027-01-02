# KONTRA

<p align="center">
  <a href="https://derpcatmusic.github.io/KONTRA/">
    <img src=".github/kontra-hero.webp" alt="KONTRA: the free, open-source sampler for the libraries you paid for, showing Analog Strings and V Winds Flute in one rack" width="1280" height="640">
  </a>
</p>

<p align="center">
  Derived from <a href="https://github.com/Matari-Audio/kontra-core"><strong>KONTRA Core</strong></a>. Plays Kontakt, UVI / Falcon, Ample Sound, and Toontrack libraries alongside native <code>.kontra</code> and open sampler formats in one real-time engine.
</p>

<p align="center">
  <a href="https://derpcatmusic.github.io/KONTRA/">Website</a> ·
  <a href="https://derpcatmusic.github.io/KONTRA/docs.html">Documentation</a> ·
  <a href="https://derpcatmusic.github.io/KONTRA/progress.html">Progress</a> ·
  <a href="https://github.com/DerpcatMusic/KONTRA/releases">Releases</a> ·
  <a href="https://github.com/Matari-Audio/kontra-core">KONTRA Core</a>
</p>

<p align="center">
  <a href="https://github.com/DerpcatMusic/KONTRA/releases/latest/download/KONTRA-windows-x86_64.zip"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/dl-windows-dark.svg"><source media="(prefers-color-scheme: light)" srcset=".github/dl-windows-light.svg"><img src=".github/dl-windows-dark.svg" alt="Download KONTRA for Windows x64" width="248" height="48"></picture></a>&nbsp;&nbsp;<a href="https://github.com/DerpcatMusic/KONTRA/releases/latest/download/KONTRA-macos-universal.pkg"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/dl-macos-dark.svg"><source media="(prefers-color-scheme: light)" srcset=".github/dl-macos-light.svg"><img src=".github/dl-macos-dark.svg" alt="Download KONTRA for macOS Universal" width="248" height="48"></picture></a>&nbsp;&nbsp;<a href="https://github.com/DerpcatMusic/KONTRA/releases/latest/download/KONTRA-linux-x86_64.zip"><picture><source media="(prefers-color-scheme: dark)" srcset=".github/dl-linux-dark.svg"><source media="(prefers-color-scheme: light)" srcset=".github/dl-linux-light.svg"><img src=".github/dl-linux-dark.svg" alt="Download KONTRA for Linux x64" width="248" height="48"></picture></a>
</p>

<p align="center">
  CLAP, VST3, Audio Unit on macOS, and standalone app on Windows, macOS, and Linux. Updated most days.<br>
  <a href="https://derpcatmusic.github.io/KONTRA/docs.html#install">Install guide</a> ·
  <a href="https://github.com/DerpcatMusic/KONTRA/releases">All releases and notes</a>
</p>

<!-- derpcat-support -->
<p align="center">
  <a href="https://www.patreon.com/checkout/derpcatmusic?rid=9896858"><img src=".github/support-derpcat.svg" alt="Donate on Patreon" width="200" height="42"></a>&nbsp;&nbsp;<a href="https://discord.gg/7hpCbGasQa"><img src=".github/join-discord.svg" alt="Join Discord" width="154" height="42"></a>
</p>
<!-- /derpcat-support -->

> **Alpha software.** KONTRA loads and plays many Kontakt, UVI, and open-format libraries, some closely and none perfectly yet. Expect sound differences, unimplemented controls, and changes between releases. Live sound scores and open gaps are tracked on [Progress](https://derpcatmusic.github.io/KONTRA/progress.html).

## Built on KONTRA Core

<p align="center">
  <a href="https://github.com/Matari-Audio/kontra-core">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset=".github/kontra-architecture-dark.svg">
      <source media="(prefers-color-scheme: light)" srcset=".github/kontra-architecture-light.svg">
      <img src=".github/kontra-architecture-dark.svg" alt="Architecture diagram showing KONTRA's third-party compatibility layer (Kontakt, UVI / Falcon, Ample Sound, Toontrack) derived from KONTRA Core's zero-DRM Apache-2.0 base engine, open formats, unified IR, real-time audio engine, modulation and effects, Luau scripting, native UI, and plugin targets" width="900" height="296">
    </picture>
  </a>
</p>

**[KONTRA Core](https://github.com/Matari-Audio/kontra-core)** is the base: a zero-DRM, Apache-2.0 sampler engine with disk streaming, real-time DSP effects, modulation studio, Luau scripting, native GPU UI, and built-in open formats.

**KONTRA** is derived from KONTRA Core and layers third-party format compatibility on top so one engine plays everything. If you only want the zero-DRM open-source base without third-party format adapters, use [KONTRA Core](https://github.com/Matari-Audio/kontra-core).

## Inside the sampler

| Area | What it does |
| :--- | :--- |
| **Multi-part rack and mixer** | Load instruments from different formats side by side in one rack, route parts to dedicated stereo outputs, buses, and sends, and mix on one channel strip. |
| **Original panels and native editor** | Switch any loaded instrument between its original library interface (`Face`), quick performance view (`Play`), and full `Edit` view (mapping grid, sample waveform with zero-crossing loops, bus/group tree, effects racks, scripts). |
| **Modulation studio** | Drag LFOs, envelopes, and MIDI or MPE sources onto parameters across formats with live curves and route depth controls. |
| **Real-time audio engine** | Allocation-free audio thread, background disk streaming, SIMD DSP effects, MIDI 2.0 and MPE voice expression, and 4-port MIDI routing (`A1` to `D16`). |
| **Health and diagnostics** | Reports missing samples, skipped controls, script errors, and a rolling 1-minute CPU view, with one-click Copy Report and Export. |
| **Native `.kontra` instruments** | Build lossless open instruments from tagged recordings, microphone trims, custom vector controls, and MIDI-controlled dynamic blends in Luau ([guide](docs/native-scripting.md)). |

## Supported formats

| Format | Layer | Extensions | Status |
| :--- | :--- | :--- | :--- |
| **Kontakt** | KONTRA | `.nki`, `.nkm`, `.nkb`, `.nkx` | Active. KSP scripts, panels, and modelled effects. [Measured per library](https://derpcatmusic.github.io/KONTRA/progress.html). |
| **UVI / Falcon** | KONTRA | `.ufs`, `.uvip`, `.uvim`, `.m5p` | Active. Sample playback, scripts, and interfaces in progress. |
| **Ample Sound** | KONTRA | `.ascf`, `*_DBConfig.cf` | Active. Guitar and bass playback, mics, and original view. |
| **Toontrack** | KONTRA | SDX, `.s20`, `.sd3p` | Active. Superior Drummer and EZdrummer kits and presets. |
| **Native `.kontra`** | KONTRA Core | `.kontra`, `.kontra.d` | Built-in. Lossless bundles, tagged recordings, and [Luau builders](docs/native-scripting.md). |
| **Open formats** | KONTRA Core | `.sfz`, `.dspreset`, `.sf2`, `.sf3`, `.h2drumkit` | Built-in. SFZ, DecentSampler, SoundFont 2/3, Hydrogen, and raw audio. |

Feature-by-feature breakdown: [Progress and roadmap](https://derpcatmusic.github.io/KONTRA/progress.html#features).

## Install, run, and build

| Platform | Package | Install |
| :--- | :--- | :--- |
| **Windows x64** | `KONTRA-windows-x86_64.zip` | Extract and run `powershell -ExecutionPolicy Bypass -File .\install.ps1` (installs CLAP and VST3 per user; run `.\KONTRA.exe` for standalone). |
| **macOS Universal** | `KONTRA-macos-universal.pkg` | Open the signed and notarized installer (installs CLAP, VST3, Audio Unit, and `/Applications/KONTRA.app`). |
| **Linux x64** | `KONTRA-linux-x86_64.zip` | Extract and run `bash ./install.sh` (installs CLAP to `~/.clap` and VST3 to `~/.vst3`; run `./KONTRA` for standalone; requires glibc 2.35+). |

Pass `--help` to the standalone binary (`./KONTRA --help` or `.\KONTRA.exe --help`) to list audio/MIDI device and buffer flags.

Run standalone from source:

```sh
cargo run -p kontra-plugin --features standalone --bin kontra-standalone
```

Build only the zero-DRM core edition from this tree without third-party format adapters:

```sh
cargo build -p kontra-plugin --no-default-features --features clap,vst3,matari
```

## Report a problem

Reproduce the issue and leave the instrument loaded, then open **Health** and choose **Copy Report** or **Export…**. Review the report before sharing it; it includes system details, instrument names, and asset filenames, and KONTRA never sends it automatically.

[Open an issue](https://github.com/DerpcatMusic/KONTRA/issues/new/choose) with the report, the notes or controls you used, what you expected, and what you heard or saw, even if Health shows no warnings. Questions and ideas go in [Discussions](https://github.com/DerpcatMusic/KONTRA/discussions).

<details>
<summary>Automatic updates and release feed</summary>

Opening the editor checks the [KONTRA release feed](https://derpcatmusic.github.io/KONTRA/updates/latest.json) at most once a day after a successful check. The request contains the product and release channel. Open **Settings → Updates** to check now or **About → Updates** for the latest download.

Plug-in builds with a release verification key can install signed updates automatically. Turn this off in **Settings → Updates** if you prefer to approve installations, then restart your DAW to load a new version. The standalone app and builds without a verification key offer a download.

</details>

<details>
<summary>Workspace layout</summary>

| Path | Layer | Role |
| :--- | :--- | :--- |
| `crates/base/` | KONTRA Core (+ `fastlz` compat) | Parameter laws, proc-macros, sample-accurate time. |
| `crates/model/` | KONTRA Core | Shared instrument IR, events, parameters, host/UI protocol, UI model. |
| `crates/dsp/` | KONTRA Core | SIMD math, delay, drive, dynamics, filter, reverb, spatial, effect registry. |
| `crates/engine/` | KONTRA Core | Polyphonic voice engine, disk streaming, racks, behaviour, VM, trace. |
| `crates/format/` | KONTRA Core + KONTRA | Open formats (`native`, `sfz`, `decentsampler`, `sf2`, `hydrogen`) and compat adapters (`kontakt`, `uvi`, `ample`, `toontrack`). |
| `crates/script/` | KONTRA Core + KONTRA | Real-time-safe Luau runtime (`lua`) and compat KSP runtime (`ksp`). |
| `crates/app/` | KONTRA Core (+ compat hooks) | Host rack, face rendering, library browser, alignment, native GPU UI (`kontra-design`, `ui`). |
| `plugin/` | KONTRA Core + KONTRA | `kontra-plugin` shell for CLAP, VST3, Audio Unit, and standalone. |

</details>

## Contributing and license

Releases follow SemVer (`MAJOR.MINOR.PATCH`) and ship most days; see [CONTRIBUTING.md](CONTRIBUTING.md) and [CHANGELOG.md](CHANGELOG.md).

Licensed under [Apache-2.0](LICENSE) (see [NOTICE](NOTICE) and [THIRD_PARTY.md](THIRD_PARTY.md)). Bring your own legally usable libraries; purchase alone may not authorize third-party playback. Parser redistribution rights remain unresolved; see [docs/LEGAL.md](docs/LEGAL.md).

*Kontakt and Native Instruments are trademarks of Native Instruments GmbH; UVI and Falcon are trademarks of UVI / Univers Sons; Ample Sound and Toontrack / Superior Drummer / EZdrummer are trademarks of their respective owners, as are all other product names, library names, and trademarks. KONTRA is an independent open-source project and is not affiliated with, sponsored by, or endorsed by any of them.*
