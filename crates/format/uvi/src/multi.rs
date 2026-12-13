//! `.uvim` multi-part XML parsing and merging into a unified [`ir::Instrument`].

use std::path::Path;

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use crate::program::{Library, Swap};
use crate::{Error, program};

/// Resolves a `<Part ProgramPath="...">` reference into `(program_xml, folder)`.
pub(crate) type ProgramResolver<'a> = dyn Fn(&str) -> Result<(String, String), Error> + 'a;

/// Part-level routing overrides from a `<Part>` element inside a `<Multi>`.
#[derive(Clone, Copy, Debug)]
struct PartTransform {
    volume_db: f32,
    pan: f32,
    transpose: f64,
    keys: (u8, u8),
    key_fade: (u8, u8),
    velocities: (u8, u8),
    velocity_fade: (u8, u8),
    midi_channel: Option<u8>,
    bypass_insert_fx: bool,
    silent: bool,
    solo: bool,
}

impl PartTransform {
    fn from_node(part: Node) -> Self {
        let num = |name: &str, default: f64| -> f64 {
            part.attribute(name)
                .and_then(|v| v.trim().parse::<f64>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(default)
        };
        let flag = |name: &str| -> bool { num(name, 0.0) != 0.0 };
        let midi = |name: &str, default: u8| -> u8 {
            num(name, f64::from(default)).round().clamp(0.0, 127.0) as u8
        };
        let gain = num("Gain", 1.0).max(1e-6);
        let pan_law_db = match num("PanLaw", 0.0) as i32 {
            1 => -3.0,
            2 => -4.5,
            3 => -6.0,
            _ => 0.0,
        };
        let volume_db =
            kontra_law::common::DB_GAIN.inverse_f64(gain).unwrap_or(0.0) as f32 + pan_law_db;
        let restrict_key = part.attribute("RestrictKeyRange").is_none() || flag("RestrictKeyRange");
        let restrict_vel =
            part.attribute("RestrictVelocityRange").is_none() || flag("RestrictVelocityRange");
        let midi_ch = part
            .attribute("MidiChannel")
            .and_then(|v| v.trim().parse::<i32>().ok())
            .and_then(|c| (1..=16).contains(&c).then_some((c - 1) as u8));
        Self {
            volume_db,
            pan: num("Pan", 0.0).clamp(-1.0, 1.0) as f32,
            transpose: num("TransposeOctaves", 0.0) * 12.0
                + num("TransposeSemiTones", 0.0)
                + num("CoarseTune", 0.0)
                + num("FineTune", 0.0) / 100.0,
            keys: if restrict_key {
                (midi("LowKey", 0), midi("HighKey", 127))
            } else {
                (0, 127)
            },
            key_fade: (midi("LowKeyFade", 0), midi("HighKeyFade", 0)),
            velocities: if restrict_vel {
                (midi("LowVelocity", 0), midi("HighVelocity", 127))
            } else {
                (0, 127)
            },
            velocity_fade: (midi("LowVelocityFade", 0), midi("HighVelocityFade", 0)),
            midi_channel: midi_ch,
            bypass_insert_fx: flag("BypassInsertFX"),
            silent: flag("Mute") || flag("Bypass") || flag("MidiMute"),
            solo: flag("Solo"),
        }
    }
}

/// Translates a `<Multi>` element (containing `<Parts><Part>...</Part></Parts>`,
/// optional `<Synth>` wrapper, or direct `<Program>` children) into a combined [`ir::Instrument`].
pub(crate) fn translate_multi<L: Library>(
    path: &Path,
    multi: Node,
    folder: &str,
    library: &L,
    swaps: &dyn Fn(&ir::Script) -> Vec<Swap>,
    resolve_program: &ProgramResolver<'_>,
) -> Result<ir::Instrument, Error> {
    let synth_node = multi.children().find(|n| n.has_tag_name("Synth"));
    let container = synth_node.unwrap_or(multi);
    let mut wrapper_notes = Notes::default();
    if let Some(synth) = synth_node {
        program::ignored::report_element(synth, &mut wrapper_notes);
    }
    let mut part_entries: Vec<(Option<PartTransform>, Option<Node>, Option<String>)> = Vec::new();
    for parts_container in container.children().filter(|n| n.has_tag_name("Parts")) {
        for part in parts_container
            .children()
            .filter(|n| n.has_tag_name("Part"))
        {
            program::ignored::report_element(part, &mut wrapper_notes);
            let xform = PartTransform::from_node(part);
            if let Some(prog) = part.children().find(|n| n.has_tag_name("Program")) {
                part_entries.push((Some(xform), Some(prog), None));
            } else if let Some(prog_path) = part
                .attribute("ProgramPath")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                part_entries.push((Some(xform), None, Some(prog_path.to_owned())));
            }
        }
    }
    if part_entries.is_empty() {
        for part in container.children().filter(|n| n.has_tag_name("Part")) {
            program::ignored::report_element(part, &mut wrapper_notes);
            let xform = PartTransform::from_node(part);
            if let Some(prog) = part.children().find(|n| n.has_tag_name("Program")) {
                part_entries.push((Some(xform), Some(prog), None));
            } else if let Some(prog_path) = part
                .attribute("ProgramPath")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                part_entries.push((Some(xform), None, Some(prog_path.to_owned())));
            }
        }
    }
    if part_entries.is_empty() {
        for prog in container.children().filter(|n| n.has_tag_name("Program")) {
            part_entries.push((None, Some(prog), None));
        }
    }
    if part_entries.is_empty() {
        return Err(Error::new(
            path,
            "multi XML",
            "Multi contains no Part or Program elements",
        ));
    }

    let any_solo = part_entries
        .iter()
        .any(|(xf, _, _)| xf.is_some_and(|x| x.solo));
    let mut translated_parts = Vec::with_capacity(part_entries.len());
    for (xform, inline_prog, ext_path) in part_entries {
        let mut inst = if let Some(prog_node) = inline_prog {
            let unfinished = program::unfinished(prog_node, folder, library)
                .map_err(|e| Error::new(path, "multi part", e))?;
            unfinished.finish(swaps)
        } else if let Some(prog_path) = ext_path {
            let (part_folder, text) = resolve_program(&prog_path)?;
            let doc = uvi_file::parse_program_xml(&text)
                .map_err(|e| Error::new(path, "multi part XML", format!("{e:#}")))?;
            let root = doc.root_element();
            let prog_node = if root.has_tag_name("Program") {
                root
            } else {
                root.children()
                    .find(|n| n.has_tag_name("Program"))
                    .ok_or_else(|| {
                        Error::new(path, "multi part XML", "referenced file has no Program")
                    })?
            };
            let unfinished = program::unfinished(prog_node, &part_folder, library)
                .map_err(|e| Error::new(path, "multi part", e))?;
            drop(doc);
            unfinished.finish(swaps)
        } else {
            continue;
        };
        if let Some(mut xform) = xform {
            if any_solo && !xform.solo {
                xform.silent = true;
            }
            apply_part_transform(&mut inst, xform);
        }
        translated_parts.push(inst);
    }

    if translated_parts.is_empty() {
        return Err(Error::new(path, "multi XML", "Multi has no loadable parts"));
    }

    let multi_name = multi
        .attribute("DisplayName")
        .or_else(|| multi.attribute("Name"))
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mut merged = if translated_parts.len() == 1 {
        translated_parts.remove(0)
    } else {
        merge_parts(translated_parts)
    };
    if let Some(synth) = synth_node {
        apply_part_transform(&mut merged, PartTransform::from_node(synth));
    }
    merged.diagnostics.extend(wrapper_notes.finish());
    if let Some(name) = multi_name {
        merged.name = name;
    }
    merged.source_path = std::path::absolute(path).ok();
    Ok(merged)
}

fn apply_part_transform(inst: &mut ir::Instrument, xform: PartTransform) {
    let has_buses = inst.buses.len() > 1;
    if xform.silent {
        for g in &mut inst.groups {
            g.volume_db = -200.0;
            if inst.scripts.is_empty() {
                g.muted = true;
            }
        }
        for b in inst.buses.iter_mut().skip(1) {
            if b.to_main {
                b.volume_db = -200.0;
            }
        }
    } else {
        if has_buses {
            for b in inst.buses.iter_mut().skip(1) {
                if b.to_main {
                    b.volume_db += xform.volume_db;
                    b.pan = (b.pan + xform.pan).clamp(-1.0, 1.0);
                }
            }
        }
        for g in &mut inst.groups {
            if !has_buses || g.bus == 0 {
                g.volume_db += xform.volume_db;
                g.pan = (g.pan + xform.pan).clamp(-1.0, 1.0);
            }
            g.tune += xform.transpose;
        }
    }
    if xform.bypass_insert_fx {
        inst.inserts.clear();
    }
    if let Some(ch) = xform.midi_channel {
        for g in &mut inst.groups {
            g.set_midi_channel(Some(ch));
        }
    }
    if xform.keys != (0, 127)
        || xform.velocities != (0, 127)
        || xform.key_fade != (0, 0)
        || xform.velocity_fade != (0, 0)
    {
        for g in &mut inst.groups {
            g.zones.retain_mut(|z| {
                let lo = (*z.keys.start()).max(xform.keys.0);
                let hi = (*z.keys.end()).min(xform.keys.1);
                let vlo = (*z.velocities.start()).max(xform.velocities.0);
                let vhi = (*z.velocities.end()).min(xform.velocities.1);
                if lo <= hi && vlo <= vhi {
                    z.keys = lo..=hi;
                    z.velocities = vlo..=vhi;
                    z.key_fade = (
                        z.key_fade.0.max(xform.key_fade.0),
                        z.key_fade.1.max(xform.key_fade.1),
                    );
                    z.velocity_fade = (
                        z.velocity_fade.0.max(xform.velocity_fade.0),
                        z.velocity_fade.1.max(xform.velocity_fade.1),
                    );
                    true
                } else {
                    false
                }
            });
        }
    }
}

fn rebase_effect_impulses(effect: &mut ir::Effect, impulse_offset: u16) {
    if let ir::EffectKind::Convolution { impulse } = &mut effect.kind {
        *impulse = impulse.saturating_add(impulse_offset);
    }
}

fn merge_parts(parts: Vec<ir::Instrument>) -> ir::Instrument {
    let mut merged = ir::Instrument {
        buses: vec![ir::Bus::new("Main")],
        steal_whole_groups: true,
        ..ir::Instrument::DEFAULT
    };
    let mut total_voices = 0u32;

    for mut part in parts {
        total_voices = total_voices.saturating_add(u32::from(part.voices));
        if merged.output == ir::Output::UNITY && part.output != ir::Output::UNITY {
            merged.output = part.output;
        }

        let sample_offset = merged.samples.len();
        let group_offset = merged.groups.len();
        let vg_offset = merged.voice_groups.len();
        let impulse_offset = u16::try_from(merged.impulses.len()).unwrap_or(u16::MAX);
        // Bus 0 is shared Main; part buses `1..` start at `bus_base`.
        let bus_base = merged.buses.len();
        let bus_shift = bus_base.saturating_sub(1);

        let map_bus = |b: usize| if b == 0 { 0 } else { b + bus_shift };

        // If this part has program-level inserts, isolate them on a dedicated
        // post-part bus so part 1's inserts do not process part 2's audio.
        let has_part_inserts = part.inserts.iter().any(Option::is_some);
        let mut part_buses: Vec<ir::Bus> = if part.buses.len() > 1 {
            part.buses.drain(1..).collect()
        } else {
            Vec::new()
        };
        for b in &mut part_buses {
            for s in &mut b.sends {
                s.bus = map_bus(s.bus);
            }
            for eff in b.inserts.iter_mut().flatten() {
                rebase_effect_impulses(eff, impulse_offset);
            }
        }

        let part_out_bus = if has_part_inserts {
            let idx = bus_base + part_buses.len();
            for b in &mut part_buses {
                if b.to_main {
                    b.to_main = false;
                    b.sends.push(ir::BusSend {
                        bus: idx,
                        level: 1.0,
                        post_fader: true,
                        ..ir::BusSend::DEFAULT
                    });
                }
            }
            let mut out_bus = ir::Bus::new(format!("PartInserts {}", part.name));
            out_bus.inserts = std::mem::take(&mut part.inserts);
            for eff in out_bus.inserts.iter_mut().flatten() {
                rebase_effect_impulses(eff, impulse_offset);
            }
            part_buses.push(out_bus);
            Some(idx)
        } else {
            None
        };

        merged.buses.extend(part_buses);

        for mut g in part.groups {
            g.bus = if g.bus == 0 {
                part_out_bus.unwrap_or(0)
            } else {
                map_bus(g.bus)
            };
            if let Some(vg) = &mut g.voice_group {
                *vg += vg_offset;
            }
            for off in &mut g.off_by {
                *off += vg_offset;
            }
            for (_, rule) in &mut g.start {
                if let ir::StartRule::Recent { group, .. } = rule {
                    *group += group_offset;
                }
            }
            for eff in g.inserts.iter_mut().flatten() {
                rebase_effect_impulses(eff, impulse_offset);
            }
            for z in &mut g.zones {
                z.sample += sample_offset;
            }
            if let Some(s) = g
                .generator
                .as_mut()
                .and_then(ir::Generator::sample_index_mut)
            {
                *s += sample_offset;
            }
            merged.groups.push(g);
        }

        for (rack, slot, model) in part.slot_models {
            let rebased = match rack {
                ir::RackAt::Group(g) => ir::RackAt::Group(g + group_offset as u32),
                ir::RackAt::Bus(b) => {
                    let Ok(b) = u8::try_from(map_bus(usize::from(b))) else {
                        continue;
                    };
                    ir::RackAt::Bus(b)
                }
                ir::RackAt::Inserts => match part_out_bus.and_then(|b| u8::try_from(b).ok()) {
                    Some(b) => ir::RackAt::Bus(b),
                    None => ir::RackAt::Inserts,
                },
                other => other,
            };
            merged.slot_models.push((rebased, slot, model));
        }

        merged.samples.extend(part.samples);
        merged.impulses.extend(part.impulses);
        merged.responses.extend(part.responses);
        merged.voice_groups.extend(part.voice_groups);
        merged.scripts.extend(part.scripts);
        merged.diagnostics.extend(part.diagnostics);
    }

    if total_voices > 0 {
        merged.voices = u16::try_from(total_voices).unwrap_or(u16::MAX);
    }
    merged.diagnostics.extend(ir::validate(&merged));
    merged
}
