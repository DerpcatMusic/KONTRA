---
name: KONTRA
description: A native multisampler editor with a compact graphite rack and local library artwork.
colors:
  stage: "oklch(0.178 0 0)"
  well: "oklch(0.201 0 0)"
  sidebar: "oklch(0.226 0 0)"
  panel: "oklch(0.269 0 0)"
  modal: "oklch(0.269 0 0)"
  shell: "oklch(0.293 0 0)"
  popup: "oklch(0.305 0 0)"
  control: "oklch(0.329 0 0)"
  seam: "oklch(0.34 0 0)"
  frame: "oklch(0.542 0 0)"
  accent: "oklch(0.74 0 0)"
  ink: "oklch(0.92 0 0)"
  secondary: "oklch(0.72 0 0)"
  warning: "oklch(0.75 0.13 82)"
  mute: "oklch(0.62 0.16 22)"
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

The buses and the groups of the tree fold away by their heads, and the project keeps that. The tree
builds only the rows in its window.

`Rack › Part › Group › Zone` is containment. An articulation is a filter on it. Effects, buses and
modulation are connections: `›` means *contains*, `→` means *feeds*. Signal runs left to right.
Set `→` in Geist Mono, the only bundled face that has it; inside a label, write *to*.

## 2. Colour

Neutral graphite, with no hue in the chrome. A plane says what a region is for. Each one is a fixed
lightness step over the stage (`Plane::lift`), so the order holds on any background the user picks. On
a light background the steps go down.

| `ui::Plane` | Over stage | Default | Holds |
|---|---|---|---|
| `Stage` | 0 | `#111111` | the window ground, the rack surround, the mixer floor |
| `Well` | +0.023 | `#161616` | inside a panel: curves, waveforms, maps, code, meters, parameters, text fields |
| `Sidebar` | +0.048 | `#1c1c1c` | browser, structure tree, inspector, the tabs under a part |
| `Panel` | +0.091 | `#262626` | part header, modules, parameter rails, every mixer strip |
| `Modal` | +0.091 | `#262626` | a dialog's body, under a `Shell` header, over a half-black scrim |
| `Shell` | +0.115 | `#2c2c2c` | the window's top bar and foot |
| `Popup` | +0.127 | `#2f2f2f` | menus, lists that open, tips |
| `Control` | +0.151 | `#353535` | the selected row or tab, an active switch, a main action, a bar's fill |

A seam is +0.162 and a frame +0.272. The inside of a panel is always deeper than the panel, and no
plane is black.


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
2. **Box** (`ui::param`, `ParamKind::Box`). For a value you would *say*: a key, a velocity, a
   sample position, and every time, rate, frequency, pitch and phase. Muted name left, value right
   in Geist Mono, in a `Well`. It drags up and down; a double click types. It has no level fill: that would claim that 200 ms is a
   share of something.
3. **Bar** (`ui::param`, `ParamKind::Bar`). Only where the filled share means
   something: pan, mix, depth, key tracking. Muted name left, value right, a `Control` fill in a `Well`;
   a centre line when it goes both ways. A level in decibels is `ParamKind::Level`: it fills from the
   left edge, because 0 dB is no centre.
4. **Fader with meter, and pan bar.** Channel strips (`ui::strip`), and the pan in a part's header
   (`pan`): `C`, `L30` or `R30` over a slim bar, together one control high.
5. **Canvas** (`CurveSurface`, `SignalPlot`, `mapping_grid_ranged`, `ResponsePlotCanvas`). For two
   linked values. Edit the shape itself; its numbers stand once, in a rail at its left.
6. **Square toggles, buttons, segments and dropdowns.** Segments for up to about five short
   choices that matter side by side; a dropdown for a list.
7. **Hairline.** 1 px between neighbours. It is the only divider.

**The rail** (`ui::rail`). The numbers of a curve are a stack of boxes
directly left of it, one row each, a hairline between: `A H D S R` for an envelope, frequency, Q
and gain for a filter, rate, fade and phase for an LFO. A stage goes by its letter; its full name is
in the tip and for screen readers. The curve is as tall as its rail. Where a card is too narrow for
a rail and a curve to edit (the LFO cards in `Mod`), the same boxes stand two by two under the
curve.

**One channel strip** (`ui::strip`). An instrument, its main, bus, aux and rack outputs, the master
and the channels of the effects page are one strip: one neutral `Panel` face, never a tint. The rows
stand at the same heights in all of them: header (name over what it is), effects, pan, fader with
meter, `S M`, route. Only the fader takes the height that is left. A 3 px bar in the part's colour
runs unbroken over an instrument and its children; master and console have a neutral one. The strip
draws its own seam at the right, so strips stand in a plain `row`. Only the selected strip has a
frame.

**Bus rows** (`editor/bus_rows.rs`). While a bus is selected, `Setup` lists every bus as one row: name,
output, level, pan, effect count, `S M`, remove. A column names its value once by its place, so the bars
in it have no name of their own, only a tip. Short of room the count leaves first, then the output. The
selected bus opens under its row with its inserts and sends. The tree shows only the name and `S M`.

**`S M`** (`ui::switch`). Solo, then mute, everywhere. Solo is amber (`Warning`): the rest is silent.
Mute is red (`Danger`): this is silent. A strip that has neither shows both dim, so no row moves. Any
other switch is `Plain`: `Control` when on.

**Modulation** (`mod_link`). A modulated box or bar has a round depth badge at its right edge, in the
source's colour; no strip along its foot. Drag the badge for the depth, click it for the route,
right-click it to remove the route. Pull a modulator's `+` near a parameter to make a route: only what
can take it lights up, and the drop snaps to the nearest.

Gestures are the same on all of them: Shift is fine, Alt-click resets, Escape goes back.

## 5. Surfaces

- **Planes first.** A change of plane separates two regions. See the table in section 2. A well
  never holds a well.
- **Then a hairline.** One 1 px line (`rule`, `vrule`) where two regions or rows of the *same*
  plane meet, and under a title strip. Neighbours share it; there is no gap.
- **A frame is rare.** A 1 px frame (`ui::framed`) marks the selected slot or channel, the keyboard
  focus, a menu and a dialog. Never a panel, a graph or a group of controls. No box in a box, no
  rounded card, no bright line. Only a menu and a dialog have a shadow.
- Corners are square. Spacing comes from the tokens; a knob gets 8 to 12 px of room.
- Traces are about 1.5 px.

### The vocabulary

A view is written in `kontra_design::ui` and nothing else. Each function takes its `&Tokens`; none
reads the thread's look.

| Function | Is |
|---|---|
| `region(t, plane, child)` | a surface in one absolute colour, the same at any depth; `Popup` and `Modal` add their frame and shadow |
| `menu(t)`, `framed(t, el)` | the tokens for a kit menu, and its frame |
| `dialog(t)` | the tokens for the shared shell's Settings, About and Diagnostics, so they stand on `Modal` |
| `across`, `down` | neighbours with one seam between them, none at the ends |
| `head(t, plane, start, end)` | the header row, one height everywhere |
| `fold` | the title of a list that folds, at the start of its `head`; what stands beside it does not fold |
| `item` | a list or tree row; a 3 px identity mark, `Control` when selected |
| `section(t, title, end, body)` | a titled module: a head, a seam, a body on `Panel` |
| `fields(t, min_col, cells)` | parameter cells that wrap: 4 px between them, 8 px around |
| `param` (`Box`, `Bar`, `Level`) | the one parameter control; range, taper, unit and widest text live on the value |
| `rail(t, width, params, canvas)` | a canvas with its numbers at the left; the canvas is always wider |
| `dial` | the machined knob |
| `effect_picker` | the searchable list of effects under a `+` |
| `press`, `switch`, `pick`, `entry` | a button, a switch, a list, a line of text |
| `text`, `num` | words, and numbers that keep their width |
| `strip` | the channel strip |

A control without a fill lets its region show through. No view picks a relative kit role
(`Role::Group`, `Role::Control`) for a region: it steps with depth, so the same rail gets another
colour one level down.

## 6. Type

Google Sans Flex for words, Geist Mono for numbers, Noto Sans when a library's name needs its
glyphs. All three ship with the plugin. Sentence case. Loudness runs: fault, active curve,
selected title, values, names, units and counts, empty slots. An empty slot is one faint `+`.

## 7. Keyboard

Near-white and near-black keys. Held keys light on press and clear on release, whatever the sound
does. Library colours tint a key; they do not replace it.

## 8. What enforces this

- `python3 tools/check-design-system.py`: no raw drawing, colours or sizes; the counts stay at 0.
- `crates/app/ui/tests/integration/tokens.rs`: every size at a call site comes from a token.
- `editor/widgets.rs` and `part.rs` tests: a selected bus stands for no group; a part opens on a
  stage that has something to show; mapping and scripts open inside the editor.
- `ui-shots --app`: look at every picture, at both sizes, before you call it done.
