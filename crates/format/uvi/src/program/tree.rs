//! The program tree as the Lua module scripts read.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use roxmltree::{Node, NodeId};

use super::modulation::Slot;
use super::routing::Fx;
use super::{Library, Translator, flag, matrix, num};

type Copies = HashMap<(NodeId, Slot), Vec<(usize, i32)>>;

impl<L: Library> Translator<'_, '_, L> {
    /// The program tree as a Lua module for the script runtime: each element's
    /// attributes as `params`, its children by container (`layers`,
    /// `keygroups`, `inserts`, ...), each keygroup's engine group (0-based),
    /// the connections the engine carries (`links`, places in the program's
    /// `connections` of `{Source, Destination, Ratio, route key, amount per
    /// unit of Ratio, Bypass}`; the route is named `#key`; one it does not
    /// carry, ahead of one it does, holds its place with key −1),
    /// and the program-wide dB and pan every group adds to its layer's and
    /// keygroup's.
    pub(super) fn tree(&self) -> String {
        // One `{Source, Destination, Ratio, key, unit, Bypass}` per route and
        // source; a place holder per source, destination and ratio.
        let mut links = HashMap::new();
        let mut shared: Vec<String> = Vec::new();
        let mut index = HashMap::new();
        let lists = self
            .program
            .descendants()
            .filter(|n| n.has_tag_name("Connections"))
            .filter(|n| {
                n.parent()
                    .is_some_and(|o| !o.has_tag_name("SignalConnection"))
            });
        for list in lists {
            let list: Vec<_> = list.children().filter(Node::is_element).collect();
            let Some(last) = list.iter().rposition(|c| self.routed.contains_key(&c.id())) else {
                continue;
            };
            for c in list.into_iter().take(last + 1) {
                let key = self.routed.get(&c.id()).map_or(-1, |&k| k as i64);
                let source = c.attribute("Source").unwrap_or_default();
                let destination = c.attribute("Destination").unwrap_or_default();
                let ratio = c
                    .attribute("Ratio")
                    .and_then(|r| r.trim().parse::<f64>().ok())
                    .unwrap_or(0.0);
                let place = (key < 0).then(|| (destination, ratio.to_bits()));
                let n = *index.entry((key, source, place)).or_insert_with(|| {
                    shared.push(format!(
                        "{{{},{},{ratio},{key},{},{}}}",
                        lua_string(source),
                        lua_string(destination),
                        usize::try_from(key)
                            .ok()
                            .and_then(|k| self.units.get(&k))
                            .copied()
                            .unwrap_or(1.0),
                        flag(c, "Bypass"),
                    ));
                    shared.len()
                });
                links.insert(c.id(), n);
            }
        }
        // The insert attribute-to-knob-index maps, shared: `{[name]=knob_idx, ...}`.
        let mut out = String::from("local K={");
        for set in &self.knob_sets {
            out.push('{');
            for (name, idx) in set {
                out.push_str(&format!("[{}]={idx},", lua_string(name)));
            }
            out.push_str("},");
        }
        out.push_str("}\nreturn ");
        // Invert the group index once. Looking through every routed slot
        // twice per XML element is quadratic on layered programs.
        let splits: HashMap<_, _> = self
            .made
            .values()
            .filter(|range| range.len() > 1)
            .filter_map(|r| Some((r.start, self.out.groups.get(r.clone())?.split_first()?)))
            .collect();
        let mut copies = Copies::new();
        for (&(first, node, kind), &slot) in &self.slots {
            let (key, index) = match kind {
                Slot::Amp => (Slot::Envelope, -1),
                Slot::Envelope | Slot::Lfo => (kind, i32::from(slot)),
                _ => continue,
            };
            let targets = copies.entry((node, key)).or_default();
            targets.push((first, index));
            let Some(&(base, siblings)) = splits.get(&first) else {
                continue;
            };
            fn same<T: PartialEq>(a: &[T], b: &[T], i: usize) -> bool {
                a.get(i).is_some_and(|v| Some(v) == b.get(i))
            }
            let i = usize::from(slot);
            for (group, copy) in (first + 1..).zip(siblings) {
                // Later oscillators can add sources after a sibling was cloned.
                let inherited = match kind {
                    Slot::Envelope => same(&copy.envelopes, &base.envelopes, i),
                    Slot::Lfo => same(&copy.lfos, &base.lfos, i),
                    _ => true,
                };
                if inherited {
                    targets.push((group, index));
                }
            }
        }
        for entries in copies.values_mut() {
            entries.sort_unstable();
        }
        self.lua_node(self.program, &links, &copies, &mut out);
        // Close the program's table with what only it carries.
        out.pop();
        out.push_str(&format!(
            ",db={},pan={},connections={{{}}}}}",
            self.base.volume_db,
            self.base.pan,
            shared.join(",")
        ));
        out
    }

    fn lua_node(
        &self,
        node: Node,
        links: &HashMap<NodeId, usize>,
        copies: &Copies,
        out: &mut String,
    ) {
        out.push_str("{kind=");
        out.push_str(&lua_string(node.tag_name().name()));
        out.push_str(",params={");
        for a in node.attributes() {
            out.push('[');
            push_lua_string(out, a.name());
            out.push_str("]=");
            push_lua_string(out, a.value());
            out.push(',');
        }
        out.push('}');
        if let Some(groups) = self.made.get(&node.id()) {
            out.push_str(&format!(",group={}", groups.start));
            if groups.len() > 1 {
                // A stack may span groups, or contribute several zones to one.
                let mut owners = BTreeMap::<_, BTreeSet<_>>::new();
                for (&slot, _) in self.empty_players.get(&groups.start).into_iter().flatten() {
                    owners.entry(slot).or_default().insert(groups.start);
                }
                for id in groups.clone() {
                    for zone in self.out.groups.get(id).into_iter().flat_map(|g| &g.zones) {
                        owners.entry(zone.slot).or_default().insert(id);
                    }
                }
                out.push_str(&format!(",group_last={},osc_groups={{", groups.end - 1));
                for (slot, ids) in owners {
                    out.push_str(&format!("[{slot}]={{"));
                    for id in ids {
                        out.push_str(&format!("{id},"));
                    }
                    out.push_str("},");
                }
                out.push('}');
            }
        }
        if let Some(bus) = self.bus_of.get(&node.id()) {
            out.push_str(&format!(",bus={bus}"));
        }
        if let Some(dry) = self.dry_of.get(&node.id()) {
            out.push_str(&format!(",dry={dry}"));
        }
        if let Some((chains, direct)) = self.rack_mix_of.get(&node.id()) {
            out.push_str(&format!(",rack_mix={{{chains},{direct}}}"));
        }
        if let Some((bus, slots)) = self.routed_knobs.get(&node.id()) {
            out.push_str(&format!(",routed_knobs={{{bus}"));
            for &(slot, set) in slots {
                out.push_str(&format!(",{{{slot},K[{}]}}", set + 1));
            }
            out.push('}');
        }
        // An insert's effect: `{0 keygroup's voices | 1 bus | 2 program, group
        // or bus, slot}`.
        let fx = self.fx_of.get(&node.id()).and_then(|&fx| match fx {
            Fx::Voice(kg, slot) => Some((0, self.made.get(&kg)?.start, slot)),
            Fx::Bus(bus, slot) => Some((1, bus, slot)),
            Fx::Instrument(slot) => Some((2, 0, slot)),
        });
        if let Some((at, index, slot)) = fx {
            out.push_str(&format!(",fx={{{at},{index},{slot}}}"));
            // What its numbers move: one of the shared sets ([`Self::tree`]).
            if let Some(set) = self.knobs_of.get(&node.id()) {
                out.push_str(&format!(",knobs=K[{}]", set + 1));
            }
            // A sampled reverb's numbers that prepare its response again
            // (`ImpulseKnob` codes): `Time` the share of it kept (Falcon
            // manual: "the duration of the wet signal, specified as a
            // percentage of the impulse response's duration"), `PreDelay` ms.
            if node.has_tag_name("SampledReverb") {
                out.push_str(",impulse={Time=1,PreDelay=2}");
            }
        }
        // A layer a script switches: `{voice group, glide scope, own note
        // limit}` (program.rs `layer_polyphony`).
        if let Some((vg, scope, notes)) = self.lines.get(&node.id()) {
            out.push_str(&format!(",line={{{vg},{scope},{notes}}}"));
        }
        // The envelope or LFO copies a script sets: `env`/`lfo` = `{tag,
        // {group, index}, ...}`, envelope −1 a group's amplitude one.
        for (key, kind) in [("env", Slot::Envelope), ("lfo", Slot::Lfo)] {
            let Some(at) = copies.get(&(node.id(), kind)).filter(|at| !at.is_empty()) else {
                continue;
            };
            let tag = lua_string(node.tag_name().name());
            out.push_str(&format!(",{key}={{{tag}"));
            for (g, i) in at {
                out.push_str(&format!(",{{{g},{i}}}"));
            }
            if num(node, "WaveFormType", 0.0).is_ok_and(|w| w == 9.0) {
                out.push_str(",fixed=true");
            }
            out.push('}');
        }
        if let Some(id) = matrix::live_macro(self.program, node) {
            let channel = kontra_ir::Source::Macro(id)
                .script_channel()
                .unwrap_or_default();
            out.push_str(&format!(",mod={channel}"));
        }
        // The connections a route carries: their places in `connections`.
        let linked: Vec<String> = node
            .children()
            .filter(|c| c.has_tag_name("Connections"))
            .flat_map(|c| c.children())
            .filter_map(|c| links.get(&c.id()).map(usize::to_string))
            .collect();
        if !linked.is_empty() {
            out.push_str(&format!(",links={{{}}}", linked.join(",")));
        }
        for container in node.children().filter(Node::is_element) {
            let Some(key) = CONTAINERS
                .iter()
                .find(|(tag, _)| container.has_tag_name(*tag))
                .map(|(_, key)| key)
            else {
                continue;
            };
            out.push_str(&format!(",{key}={{"));
            for child in container.children().filter(Node::is_element) {
                self.lua_node(child, links, copies, out);
                out.push(',');
            }
            out.push('}');
        }
        out.push('}');
    }
}

/// XML containers as the script API names their lists.
const CONTAINERS: [(&str, &str); 9] = [
    ("Layers", "layers"),
    ("Keygroups", "keygroups"),
    ("Inserts", "inserts"),
    ("Auxs", "auxs"),
    // An effect rack's chains are its auxs to scripts.
    ("Chains", "auxs"),
    ("Oscillators", "oscillators"),
    ("ControlSignalSources", "modulations"),
    ("EventProcessors", "eventProcessors"),
    ("BusRouters", "busRouters"),
];

/// `text` as a Lua string literal.
fn lua_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    push_lua_string(&mut out, text);
    out
}

fn push_lua_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
}
