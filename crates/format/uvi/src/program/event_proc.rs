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
pub(super) fn push_script_processor<L: Library>(
    tr: &mut Translator<'_, '_, L>,
    proc: Node,
    layer: Option<usize>,
) {
    match proc.tag_name().name() {
        "Arpeggiator" => arpeggiator(tr, proc, layer),
        "MidiPlayer" => midi_player(tr, proc, layer),
        "MidiOut" => midi_out(tr, proc, layer),
        "MicroTuner" => {} // Applied once groups exist.
        other => tr
            .notes
            .add(ir::Impact::Broken, &format!("event processor {other}"), ""),
    }
}

/// Applies all active `<MicroTuner>` nodes once `out.groups` have been built,
/// scoping layer-level tuners to their owning layer's groups.
pub(super) fn apply_tuners<L: Library>(tr: &mut Translator<'_, '_, L>) {
    for proc in tr.program.descendants().filter(|n| {
        n.has_tag_name("MicroTuner")
            && n.parent()
                .is_some_and(|p| p.has_tag_name("EventProcessors"))
            && !flag(*n, "Bypass")
    }) {
        micro_tuner(tr, proc);
    }
}

fn parse_scl(text: &str) -> Option<Vec<f64>> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.starts_with('!'));
    // The first non-comment line is the description, which may be blank.
    lines.next()?;
    let mut lines = lines.filter(|l| !l.is_empty());
    let count: usize = lines.next()?.split_whitespace().next()?.parse().ok()?;
    let mut cents = Vec::new();
    for line in lines.take(count) {
        let tok = line.split_whitespace().next().unwrap_or("");
        // Scala treats integers as ratios (2 is an octave), decimals as cents.
        let c = if tok.contains('.') && !tok.contains('/') {
            tok.parse::<f64>().ok()?
        } else {
            let (n, d) = tok.split_once('/').unwrap_or((tok, "1"));
            let num: f64 = n.parse().ok()?;
            let den: f64 = d.parse().ok()?;
            if num <= 0.0 || den <= 0.0 {
                return None;
            }
            1200.0 * (num / den).log2()
        };
        if !c.is_finite() {
            return None;
        }
        cents.push(c);
    }
    (count != 0 && cents.len() == count).then_some(cents)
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

fn micro_tuner<L: Library>(tr: &mut Translator<'_, '_, L>, proc: Node) {
    let text_inline = proc.text().unwrap_or_default().trim();
    let cents = if !text_inline.is_empty() {
        parse_scl(text_inline)
    } else if let Some(path) = ["Path", "ScalePath", "File"]
        .into_iter()
        .filter_map(|attr| proc.attribute(attr))
        .find(|path| !path.trim().is_empty())
    {
        tr.library
            .processor_file(tr.program_dir, path)
            .as_deref()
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
    if let Some(layer) = proc.ancestors().find(|n| n.has_tag_name("Layer")) {
        for kg in layer.descendants().filter(|n| n.has_tag_name("Keygroup")) {
            if let Some(range) = tr.made.get(&kg.id())
                && let Some(groups) = tr.out.groups.get_mut(range.clone())
            {
                for group in groups {
                    apply_tuning_to_group(group, &table);
                }
            }
        }
        return;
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

    let preset = proc.attribute("Path").filter(|p| !p.is_empty());
    let bytes = preset.and_then(|path| tr.library.processor_file(tr.program_dir, path));
    let doc = bytes
        .as_deref()
        .and_then(|b| std::str::from_utf8(b).ok())
        .and_then(|s| Document::parse(s).ok());
    if let Some(doc) = doc {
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
    } else if let Some(path) = preset {
        tr.notes.add(
            ir::Impact::Audible,
            "missing or invalid arpeggiator preset",
            path,
        );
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

fn read_vlq(bytes: &mut &[u8]) -> Option<u32> {
    let mut val = 0;
    for _ in 0..4 {
        let b = *bytes.split_off_first()?;
        val = (val << 7) | u32::from(b & 0x7f);
        if b & 0x80 == 0 {
            return Some(val);
        }
    }
    None
}

type SmfNote = (f64, u8, u8, f64, u8);

/// Keep each track bounded and preserve the rest up to the last End of Track.
fn parse_smf_notes(mut bytes: &[u8]) -> Option<(Vec<SmfNote>, f64)> {
    fn chunk<'a>(bytes: &mut &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
        loop {
            let id = bytes.split_off(..4)?;
            let len = u32::from_be_bytes(bytes.split_off(..4)?.try_into().ok()?);
            let payload = bytes.split_off(..len as usize)?;
            if id == tag {
                return Some(payload);
            }
            if tag == b"MThd" {
                return None;
            }
        }
    }
    let header = chunk(&mut bytes, b"MThd")?;
    let [0, 0 | 1, hi, lo, a, b, ..] = *header else {
        return None;
    };
    let div = u16::from_be_bytes([a, b]);
    if div == 0 || div & 0x8000 != 0 {
        return None;
    }
    let tpq = f64::from(div);
    let mut out = Vec::new();
    let mut end = 0;
    for _ in 0..u16::from_be_bytes([hi, lo]) {
        let mut track = chunk(&mut bytes, b"MTrk")?;
        let mut tick = 0u64;
        let mut running = 0;
        let mut open = std::collections::BTreeMap::new();
        while !track.is_empty() {
            tick += u64::from(read_vlq(&mut track)?);
            if *track.first()? >= 0x80 {
                running = *track.split_off_first()?;
            }
            let ch = running & 15;
            match running {
                0x80..=0x9f => {
                    let note = *track.split_off_first()? & 127;
                    let vel = *track.split_off_first()? & 127;
                    // A same-key retrigger ends the previous note at the new onset.
                    let previous = if running >= 0x90 && vel > 0 {
                        open.insert((ch, note), (tick, vel))
                    } else {
                        open.remove(&(ch, note))
                    };
                    if let Some((st, v)) = previous {
                        let dur = (tick - st).max(1) as f64 / tpq;
                        out.push((st as f64 / tpq, note, v, dur, ch));
                    }
                }
                0xa0..=0xbf | 0xe0..=0xef => {
                    track.split_off(..2)?;
                }
                0xc0..=0xdf => {
                    track.split_off_first()?;
                }
                0xff | 0xf0 | 0xf7 => {
                    let eot = running == 0xff && *track.split_off_first()? == 0x2f;
                    let len = read_vlq(&mut track)? as usize;
                    track.split_off(..len)?;
                    if eot {
                        break;
                    }
                    running = 0;
                }
                _ => return None,
            }
        }
        // End of track terminates notes whose explicit key-up is absent.
        for ((ch, note), (st, v)) in open {
            out.push((
                st as f64 / tpq,
                note,
                v,
                (tick - st).max(1) as f64 / tpq,
                ch,
            ));
        }
        end = end.max(tick);
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some((out, end.max(1) as f64 / tpq))
}

fn midi_player<L: Library>(tr: &mut Translator<'_, '_, L>, proc: Node, layer: Option<usize>) {
    let path = proc
        .attribute("Path")
        .filter(|p| !p.is_empty())
        .or_else(|| proc.attribute("File"))
        .unwrap_or_default();
    let auto_play = flag(proc, "AutoPlay");
    let loop_on = flag(proc, "Loop");
    let transpose = num(proc, "Transpose", 0.0).unwrap_or(0.0) as i32;
    let base_note = num(proc, "BaseNote", 60.0).unwrap_or(60.0) as i32;
    let mut bypassed_ch = [false; 16];
    for (ch, slot) in bypassed_ch.iter_mut().enumerate() {
        *slot = flag(proc, &format!("ChannelBypass{ch}"));
    }

    let (notes, period) = if path.is_empty() {
        (Vec::new(), 0.0)
    } else if let Some(bytes) = tr.library.processor_file(tr.program_dir, path) {
        parse_smf_notes(&bytes).unwrap_or_else(|| {
            tr.notes.add(ir::Impact::Audible, "invalid midi file", path);
            (Vec::new(), 0.0)
        })
    } else {
        tr.notes.add(ir::Impact::Audible, "missing midi file", path);
        (Vec::new(), 0.0)
    };
    let mut table = String::from("local SEQ = {");
    for &(b, k, v, d, ch) in &notes {
        if bypassed_ch.get(usize::from(ch)).copied().unwrap_or(false) {
            continue;
        }
        use std::fmt::Write;
        let _ = write!(table, "{{{b},{k},{v},{d}}},");
    }
    table.push_str("}\n");
    let preamble = layer_preamble(layer);
    let source = format!(
        r#"{preamble}{table}local generation = 0
local AUTO_PLAY, LOOP_ON, TRANSPOSE, BASE_NOTE = {auto_play}, {loop_on}, {transpose}, {base_note}
local function play_seq(shift)
  if #SEQ == 0 then return end
  local token = generation
  local function stopped()
    return token ~= generation or (not AUTO_PLAY and not isNoteHeld())
  end
  spawn(function()
    repeat
      local cur = 0
      for _, ev in ipairs(SEQ) do
        if ev[1] > cur then waitBeat(ev[1] - cur); cur = ev[1] end
        if stopped() then return end
        local n = math.max(0, math.min(127, ev[2] + TRANSPOSE + shift))
        playNote(n, ev[3], beat2ms(ev[4]), __LAYER)
      end
      if LOOP_ON then waitBeat({period} - cur) end
    until not LOOP_ON or stopped()
  end)
end
function onTransport(on)
  if not AUTO_PLAY then return end
  generation = generation + 1
  if on then play_seq(0) end
end
function onNote(e)
  if not AUTO_PLAY and #SEQ > 0 then
    play_seq(e.note - BASE_NOTE)
  else
    playNote(math.max(0, math.min(127, e.note + TRANSPOSE)), e.velocity, -1, __LAYER)
  end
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_one_loop_uses_longest_track_and_running_status() {
        // Conductor track ends at tick 192. Music track uses running status
        // with velocity zero as note-off, from tick 12 through tick 24.
        let smf = b"MThd\0\0\0\x06\0\x01\0\x02\0\x60\
                    MTrk\0\0\0\x05\x81\x40\xff\x2f\0\
                    MTrk\0\0\0\x0b\x0c\x92\x40\x64\x0c\x40\0\0\xff\x2f\0";
        assert_eq!(
            parse_smf_notes(smf),
            Some((vec![(0.125, 64, 100, 0.125, 2)], 2.0))
        );
        let mut truncated = smf.to_vec();
        truncated.pop();
        assert!(parse_smf_notes(&truncated).is_none());
    }

    #[test]
    fn same_key_retrigger_preserves_both_onsets() {
        let smf = b"MThd\0\0\0\x06\0\0\0\x01\0\x60\
                    MTrk\0\0\0\x0e\0\x90\x40\x64\x0c\x40\x50\x18\x40\0\0\xff\x2f\0";
        assert_eq!(
            parse_smf_notes(smf),
            Some((
                vec![(0.0, 64, 100, 0.125, 0), (0.125, 64, 80, 0.25, 0)],
                0.375
            ))
        );
    }

    #[test]
    fn scala_only_accepts_complete_scales_and_integer_intervals_are_ratios() {
        assert_eq!(parse_scl("scale\n2\n700.0\n2"), Some(vec![700.0, 1200.0]));
        assert!(parse_scl("scale\n1000000000\n2").is_none());
        assert!(parse_scl("scale\n1\n1/0").is_none());
    }
}
