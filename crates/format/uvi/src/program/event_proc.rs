//! Translates non-script UVI `EventProcessors`: `MicroTuner`, `Arpeggiator`,
//! `MidiPlayer`, and `MidiOut` — preserving exact XML declaration order with
//! `<ScriptProcessor>` nodes and preserving per-`<Layer>` scope.

use kontra_ir as ir;
use roxmltree::{Document, Node};

use super::{Library, Translator, flag, num};

/// Returns the 1-based `<Layer>` index owning `node`, or `None` for `<Program>` scope.
pub(super) fn layer_scope(program: Node, node: Node) -> Option<usize> {
    let owner = node.ancestors().find(|a| a.has_tag_name("Layer"))?;
    program
        .descendants()
        .filter(|n| n.has_tag_name("Layer"))
        .position(|l| l.id() == owner.id())
        .map(|i| i + 1)
}

/// Lua data module describing an event processor's owning scope (`__scope.lua`).
pub(super) fn scope_module(layer: Option<usize>) -> (String, Vec<u8>) {
    let src = match layer {
        Some(idx) => format!("return {{ layer = {idx} }}\n"),
        None => String::from("return {}\n"),
    };
    ("__scope.lua".to_owned(), src.into_bytes())
}

/// Translates one active non-script, script-generating event processor
/// (`Arpeggiator`, `MidiPlayer`, `MidiOut`) in exact XML declaration order.
/// Returns `true` if handled (`MicroTuner` is deferred to [`apply_tuners`]).
pub(super) fn push_script_processor<L: Library>(
    tr: &mut Translator<'_, '_, L>,
    proc: Node,
    layer: Option<usize>,
) -> bool {
    match proc.tag_name().name() {
        "Arpeggiator" => {
            arpeggiator(tr, proc, layer);
            true
        }
        "MidiPlayer" => {
            midi_player(tr, proc, layer);
            true
        }
        "MidiOut" => {
            midi_out(tr, proc, layer);
            true
        }
        "MicroTuner" => true,
        other => {
            tr.notes
                .add(ir::Impact::Broken, &format!("event processor {other}"), "");
            true
        }
    }
}

/// Applies all active `<MicroTuner>` nodes once `out.groups` have been built,
/// scoping layer-level tuners to their owning layer's groups.
pub(super) fn apply_tuners<L: Library>(tr: &mut Translator<'_, '_, L>) {
    let tuners: Vec<(Node, Option<usize>)> = tr
        .program
        .descendants()
        .filter(|n| {
            n.is_element()
                && n.has_tag_name("MicroTuner")
                && n.parent()
                    .is_some_and(|p| p.has_tag_name("EventProcessors"))
                && !flag(*n, "Bypass")
        })
        .map(|n| (n, layer_scope(tr.program, n)))
        .collect();
    for (proc, layer) in tuners {
        micro_tuner(tr, proc, layer);
    }
}

fn parse_scl(text: &str) -> Option<Vec<f64>> {
    let mut lines = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('!') && !l.is_empty());
    let _desc = lines.next()?;
    let count: usize = lines.next()?.split_whitespace().next()?.parse().ok()?;
    let mut cents = Vec::with_capacity(count.max(1));
    for line in lines.take(count) {
        let tok = line.split_whitespace().next().unwrap_or("");
        let c = if let Some((n, d)) = tok.split_once('/') {
            let num: f64 = n.parse().ok()?;
            let den: f64 = d.parse().ok()?;
            if num <= 0.0 || den <= 0.0 {
                return None;
            }
            1200.0 * (num / den).log2()
        } else {
            tok.parse::<f64>().ok()?
        };
        cents.push(c);
    }
    (!cents.is_empty()).then_some(cents)
}

fn scl_table(cents: &[f64], root: u8) -> [f32; 128] {
    let n = cents.len();
    let period = cents.last().copied().unwrap_or(1200.0);
    let mut table = [0.0f32; 128];
    for (midi, slot) in table.iter_mut().enumerate() {
        let diff = midi as i32 - i32::from(root);
        let oct = diff.div_euclid(n as i32);
        let deg = diff.rem_euclid(n as i32) as usize;
        let deg_cents = if deg == 0 {
            0.0
        } else {
            cents.get(deg - 1).copied().unwrap_or(0.0)
        };
        let target_cents = f64::from(oct) * period + deg_cents;
        let eq_cents = f64::from(diff) * 100.0;
        *slot = ((target_cents - eq_cents) / 100.0) as f32;
    }
    table
}

fn find_member<'a>(data: &'a [(String, Option<Vec<u8>>)], path: &str) -> Option<&'a [u8]> {
    let needle = path.trim_start_matches("./").to_ascii_lowercase();
    let base = needle.rsplit('/').next().unwrap_or(&needle);
    data.iter().find_map(|(name, bytes)| {
        let low = name.to_ascii_lowercase();
        let hit = low == needle || low.ends_with(&format!("/{needle}")) || low.ends_with(base);
        hit.then_some(bytes.as_deref()).flatten()
    })
}

fn apply_tuning_to_group(group: &mut ir::Group, table: &[f32; 128]) {
    if table.iter().all(|v| v.abs() < 1e-6) {
        return;
    }
    let mut next = Vec::with_capacity(group.zones.len());
    for z in group.zones.drain(..) {
        let lo = *z.keys.start();
        let hi = *z.keys.end();
        let first = table.get(usize::from(lo)).copied().unwrap_or(0.0);
        if (lo..=hi)
            .all(|k| (table.get(usize::from(k)).copied().unwrap_or(0.0) - first).abs() < 1e-6)
        {
            let mut z = z;
            z.tune += f64::from(first);
            next.push(z);
        } else {
            for k in lo..=hi {
                let mut kz = z.clone();
                kz.keys = k..=k;
                kz.tune += f64::from(table.get(usize::from(k)).copied().unwrap_or(0.0));
                next.push(kz);
            }
        }
    }
    group.zones = next;
}

fn micro_tuner<L: Library>(tr: &mut Translator<'_, '_, L>, proc: Node, layer: Option<usize>) {
    let text_inline = proc.text().unwrap_or_default().trim();
    let cents = if !text_inline.is_empty() {
        parse_scl(text_inline)
    } else if let Some(path) = proc
        .attribute("Path")
        .or_else(|| proc.attribute("ScalePath"))
        .or_else(|| proc.attribute("File"))
    {
        let data = tr.library.data();
        find_member(&data, path)
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(parse_scl)
    } else {
        None
    };
    let Some(cents) = cents else {
        tr.notes
            .add(ir::Impact::Audible, "MicroTuner scale data", "");
        return;
    };
    let table = scl_table(&cents, 60);
    if let Some(layer_idx) = layer {
        let target_layer = tr
            .program
            .descendants()
            .filter(|n| n.has_tag_name("Layer"))
            .nth(layer_idx - 1);
        if let Some(layer_node) = target_layer {
            for kg in layer_node
                .descendants()
                .filter(|n| n.has_tag_name("Keygroup"))
            {
                if let Some(&g_idx) = tr.made.get(&kg.id())
                    && let Some(g) = tr.out.groups.get_mut(g_idx)
                {
                    apply_tuning_to_group(g, &table);
                }
            }
            return;
        }
    }
    for g in &mut tr.out.groups {
        apply_tuning_to_group(g, &table);
    }
}

fn push_script<L: Library>(
    tr: &mut Translator<'_, '_, L>,
    name: &str,
    source: String,
    layer: Option<usize>,
) {
    tr.script_dirs.push(".".into());
    tr.out.scripts.push(ir::Script {
        name: name.into(),
        slot: tr.out.scripts.len(),
        dialect: ir::Dialect::Lua,
        source,
        saved: Vec::new(),
        data: vec![scope_module(layer)],
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    });
}

fn layer_preamble(layer: Option<usize>) -> String {
    match layer {
        Some(idx) => format!(
            "local __LAYER = (Program and Program.layers) and Program.layers[{idx}] or nil\n"
        ),
        None => String::from("local __LAYER = nil\n"),
    }
}

fn arpeggiator<L: Library>(tr: &mut Translator<'_, '_, L>, proc: Node, layer: Option<usize>) {
    let mut mode = num(proc, "Mode", 0.0).unwrap_or(0.0) as i32;
    let mut resolution = num(proc, "Resolution", 0.25).unwrap_or(0.25).max(0.03125);
    let mut step_length = num(proc, "StepLength", 0.8).unwrap_or(0.8).clamp(0.05, 1.0);
    let mut octave = (num(proc, "Octave", 0.0).unwrap_or(0.0) as i32).clamp(0, 4);
    let mut octave_mode = num(proc, "OctaveMode", 0.0).unwrap_or(0.0) as i32;
    let mut hold = flag(proc, "Hold");
    let mut num_steps = (num(proc, "NumSteps", 16.0).unwrap_or(16.0) as usize).clamp(1, 128);
    let mut groove = num(proc, "GrooveAmount", 0.0)
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    let mut trigger_mode = num(proc, "TriggerMode", 0.0).unwrap_or(0.0) as i32;

    let data = tr.library.data();
    if let Some(path) = proc.attribute("Path")
        && let Some(bytes) = find_member(&data, path)
        && let Ok(text) = std::str::from_utf8(bytes)
        && let Ok(doc) = Document::parse(text)
    {
        let root = doc.root_element();
        mode = num(root, "Mode", f64::from(mode)).unwrap_or(f64::from(mode)) as i32;
        resolution = num(root, "Resolution", resolution)
            .unwrap_or(resolution)
            .max(0.03125);
        step_length = num(root, "StepLength", step_length)
            .unwrap_or(step_length)
            .clamp(0.05, 1.0);
        octave = (num(root, "Octave", f64::from(octave)).unwrap_or(f64::from(octave)) as i32)
            .clamp(0, 4);
        octave_mode = num(root, "OctaveMode", f64::from(octave_mode))
            .unwrap_or(f64::from(octave_mode)) as i32;
        if root.attribute("Hold").is_some() {
            hold = flag(root, "Hold");
        }
        num_steps = (num(root, "NumSteps", num_steps as f64).unwrap_or(num_steps as f64) as usize)
            .clamp(1, 128);
        groove = num(root, "GrooveAmount", groove)
            .unwrap_or(groove)
            .clamp(0.0, 1.0);
        trigger_mode = num(root, "TriggerMode", f64::from(trigger_mode))
            .unwrap_or(f64::from(trigger_mode)) as i32;
    }

    let mut steps_lua = String::from("local STEPS = {");
    for s in 0..num_steps {
        use std::fmt::Write;
        let state = num(proc, &format!("Step{s}State"), 1.0).unwrap_or(1.0) as i32;
        let level = num(proc, &format!("Step{s}Level"), 1.0)
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let offset = num(proc, &format!("Step{s}Offset"), 0.0).unwrap_or(0.0) as i32;
        let _ = write!(steps_lua, "{{{state},{level:.4},{offset}}},");
    }
    steps_lua.push_str("}\n");

    let preamble = layer_preamble(layer);
    let source = format!(
        r#"{preamble}{steps_lua}local held, latched, order = {{}}, {{}}, {{}}
local gen = 0
local MODE, RESOLUTION, STEP_LEN = {mode}, {resolution}, {step_length}
local OCTAVE, OCT_MODE, HOLD, NUM_STEPS = {octave}, {octave_mode}, {hold}, {num_steps}
local GROOVE, TRIG_MODE = {groove}, {trigger_mode}
local function active_notes()
  local src = HOLD and latched or held
  local list = {{}}
  if MODE == 4 then
    for _, k in ipairs(order) do
      if src[k] then table.insert(list, {{ k, src[k] }}) end
    end
  else
    for k, v in pairs(src) do table.insert(list, {{ k, v }}) end
    table.sort(list, function(a, b) return a[1] < b[1] end)
    if MODE == 1 or MODE == 3 then
      for i = 1, math.floor(#list / 2) do
        list[i], list[#list - i + 1] = list[#list - i + 1], list[i]
      end
    end
  end
  local seq = {{}}
  local oct_count = OCTAVE + 1
  for o = 0, oct_count - 1 do
    local o_shift = (OCT_MODE == 1) and ((oct_count - 1 - o) * 12) or (o * 12)
    for _, p in ipairs(list) do
      local n = p[1] + o_shift
      if n >= 0 and n <= 127 then table.insert(seq, {{ n, p[2] }}) end
    end
  end
  if (MODE == 2 or MODE == 3) and #seq > 2 then
    for i = #seq - 1, 2, -1 do table.insert(seq, seq[i]) end
  end
  return seq
end
local function run_arp(id)
  local idx = 1
  local step = 0
  while gen == id do
    local seq = active_notes()
    if #seq == 0 then return end
    local st = STEPS[(step % NUM_STEPS) + 1] or {{ 1, 1.0, 0 }}
    local beats = RESOLUTION
    if GROOVE > 0 then
      local swing = GROOVE * 0.33 * RESOLUTION
      beats = (step % 2 == 0) and (RESOLUTION + swing) or math.max(0.01, RESOLUTION - swing)
    end
    local dur_ms = math.max(1, beat2ms(beats) * STEP_LEN)
    if st[1] ~= 0 then
      if MODE == 6 then
        for _, p in ipairs(seq) do
          local n = math.max(0, math.min(127, p[1] + st[3]))
          local v = math.max(1, math.min(127, math.floor(p[2] * st[2] + 0.5)))
          playNote(n, v, dur_ms, __LAYER)
        end
      else
        local pick = (MODE == 5) and math.random(1, #seq) or (((idx - 1) % #seq) + 1)
        local p = seq[pick]
        local n = math.max(0, math.min(127, p[1] + st[3]))
        local v = math.max(1, math.min(127, math.floor(p[2] * st[2] + 0.5)))
        playNote(n, v, dur_ms, __LAYER)
        idx = idx + 1
      end
    end
    step = step + 1
    waitBeat(beats)
  end
end
function onNote(e)
  local was_empty = next(held) == nil
  if HOLD and was_empty then
    latched = {{}}
    order = {{}}
  end
  held[e.note] = e.velocity
  latched[e.note] = e.velocity
  table.insert(order, e.note)
  if was_empty or TRIG_MODE ~= 0 then
    gen = gen + 1
    local id = gen
    spawn(function() run_arp(id) end)
  end
end
function onRelease(e)
  held[e.note] = nil
  if not HOLD and next(held) == nil then
    gen = gen + 1
    order = {{}}
  end
end"#
    );
    push_script(
        tr,
        proc.attribute("Name").unwrap_or("Arpeggiator"),
        source,
        layer,
    );
}

fn read_vlq(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    let mut val = 0u32;
    for _ in 0..4 {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        val = (val << 7) | u32::from(b & 0x7f);
        if b & 0x80 == 0 {
            return Some(val);
        }
    }
    Some(val)
}

type SmfNote = (f64, u8, u8, f64, u8);

/// Parses SMF Type 0/1 notes into `(start_beats, note, velocity, dur_beats, channel)`.
fn parse_smf_notes(bytes: &[u8]) -> Option<Vec<SmfNote>> {
    if bytes.get(0..4) != Some(b"MThd") || bytes.len() < 14 {
        return None;
    }
    let tracks = u16::from_be_bytes([*bytes.get(10)?, *bytes.get(11)?]) as usize;
    let div = u16::from_be_bytes([*bytes.get(12)?, *bytes.get(13)?]);
    if div == 0 || div & 0x8000 != 0 {
        return None;
    }
    let tpq = f64::from(div);
    let mut pos = 8 + u32::from_be_bytes([
        *bytes.get(4)?,
        *bytes.get(5)?,
        *bytes.get(6)?,
        *bytes.get(7)?,
    ]) as usize;
    let mut out = Vec::new();
    for _ in 0..tracks {
        if bytes.get(pos..pos + 4) != Some(b"MTrk") {
            break;
        }
        let len = u32::from_be_bytes([
            *bytes.get(pos + 4)?,
            *bytes.get(pos + 5)?,
            *bytes.get(pos + 6)?,
            *bytes.get(pos + 7)?,
        ]) as usize;
        pos += 8;
        let end = pos.saturating_add(len).min(bytes.len());
        let mut tick = 0u64;
        let mut running = 0u8;
        let mut open: std::collections::HashMap<(u8, u8), (u64, u8)> =
            std::collections::HashMap::new();
        while pos < end {
            let delta = read_vlq(bytes, &mut pos)?;
            tick += u64::from(delta);
            let b = *bytes.get(pos)?;
            let status = if b & 0x80 != 0 {
                pos += 1;
                if b < 0xf0 {
                    running = b;
                }
                b
            } else {
                running
            };
            let ch = status & 0x0f;
            match status & 0xf0 {
                0x90 => {
                    let note = *bytes.get(pos)? & 0x7f;
                    let vel = *bytes.get(pos + 1)? & 0x7f;
                    pos += 2;
                    if vel > 0 {
                        open.insert((ch, note), (tick, vel));
                    } else if let Some((st, v)) = open.remove(&(ch, note)) {
                        let dur = ((tick.saturating_sub(st)) as f64 / tpq).max(0.05);
                        out.push((st as f64 / tpq, note, v, dur, ch));
                    }
                }
                0x80 => {
                    let note = *bytes.get(pos)? & 0x7f;
                    pos += 2;
                    if let Some((st, v)) = open.remove(&(ch, note)) {
                        let dur = ((tick.saturating_sub(st)) as f64 / tpq).max(0.05);
                        out.push((st as f64 / tpq, note, v, dur, ch));
                    }
                }
                0xa0 | 0xb0 | 0xe0 => pos += 2,
                0xc0 | 0xd0 => pos += 1,
                0xff => {
                    let _meta = *bytes.get(pos)?;
                    pos += 1;
                    let mlen = read_vlq(bytes, &mut pos)? as usize;
                    pos = pos.saturating_add(mlen);
                }
                0xf0 | 0xf7 => {
                    let slen = read_vlq(bytes, &mut pos)? as usize;
                    pos = pos.saturating_add(slen);
                }
                _ => break,
            }
        }
        pos = end;
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(out)
}

fn midi_player<L: Library>(tr: &mut Translator<'_, '_, L>, proc: Node, layer: Option<usize>) {
    let path = proc.attribute("Path").unwrap_or_default();
    let auto_play = flag(proc, "AutoPlay");
    let loop_on = flag(proc, "Loop");
    let transpose = num(proc, "Transpose", 0.0).unwrap_or(0.0) as i32;
    let base_note = num(proc, "BaseNote", 60.0).unwrap_or(60.0) as i32;
    let mut bypassed_ch = [false; 16];
    for (ch, slot) in bypassed_ch.iter_mut().enumerate() {
        *slot = flag(proc, &format!("ChannelBypass{ch}"));
    }

    let data = tr.library.data();
    let notes = if !path.is_empty()
        && let Some(bytes) = find_member(&data, path)
        && let Some(ev) = parse_smf_notes(bytes)
    {
        ev
    } else {
        if !path.is_empty() {
            tr.notes.add(ir::Impact::Audible, "missing midi file", path);
        }
        Vec::new()
    };
    let mut table = String::from("local SEQ = {");
    for &(b, k, v, d, ch) in &notes {
        if bypassed_ch.get(usize::from(ch)).copied().unwrap_or(false) {
            continue;
        }
        use std::fmt::Write;
        let _ = write!(table, "{{{b:.4},{k},{v},{d:.4}}},");
    }
    table.push_str("}\n");
    let preamble = layer_preamble(layer);
    let source = format!(
        r#"{preamble}{table}local playing = false
local AUTO_PLAY, LOOP_ON, TRANSPOSE, BASE_NOTE = {auto_play}, {loop_on}, {transpose}, {base_note}
local function play_seq(shift)
  if #SEQ == 0 then return end
  spawn(function()
    repeat
      local cur = 0
      for _, ev in ipairs(SEQ) do
        if not playing then return end
        if ev[1] > cur then waitBeat(ev[1] - cur); cur = ev[1] end
        if not playing then return end
        local n = math.max(0, math.min(127, ev[2] + TRANSPOSE + shift))
        playNote(n, ev[3], beat2ms(ev[4]), __LAYER)
      end
    until not LOOP_ON or not playing
  end)
end
function onTransport(on)
  playing = on
  if on and AUTO_PLAY then play_seq(0) end
end
function onNote(e)
  if not AUTO_PLAY and #SEQ > 0 then
    playing = true
    play_seq(e.note - BASE_NOTE)
  else
    playNote(math.max(0, math.min(127, e.note + TRANSPOSE)), e.velocity, -1, __LAYER)
  end
end
function onRelease(e)
  if not AUTO_PLAY then playing = false end
end"#
    );
    push_script(
        tr,
        proc.attribute("Name").unwrap_or("MidiPlayer"),
        source,
        layer,
    );
}

fn midi_out<L: Library>(tr: &mut Translator<'_, '_, L>, proc: Node, layer: Option<usize>) {
    let ch = (num(proc, "MidiChannel", 1.0).unwrap_or(1.0) as i32).clamp(1, 16);
    let preamble = layer_preamble(layer);
    let source = format!(
        r#"{preamble}function onNote(e)
  postEvent({{ type = Event.NoteOn, note = e.note, velocity = e.velocity, channel = {ch}, layer = __LAYER }})
end
function onRelease(e)
  postEvent({{ type = Event.NoteOff, note = e.note, velocity = e.velocity or 0, channel = {ch}, layer = __LAYER }})
end"#
    );
    push_script(
        tr,
        proc.attribute("Name").unwrap_or("MidiOut"),
        source,
        layer,
    );
    tr.notes
        .add(ir::Impact::Audible, "MidiOut external port", "");
}
