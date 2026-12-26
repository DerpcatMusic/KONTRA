# KONTRA

<p align="center">
  <a href="https://derpcatmusic.github.io/KONTRA/"><img src=".github/kontra-hero.webp" alt="KONTRA with two instruments loaded" width="100%"></a>
</p>

**One free, open-source sampler for the libraries you paid for.**

KONTRA is a plugin that plays Kontakt and UVI / Falcon sample libraries, aiming to sound and behave like the originals and then to do more.

[Website](https://derpcatmusic.github.io/KONTRA/) · [Progress and roadmap](https://derpcatmusic.github.io/KONTRA/progress.html) · [Releases](https://github.com/DerpcatMusic/KONTRA/releases)

## Downloads

[![Download for Windows x64](https://img.shields.io/badge/Download-Windows%20x64-0078D4?style=for-the-badge)](https://github.com/DerpcatMusic/KONTRA/releases/latest/download/KONTRA-windows-x86_64.zip)
[![Download for macOS, universal](https://img.shields.io/badge/Download-macOS%20Universal-222222?style=for-the-badge&logo=apple&logoColor=white)](https://github.com/DerpcatMusic/KONTRA/releases/latest/download/KONTRA-macos-universal.pkg)
[![Download for Linux x64](https://img.shields.io/badge/Download-Linux%20x64-E8A317?style=for-the-badge&logo=linux&logoColor=white)](https://github.com/DerpcatMusic/KONTRA/releases/latest/download/KONTRA-linux-x86_64.zip)

A new release most days · CLAP, VST3 and Standalone · [All releases and what changed in each](https://github.com/DerpcatMusic/KONTRA/releases)

<!-- derpcat-support -->
<p align="center">
  <a href="https://www.patreon.com/checkout/derpcatmusic?rid=9896858">
    <img src=".github/support-derpcat.svg" alt="Donate on Patreon" width="480">
  </a>
</p>
<!-- /derpcat-support -->

**Alpha software.** It loads and plays many Kontakt and UVI libraries, some of them closely, none of them perfectly yet. Expect wrong sounds, dead controls and changes between releases; it is not yet a replacement for Kontakt or Falcon.

## Where it stands

**[Progress](https://derpcatmusic.github.io/KONTRA/progress.html)** shows it with numbers: for each test library, how many of the same notes, chords and phrases sound the same in KONTRA as in Kontakt, and what differs in the ones that do not. The same page lists the open problems and the latest releases.

| | Today |
| :--- | :--- |
| Kontakt libraries | Load and play; sound is measured against Kontakt per library on the Progress page |
| Instrument panels and scripts | Each library's own interface is drawn and scripted; not every control works yet |
| Effects | Many Kontakt effects are modelled; some are still passed through unprocessed |
| UVI / Falcon libraries | Sample playback, scripts and interfaces work in part; sound is not yet measured |
| Plugin & app | CLAP and VST3 everywhere, Audio Unit on macOS, standalone app on Windows and Linux |

Feature by feature: [progress](https://derpcatmusic.github.io/KONTRA/progress.html#features).

## Running standalone

The release archives include a standalone executable alongside the CLAP and VST3 bundles (`./KONTRA --help` on Linux, `.\KONTRA.exe --help` on Windows) to list audio/MIDI device and buffer flags.

From source:

```sh
cargo run -p kontra-plugin --features standalone --bin kontra-standalone
```

## Something is wrong?

[Open an issue](https://github.com/DerpcatMusic/KONTRA/issues/new/choose) with the library, what you did and what you heard or saw. Questions and ideas go in [Discussions](https://github.com/DerpcatMusic/KONTRA/discussions).

## More from the maker

KONTRA is made by [Derpcat](https://github.com/DerpcatMusic), who also makes the plugins at [Matari Audio](https://matari-audio.com). [RELAY](https://matari-audio.com/relay) and [KORREKT](https://matari-audio.com/korrekt) are free, and buying [BUFFR](https://matari-audio.com/buffr) or [KORRELATE](https://matari-audio.com/korrelate) supports this work too.

## How it is built

One engine plays everything; each format is translated into the same description of an instrument. [docs/ENGINE.md](docs/ENGINE.md) explains the design and [docs/architecture-v3/VISION.md](docs/architecture-v3/VISION.md) why.

Every change arrives as a pull request whose title says what changed in plain words; a release is cut most days, numbered `0.MINOR.PATCH`, with notes that credit each change to its pull request and author. Details in [CONTRIBUTING.md](CONTRIBUTING.md#pull-requests-commits-and-releases).

[Contribute](CONTRIBUTING.md)

[Apache-2.0](LICENSE). Bring your own legally usable libraries; purchase alone may not authorize third-party playback. Parser redistribution rights remain unresolved. Independent of NI/UVI. [Legal details](docs/LEGAL.md).