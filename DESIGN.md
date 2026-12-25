---
name: KONTRA
description: A native multisampler editor with a compact graphite rack and local library artwork.
colors:
  ground: "oklch(0.16 0 0)"
  accent: "oklch(0.68 0.014 150)"
  secondary: "oklch(0.66 0 0)"
  warning: "oklch(0.76 0.11 85)"
typography:
  body:
    fontFamily: "Google Sans Flex, Noto Sans, sans-serif"
    fontSize: "12px"
  label:
    fontFamily: "Google Sans Flex, Noto Sans, sans-serif"
    fontSize: "11px"
  value:
    fontFamily: "Geist Mono, monospace"
    fontSize: "12px"
rounded:
  square: "0px"
spacing:
  hair: "1px"
  notch: "2px"
  mark: "3px"
  tight: "4px"
  space: "8px"
  inset: "12px"
  control: "24px"
---

# Design System: KONTRA

This is the contract for KONTRA's own chrome. A change that breaks a rule here is a defect. An
imported instrument's interface is content: it follows its own format, not this file.

The numbers live in `crates/kontra-design/src/tokens.rs`. Where this file and the code disagree on
a number, the code is right and this file needs a fix.

## 1. One selection, one stage, one row

- **One selection.** The structure tree selects one thing: an instrument, a bus, a group or a
  zone. Every view shows that thing. A view that has nothing for it says so. It never shows, or
  edits, another object in its place.
- **One stage.** An open part shows one stage: `Face` (the instrument's own interface), `Play`
  (articulations, macros, sound) or `Edit`.
- **One row.** A part has a header and one strip under it. The strip holds the stages, then the
  views of `Edit`, then undo, redo, A/B and save at the right. There is no second tab row.
- **One reading.** A value shows once, inside the control that sets it.

`Rack › Part › Group › Zone` is containment. An articulation is a filter on it. Effects, buses and
modulation are connections: `›` means *contains*, `→` means *feeds*. Signal runs left to right.
Set `→` in Geist Mono, the only bundled face that has it; inside a label, write *to*.

## 2. Colour

Deep, calm graphite. The four seeds above make every other colour; the planes are neutral, and
each is one small step lighter than the one below. The plane says what a region is for:

| Plane | Holds |
|---|---|
| `Well` | what you draw or edit in: curves, waveforms, maps, tables, code |
| `Page` (ground) | the stage behind them |
| `Panel` (surface) | what stands beside the stage: tree, inspector, parameter rail, title strip |
| `Raised` | the top bar, and the one thing that is selected |


- **Neutral selection.** Selected and active are a lighter graphite and full ink, never a hue.
- **No slabs.** No button is a white or bright block. A region has one primary action at most,
  and it is quiet until it has something to do.
- **No orange.** Part, bus and articulation hues skip OKLCH 40–105, so a warning is unmistakable.
- **Library artwork** is found on the user's disk at run time. It is never bundled.

### Identity and status are different languages

| Colour | Means | Use it for |
|---|---|---|
| Teal | an LFO | its handle, curve, routes and modulation line |
| Violet | an envelope | the same |
| Neutral silver | what is played: velocity, wheel, pressure, MPE | the same |
| `part_color(slot)` | which part, bus or articulation | a 3 px mark, a curve |
| `Success`, `Warning`, `Danger` | live state: running, muted, bypassed, clipping, failed | lamps, latches, messages |

A status tone never names a thing. A keyswitch is not red, a bus is not green, velocity is not
amber.

## 3. Size comes from the parent or the content

- **From the parent:** `grow`, `flex`, `Len::Fill`, or a share that a splitter owns. A rail
  (browser, tree, inspector, dock) has a sensible default share and the user can drag it.
- **From the content:** the widest value a readout can show (`tally`), or children plus token
  padding. A container's least width comes from what it holds.
- **Never from a window.** No panel size is tuned to one window. Where a height must be computed,
  compute it from measured rectangles, not from a count of the rows above.
- A bare pixel number at a call site is an error. A token times a factor is allowed for the reach
  of a list or a plot, where no parent or child gives one.
- A long name ends in an ellipsis and shows in full on hover. A parameter's name is never cut.
- Too narrow: routing goes before mix, mix before the name. What leaves the header stays
  reachable elsewhere. Pan and tune stay in the header.
- A resize reflows. It does not zoom.

Check each change at 1280×820 and at 1000×700, both at 2×. No clipping, no overlap, no void.

## 4. The seven controls

The list is closed. If a value fits none of these, the value is wrong, not the list.

1. **Machined knob** (`KNOB_STYLE`; readout above, name below). Only for what a view is *about*:
   the macros in `Play` and `Macros`, an effect's cutoff, resonance, drive and mix, and the mixer's
   effect popup. At most 8 in a view and 4 in an effect. None in a tree, table or zone inspector.
   Never under 28 px (`KnobSize`), with one exception: the volume dial in a part's header row.
2. **No-fill box** (`param_box`, `scalar_box`). For a value you would *say*: a key, a velocity, a
   sample position, and every time, rate, frequency, pitch and phase. Muted name left, value right
   in Geist Mono, nothing behind them. It drags up and down; a double click types. Modulation is a
   line at the foot, in the source's colour. A fill would claim that 200 ms is a share of
   something.
3. **Bar** (`kit_bar`, the kit's `bar_slider().spread()`). Only where the filled share means
   something: level, pan, mix, depth, key tracking. Name left,
   value right, fill behind; a centre line when it goes both ways; modulation as a 2 px line at
   the foot, in the source's colour.
4. **Fader with meter, and pan bar.** Console strips only.
5. **Canvas** (`CurveSurface`, `SignalPlot`, `mapping_grid_ranged`, `ResponsePlotCanvas`). For two
   linked values. Edit the shape itself; its numbers stand once, in a rail at its left.
6. **Square toggles, buttons, segments and dropdowns.** Segments for up to about five short
   choices that matter side by side; a dropdown for a list.
7. **Hairline.** 1 px between neighbours. It is the only divider.

**The rail** (`param_rail`, `beside_rail`). The numbers of a curve are a stack of no-fill boxes
directly left of it, one row each, a hairline between: `A H D S R` for an envelope, frequency, Q
and gain for a filter, rate, fade and phase for an LFO. A stage goes by its letter; its full name is
in the tip and for screen readers. The curve is as tall as its rail. Where a card is too narrow for
a rail and a curve to edit (the LFO cards in `Mod`), the same boxes stand two by two under the
curve.

Gestures are the same on all of them: Shift is fine, Alt-click resets, Escape goes back.

## 5. Surfaces

- **Planes first.** A change of plane separates two regions. See the table in section 2. A well
  never holds a well.
- **Then a hairline.** One 1 px line (`rule`, `vrule`) where two regions or rows of the *same*
  plane meet, and under a title strip (`band`). Neighbours share it; there is no gap.
- **A frame is rare.** Only one thing gets a 1 px frame (`framed`): the selected slot or channel
  (`picked`), or a box under the pointer. Never a panel, a graph or a group of controls. No box in a
  box, no shadow, no rounded card, no bright line.
- Corners are square. Spacing comes from the tokens; a knob gets 8 to 12 px of room.
- Traces are about 1.5 px.

## 6. Type

Google Sans Flex for words, Geist Mono for numbers, Noto Sans when a library's name needs its
glyphs. All three ship with the plugin. Sentence case. Loudness runs: fault, active curve,
selected title, values, names, units and counts, empty slots. An empty slot is one faint `+`.

## 7. Keyboard

Near-white and near-black keys. Held keys light on press and clear on release, whatever the sound
does. Library colours tint a key; they do not replace it.

## 8. What enforces this

- `python3 tools/check-design-system.py`: no raw drawing, colours or sizes; the counts stay at 0.
- `crates/app/ui/tests/tokens.rs`: every size at a call site comes from a token.
- `editor/widgets.rs` and `part.rs` tests: a selected bus stands for no group; a part opens on a
  stage that has something to show; mapping and scripts open inside the editor.
- `ui-shots --app`: look at every picture, at both sizes, before you call it done.
