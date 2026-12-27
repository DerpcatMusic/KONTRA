---
name: KONTRA Public Website
description: Public home, downloads, documentation and the one generated progress page for the KONTRA player.
colors:
  graphite-background: "#1b1b1b"
  graphite-surface: "#232323"
  graphite-field: "#101010"
  graphite-hover: "#303030"
  text-primary: "#e8e8e8"
  text-muted: "#b1b1b1"
  reading-copy: "#c9c9c9"
  hairline: "#3a3a3a"
  muted-pink-accent: "#e6b6c7"
  donation-hover: "#f5cad7"
  donation-copy: "#3b2a31"
  discord-blue: "#5865f2"
  discord-hover: "#4752c4"
  action-ink: "#171719"
  action-white: "#fff"
  status-tested: "#c7d8c7"
  status-done: "#8aa38a"
  status-partial: "#c9a86a"
  status-unseen: "#6f7c88"
  meter-off: "#2b2b2b"
typography:
  display:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "clamp(38px, 4.4vw, 60px)"
    fontWeight: 400
    lineHeight: 1.2
    letterSpacing: "-0.035em"
  support-heading:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "clamp(30px, 3.2vw, 44px)"
    letterSpacing: "-0.03em"
  meter-headline:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "40px"
    letterSpacing: "-0.03em"
  headline:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "28px"
    letterSpacing: "-0.02em"
  feed-heading:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "22px"
  lede:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "18px"
  intro:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "17px"
  body:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "16px"
    lineHeight: 1.65
  reading:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "15.5px"
  navigation:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "14px"
  metadata:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "13px"
  small:
    fontFamily: "Noto Sans, sans-serif"
    fontSize: "12px"
  code:
    fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace"
    fontSize: "13px"
rounded:
  square: "0px"
spacing:
  phone-gutter: "16px"
  tablet-gutter: "24px"
  desktop-gutter: "40px"
  section: "48px"
  strip: "24px"
components:
  donate:
    backgroundColor: "{colors.muted-pink-accent}"
    textColor: "{colors.action-ink}"
    rounded: "{rounded.square}"
  discord:
    backgroundColor: "{colors.discord-blue}"
    textColor: "{colors.action-white}"
    rounded: "{rounded.square}"
  platform-download:
    backgroundColor: "{colors.graphite-hover}"
    textColor: "{colors.text-primary}"
    rounded: "{rounded.square}"
  platform-download-detected:
    backgroundColor: "{colors.text-primary}"
    textColor: "{colors.action-ink}"
  sampler-strip:
    backgroundColor: "{colors.graphite-surface}"
    rounded: "{rounded.square}"
---

# Design System: KONTRA Public Website

## Overview

**North Star: "A Native Instrument's Public Home."** The site extends the native editor's graphite, Noto Sans and square edges (root [DESIGN.md](../DESIGN.md)). Three pages: Overview, Documentation, Progress. Support (Donate, Discord) is as prominent as the download.

**The Native System Extension Rule.** Graphite, one face, square corners. The real application screenshot supplies the colour.

## Colors

- **Pink** is donation, link hover and focus. Never a status.
- **Discord blue** is the community action, with white text.
- **Status colours** (tested, done, partial, unseen, off) are shared by the sampler meters, the sound scores and the feature board, which the site re-themes from its generated light palette.

## Layout

1240px frame; gutters 40, 24 (≤1000px), 16 (≤640px). Header: wordmark, three page links, Donate and Discord. Footer repeats Donate and Discord with one line of why.

- **Overview:** copy, release line, three platform downloads and the format list on the left (sticky); the uncropped portrait screenshot on the right. Below, two full-colour support tiles side by side (stacked on phones).
- **Documentation:** a 200px contents rail beside a 760px reading column; sections divided by hairlines; troubleshooting and FAQ as native disclosures. Content is written in `docs.html` directly.
- **Progress:** Samplers (rack strips), Sound against Kontakt, Every feature (the parity board), then releases and open issues from GitHub.

## Components

### Sampler rack strip
One strip per sampler inside a hairline-bounded rack. A lit power dot and a live meter for samplers KONTRA reads; an unlit dot and "Next" for the rest. The meter is a segmented level meter: a hard-stop gradient whose stops are the tested/done/partial shares, cut into segments by a mask. Each feature area repeats it small. All values come from the board at build time.

### Support tiles
Solid pink (Patreon) and Discord blue, each with the brand mark, a heading, one honest sentence and an underlined call. Copy states only what is true: free, no paid version, donations fund the work, Discord is where problems get reported.

### Platform downloads
Square bordered rows; the detected desktop platform gets the light fill. Formats listed once beneath: CLAP, VST3, Audio Unit on macOS, standalone on Windows and Linux.

## Do's and Don'ts

- **Do** generate every progress number; nothing on Progress is typed by hand except the `NEXT` sampler list.
- **Do** keep Donate and Discord in the header, a dedicated band on the overview, and the footer.
- **Don't** add marketing language or claims the release does not back.
- **Don't** use pink as a success colour, rounded cards or decorative shadows (the screenshot's single drop shadow is the exception).
