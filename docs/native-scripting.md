# Write a native KONTRA instrument

A version 3 project can build a playable map with Luau. The builder runs
when you load the project. It can select recordings by tag, set their gain
or tuning, and connect two independent MIDI controllers to recorded layers.

## Start with two recordings

Put these files in a folder named `Bows.kontra.d`. Use your own recordings
of the same note, with matching start points.

```text
Bows.kontra.d/
    instrument.toml
    instrument.luau
    soft.wav
    loud.wav
```

In `instrument.toml`, describe the recordings.

```toml
version = 3
name = "Bows"
builder = { entry = "instrument.luau" }

[[groups]]
name = "Violins"

[[groups.zones]]
sample = "soft.wav"
root = 60
tags = { section = "violins", layer = "soft", mic = "close" }

[[groups.zones]]
sample = "loud.wav"
root = 60
tags = { section = "violins", layer = "loud", mic = "close" }
```

In `instrument.luau`, describe the performance.

```lua
local K = require("@kontra/v1")
local bank = K.zones { section = "violins" }

return K.instrument {
    id = "bows",
    source = bank,
    dynamics = K.blend { input = K.cc(1), layers = { "soft", "loud" } },
}
```

Load the folder, hold middle C and move the mod wheel. At CC1 = 0 you hear
the soft take. At 127 you hear the loud one. Both recordings start together
and the engine changes the blend as you play.

## Give every mic a trim

Add a matching soft and loud pair tagged `mic = "room"`. Put these lines
after the bank declaration. Add `bindings = trims,` in `K.instrument`.

```lua
local trims = {}
for _, mic in ipairs(bank:distinct("mic")) do
    table.insert(trims, K.bind {
        target = bank:where { mic = mic },
        property = "gainDb",
        value = mic == "room" and -6 or 0,
    })
end
```

The loop runs once per microphone name on load. Another 100 pitches do
not need another 100 rules. Tags are explicit strings in the map. Save
your files and reload the project to pick up edits.

## Morph two colors

Give every layer of every mic a pair of recordings tagged `color = "normal"`
and `color = "glass"`. Add this field to the instrument table.

```lua
morph = K.morph {
    input = K.cc(74),
    tag = "color",
    stops = { "normal", "glass" },
    law = "power",
},
```

CC1 now controls dynamics and CC74 controls color. Each active combination
plays its own sample. Two layers and two colors on two microphones use
eight voices per note. Check polyphony and timing before adding more.

## Supported contract

- `K.instrument` needs a nonempty `id` and a `source` selection. The ID
  supplies a fallback name. The optional fields are `bindings`, `dynamics`
  and `morph`. Unknown fields fail at load.
- `K.zones {}` selects every mapped zone. Named fields must all match.
  Use `section = { "violins", "violas" }` to accept either string. A
  `:where` filter narrows its parent. Empty selections fail. `:distinct`
  returns sorted unique strings and reports missing tags.
- `K.bind` adds a finite static `gainDb` trim or a `tune` offset in semitones.
  Targets must be inside the source. Two writes to the same property on
  one zone are an error.
- `K.cc` accepts MIDI controllers 0 through 119. A blend reads the `layer`
  tag and uses equal-power crossfades. A morph reads its own tag and accepts
  `"linear"` or `"power"`. Use different controllers for the two axes. Each
  axis accepts 2–128 unique ordered stops across MIDI values 0–127.
- Within each group, every combination of root, key range, velocity range
  and remaining tags must cover each corner of the grid exactly once.
  Give independent takes distinct tags.
  This version does not rotate takes automatically.
- Use a fixed external entry named `instrument.luau` in a folder, or put
  the text in `builder = { source = ... }` in a version 3 manifest.
  No other modules, file access or host callback globals are provided.
  Builder limits are 256 KiB of source, 64 MiB of Luau heap and four million
  interrupt checkpoints. Inputs that exceed these limits fail at load.
- Keep the folder as your editable master. Packing resolves the rules into
  ordinary v2 instrument data and omits the builder source. The packed file
  cannot reconstruct the original Luau. Source edits require a reload.

## Why existing scripts still work

The shared instrument model is KONTRA's intermediate representation (IR).
A builder contributes zones and crossfades to that model. It leaves no
script running during playback. Imported script slots retain their own
dialect and saved state. KSP uses compiled bytecode and UVIScript uses a
Luau machine. Each slot has one executable and uses the same engine callback
scheduler and musical host operations.

The slot editor recompiles existing callback scripts. A replacement with
an initializer, persistent-state callback, new control layout or different
callback capacity rebuilds the part off the audio thread. That rebuild can
end held notes. An in-place change cancels the previous slot's waits and
keeps its bypass setting. Undo and A/B restore the associated Luau channel.

Version 3 map builders accept Luau performance slots. KSP needs a compatibility build and a project without a map builder. Versions 1 and 2 retain their existing loading behavior.

## Build a custom control in Luau

In the Script tab choose **Insert → Velocity controls · new Luau slot**, then **Compile**. This uses the first empty slot and preserves existing drafts. Turn Low or High and play a note to hear the change.

To start from scratch, one line creates a labeled knob, scale and moving marker.

```lua
local depth = Kontra.knob("Depth")
```

Read `depth.value` in your note handler. The default range is 0 to 1. Set `min`, `max`, `value`, `integer` and `color` in an optional second argument. The initial value defaults to zero clamped to the range. Knobs lay themselves out four per row and size the page automatically.

The [two-register velocity example](../assets/scripts/velocity.luau) uses two knobs. Each knob adjusts the next note’s velocity by up to 30 steps. Notes below middle C use Low and notes from middle C up use High.

Paste the example into a Luau script slot or put `velocity.luau` beside `instrument.toml` and add this entry.

```toml
[[scripts]]
name = "Velocity"
dialect = "lua"
source_path = "velocity.luau"
```

A version 3 project can use this slot alongside `builder = { entry = "instrument.luau" }`. The map builder receives zone tags. Performance controls and note callbacks live in the separate slot. Packing resolves the builder and keeps the performance script.

### Draw a vector layer

For full control of placement, see the [custom velocity component](../assets/scripts/custom-velocity.luau). Group standard inputs and vector layers in a function. The input handles interaction and saved values. Give the moving parts their own bounds so the renderer can reuse the rest.

```lua
local dot = Kontra.canvas({20, 16, 24, 24}, function(g, w, h)
    g.fill_style = Kontra.rgba(73, 210, 184)
    g.stroke_style = Kontra.rgba(255, 255, 255, 0.75)
    g.line_width = 1
    g:draw_circle(w / 2, h / 2, 10)
end)
```

Create layers at the top level while the script loads. Bounds are `{x, y, width, height}` in page points. The callback receives a painter, width and height. Drawing coordinates start at the layer’s upper left. RGB channels range from 0 to 255 and optional alpha from 0 to 1.

- Draw strokes with `draw_line(x1, y1, x2, y2)`. Set `dash_pattern` to a list of alternating dash and gap lengths.
- For a path, use `move_to(x, y)`, `line_to(x, y)`, `cubic_to(ax, ay, bx, by, x, y)` and optionally `close_path()`. Finish with `draw_path()` to fill and stroke it.
- Change `dot.x`, `dot.y`, `dot.visible` or `dot.alpha` from a control callback. The path is recorded once. Recompile to replace its geometry.

Layers pass mouse input through by default. Keep one regular input control per action. The painter exposes vector commands only. Other samplers would need to implement the same Luau API to run these scripts.
