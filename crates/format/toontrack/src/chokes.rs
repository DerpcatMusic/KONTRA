//! Chokes from a padconf's groups, as IR voice groups and `off_by` lists.
//!
//! A pad's start climbs from the pad to each group that lists it, and on
//! through that group's own parents. `RECEIVER` and `KEEPER` groups do not
//! pass a start up (their members only receive), and a `MUTE` (or `BEAT`)
//! group acts without passing it on. A `MUTE` group fades its other members;
//! a `TRANSMUTE` group, or a `DISTRIBUTION` marked `transmute`, transmutes
//! them (here: fades over its crossfade) and passes the start on. The action
//! walks down into member groups: a `SENDER` takes neither action (its
//! members only send), and `KEEPER`, `COLLECTOR` and nested `TRANSMUTE` or
//! `DISTRIBUTION` groups keep their members from a transmute. Other kinds
//! (`BUNDLE`, `RELEASER`, plain groups) pass both ways. An `inactive` group
//! does nothing (B15) `[ref]`.
//!
//! So a choke is directed: pad `a` chokes pad `b` without `b` choking `a`.
//! Each pad in a choke gets its own voice group (fading over the longest
//! choke it receives), and each receiving pad's groups list the voice groups
//! of every pad that chokes it in [`ir::Group::off_by`].

use std::collections::{BTreeMap, BTreeSet};

use kontra_ir as ir;

use crate::config::PadGroup;

/// Fade of a choke whose group names none, seconds: SD's default `MUTE`
/// fade and `TRANSMUTE` crossfade (B15) `[ref]`.
pub const DEFAULT_FADE: f64 = 0.003;

/// The voice groups chokes need.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chokes {
    pub voice_groups: Vec<ir::VoiceGroup>,
    /// Pad → index into [`Self::voice_groups`].
    pub of_pad: BTreeMap<String, usize>,
    /// Receiving pad → the voice groups whose starts choke it, sorted.
    pub off_by: BTreeMap<String, Vec<usize>>,
}

/// The pads a distribution can play or read, in order. Choke links
/// in a bundle describe what to release, not additional strikes. The
/// separate edge traversal below still follows those links.
#[must_use]
pub fn resolve(name: &str, groups: &[PadGroup], pads: &BTreeSet<String>) -> Vec<String> {
    let mut out = Vec::new();
    resolve_into(name, groups, pads, &mut out, 0);
    out
}

fn resolve_into(
    name: &str,
    groups: &[PadGroup],
    pads: &BTreeSet<String>,
    out: &mut Vec<String>,
    depth: usize,
) {
    if pads.contains(name) {
        if !out.iter().any(|p| p == name) {
            out.push(name.to_owned());
        }
    } else if depth < MAX_DEPTH
        && let Some(g) = groups.iter().find(|g| g.name == name)
        && !inactive(g)
        && !matches!(kind(g), "SENDER" | "RECEIVER" | "RELEASER")
    {
        for m in &g.members {
            resolve_into(m, groups, pads, out, depth + 1);
        }
    }
}

/// Nesting deeper than this is taken as a cycle.
const MAX_DEPTH: usize = 16;

/// What a group does to its other members when one of them starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Mute,
    Transmute,
}

fn kind(g: &PadGroup) -> &str {
    g.kind.as_deref().unwrap_or("")
}

fn inactive(g: &PadGroup) -> bool {
    g.other.iter().any(|n| n.key() == "inactive")
}

/// The action `g` takes when a member starts, if any.
fn action(g: &PadGroup) -> Option<Action> {
    match kind(g) {
        "MUTE" => Some(Action::Mute),
        "TRANSMUTE" => Some(Action::Transmute),
        "DISTRIBUTION" if g.distribution_meta.transmute => Some(Action::Transmute),
        _ => None,
    }
}

/// Whether a member's start goes on from `g` to `g`'s own parents.
fn passes_up(g: &PadGroup) -> bool {
    !matches!(kind(g), "RECEIVER" | "KEEPER" | "MUTE" | "BEAT")
}

/// Whether `action` reaches the members of `g`, a member of the acting group.
fn passes_down(g: &PadGroup, action: Action) -> bool {
    match action {
        Action::Mute => kind(g) != "SENDER",
        Action::Transmute => !matches!(
            kind(g),
            "SENDER" | "KEEPER" | "COLLECTOR" | "TRANSMUTE" | "DISTRIBUTION"
        ),
    }
}

/// Directed chokes: (sender, receiver) → the longest fade, seconds.
#[must_use]
pub fn edges(groups: &[PadGroup], pads: &BTreeSet<String>) -> BTreeMap<(String, String), f64> {
    let by_name: BTreeMap<&str, &PadGroup> = groups.iter().map(|g| (g.name.as_str(), g)).collect();
    let mut parents: BTreeMap<&str, Vec<&PadGroup>> = BTreeMap::new();
    for g in groups.iter().filter(|g| !inactive(g)) {
        for m in g.members.iter().filter(|m| **m != g.name) {
            parents.entry(m.as_str()).or_default().push(g);
        }
    }
    let mut out: BTreeMap<(String, String), f64> = BTreeMap::new();
    for pad in pads {
        // (child, group it climbs into, depth)
        let mut climb: Vec<(&str, &PadGroup, usize)> = (parents.get(pad.as_str()))
            .into_iter()
            .flatten()
            .map(|&g| (pad.as_str(), g, 0))
            .collect();
        let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
        while let Some((child, g, depth)) = climb.pop() {
            if depth > MAX_DEPTH || !seen.insert((child, g.name.as_str())) {
                continue;
            }
            if let Some(act) = action(g) {
                let fade = g.fade.or(g.crossfade).unwrap_or(DEFAULT_FADE);
                let mut receivers = BTreeSet::new();
                for m in g.members.iter().filter(|m| **m != child) {
                    reach(m, act, &by_name, pads, &mut receivers, 0);
                }
                for r in receivers.into_iter().filter(|r| r != pad) {
                    let e = out.entry((pad.clone(), r)).or_insert(fade);
                    *e = e.max(fade);
                }
            }
            if passes_up(g) {
                climb.extend(
                    (parents.get(g.name.as_str()))
                        .into_iter()
                        .flatten()
                        .map(|&p| (g.name.as_str(), p, depth + 1)),
                );
            }
        }
    }
    out
}

/// The pads `action` on member `name` reaches.
fn reach(
    name: &str,
    action: Action,
    by_name: &BTreeMap<&str, &PadGroup>,
    pads: &BTreeSet<String>,
    out: &mut BTreeSet<String>,
    depth: usize,
) {
    if pads.contains(name) {
        out.insert(name.to_owned());
    } else if depth < MAX_DEPTH
        && let Some(g) = by_name.get(name)
        && !inactive(g)
        && passes_down(g, action)
    {
        for m in g.members.iter().filter(|m| **m != g.name) {
            reach(m, action, by_name, pads, out, depth + 1);
        }
    }
}

/// Builds the voice groups and `off_by` lists for the chokes among `pads`.
#[must_use]
pub fn build(groups: &[PadGroup], pads: &BTreeSet<String>) -> Chokes {
    let edges = edges(groups, pads);
    let mut out = Chokes::default();
    let mut fade_in: BTreeMap<&str, f64> = BTreeMap::new();
    for ((a, b), &fade) in &edges {
        for p in [a, b] {
            if !out.of_pad.contains_key(p) {
                out.of_pad.insert(p.clone(), out.voice_groups.len());
                out.voice_groups.push(ir::VoiceGroup {
                    fade_ms: 0.0,
                    ..ir::VoiceGroup::DEFAULT
                });
            }
        }
        let f = fade_in.entry(b.as_str()).or_insert(0.0);
        *f = f.max(fade);
    }
    for (a, b) in edges.keys() {
        if let Some(&vg) = out.of_pad.get(a) {
            out.off_by.entry(b.clone()).or_default().push(vg);
        }
    }
    for list in out.off_by.values_mut() {
        list.sort_unstable();
        list.dedup();
    }
    for (pad, fade) in fade_in {
        if let Some(vg) = out
            .of_pad
            .get(pad)
            .and_then(|&i| out.voice_groups.get_mut(i))
        {
            vg.fade_ms = (fade * 1000.0) as f32;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Unknowns, padconf};
    use crate::text::parse;

    fn groups(text: &str) -> Vec<PadGroup> {
        padconf(&parse(text).unwrap(), &mut Unknowns::default()).groups
    }

    fn pads(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The pairs that choke as the engine plays them: `b` lists `a`'s
    /// voice group in its `off_by`.
    fn choking(c: &Chokes, all: &BTreeSet<String>) -> BTreeSet<(String, String)> {
        let mut out = BTreeSet::new();
        for a in all {
            for b in all {
                if let (Some(vg), Some(list)) = (c.of_pad.get(a), c.off_by.get(b))
                    && list.contains(vg)
                {
                    out.insert((a.clone(), b.clone()));
                }
            }
        }
        out
    }

    fn pairs(list: &[(&str, &str)]) -> BTreeSet<(String, String)> {
        list.iter()
            .map(|&(a, b)| (a.to_owned(), b.to_owned()))
            .collect()
    }

    /// Plain sides choke both ways; the oracle is the pair list written out
    /// from the group text, not derived by the walk.
    #[test]
    fn plain_sides_choke_each_other_both_ways() {
        let g = groups(
            "group BUNDLE open {\nmember R\nmember FO\n}\ngroup BUNDLE closed {\nmember MR\n}\n\
             group TRANSMUTE t {\ncrossfade 0.1\nmember open\nmember closed\n}\n\
             group MUTE m {\nfade 0.18\nmember C\nmember CM\n}\n",
        );
        let all = pads(&["R", "FO", "MR", "C", "CM", "K"]);
        let c = build(&g, &all);
        let want = pairs(&[
            ("R", "MR"),
            ("MR", "R"),
            ("FO", "MR"),
            ("MR", "FO"),
            ("C", "CM"),
            ("CM", "C"),
        ]);
        assert_eq!(choking(&c, &all), want);
        assert!(!c.of_pad.contains_key("K"));
        assert_eq!(c.voice_groups[c.of_pad["MR"]].fade_ms, 100.0);
        assert_eq!(c.voice_groups[c.of_pad["C"]].fade_ms, 180.0);
    }

    /// Directed kinds, each pair written out from its rule: a `SENDER`
    /// member chokes but is not choked, a `RECEIVER` member is choked but
    /// does not choke, a `KEEPER` member neither sends nor takes a transmute
    /// (but takes a mute), and a `RELEASER` passes both ways.
    #[test]
    fn senders_receivers_and_keepers_choke_one_way() {
        let g = groups(
            "group SENDER s {\nmember S\n}\ngroup RECEIVER r {\nmember R\n}\n\
             group KEEPER k {\nmember K\n}\ngroup RELEASER l {\nmember L\n}\n\
             group TRANSMUTE t {\nmember s\nmember r\nmember k\nmember l\nmember P\n}\n\
             group KEEPER k2 {\nmember K2\n}\ngroup MUTE m {\nmember M\nmember k2\n}\n",
        );
        let all = pads(&["S", "R", "K", "L", "P", "K2", "M"]);
        let c = build(&g, &all);
        let want = pairs(&[
            ("S", "R"),
            ("S", "L"),
            ("S", "P"),
            ("L", "R"),
            ("L", "P"),
            ("P", "R"),
            ("P", "L"),
            ("M", "K2"),
        ]);
        assert_eq!(choking(&c, &all), want);
        // A group naming no fade fades over SD's 3 ms default.
        assert!((c.voice_groups[c.of_pad["R"]].fade_ms - 3.0).abs() < 1e-4);
    }

    /// A pad in a `RELEASER` of a transmute with one partner chokes only
    /// that partner, not the other pads of the releaser, although they all
    /// share partners elsewhere (the shape of a hi-hat bell inside a pedal
    /// releaser that the old exclusive sets over-choked).
    #[test]
    fn a_shared_releaser_does_not_choke_its_own_members() {
        let g = groups(
            "group RELEASER rel {\nmember B\nmember CL\nmember O\n}\n\
             group TRANSMUTE ped {\nmember rel\nmember PL\n}\n\
             group DISTRIBUTION d {\ntransmute\nmember CL\nmember O\n}\n",
        );
        let all = pads(&["B", "CL", "O", "PL"]);
        let c = build(&g, &all);
        let got = choking(&c, &all);
        for x in ["CL", "O"] {
            assert!(
                !got.contains(&("B".to_owned(), x.to_owned())),
                "B chokes {x}"
            );
            assert!(
                !got.contains(&(x.to_owned(), "B".to_owned())),
                "{x} chokes B"
            );
        }
        assert!(got.contains(&("CL".to_owned(), "O".to_owned())));
        assert!(got.contains(&("PL".to_owned(), "B".to_owned())));
        assert!(got.contains(&("B".to_owned(), "PL".to_owned())));
    }

    #[test]
    fn a_plain_distribution_or_inactive_group_does_not_choke() {
        let g = groups("group DISTRIBUTION d {\nmember A\nmember B\n}\n");
        assert!(build(&g, &pads(&["A", "B"])).of_pad.is_empty());
        let g = groups("group DISTRIBUTION d {\ntransmute\nmember A\nmember B\n}\n");
        assert_eq!(build(&g, &pads(&["A", "B"])).of_pad.len(), 2);
        let g = groups("group MUTE m {\ninactive\nmember A\nmember B\n}\n");
        assert!(build(&g, &pads(&["A", "B"])).of_pad.is_empty());
    }
}
