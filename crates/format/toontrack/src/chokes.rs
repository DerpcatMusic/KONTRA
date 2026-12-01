//! Chokes from a padconf's groups, as IR voice groups.
//!
//! A `MUTE` or `TRANSMUTE` group, or a `DISTRIBUTION` marked `transmute`,
//! lists sides (pads, or groups of pads): a pad starting fades the voices of
//! the pads on the group's other sides. Other kinds (`SENDER`, `RELEASER`,
//! `BUNDLE`, `KEEPER`, …) only gather pads.
//!
//! The IR gives each group one voice group, and a voice group one exclusive
//! set: starting a voice fades the voices of the set's other voice groups.
//! So pads that choke each other are split into classes (pads with the same
//! choke partners never choke each other), each class a voice group, each
//! connected set of pads one exclusive set. Where the library's graph is not
//! that shape, more pairs choke than it says; [`Chokes::extra_pairs`] counts
//! them and the translator reports it.

use std::collections::{BTreeMap, BTreeSet};

use kontra_ir as ir;

use crate::config::PadGroup;

/// Fade of a choke whose group names none, seconds.
pub const DEFAULT_FADE: f64 = 0.02;

/// The voice groups chokes need.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chokes {
    pub voice_groups: Vec<ir::VoiceGroup>,
    /// Pad → index into [`Self::voice_groups`].
    pub of_pad: BTreeMap<String, usize>,
    /// Pad pairs that choke here but not in the library.
    pub extra_pairs: usize,
}

/// The pads `name` stands for (a pad of `pads`, or a group's members), in order.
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
    } else if depth < 16
        && let Some(g) = groups.iter().find(|g| g.name == name)
    {
        for m in &g.members {
            resolve_into(m, groups, pads, out, depth + 1);
        }
    }
}

/// Whether `g` chokes across its sides.
// verify vs RE facts: which group kinds choke.
#[must_use]
pub fn chokes(g: &PadGroup) -> bool {
    match g.kind.as_deref() {
        Some("MUTE" | "TRANSMUTE") => true,
        Some("DISTRIBUTION") => g.other.iter().any(|n| n.key() == "transmute"),
        _ => false,
    }
}

/// Builds the voice groups for the chokes among `pads`.
#[must_use]
pub fn build(groups: &[PadGroup], pads: &BTreeSet<String>) -> Chokes {
    // Edges between pads, with the longest fade any group gives them.
    let mut edges: BTreeMap<(String, String), f64> = BTreeMap::new();
    for g in groups.iter().filter(|g| chokes(g)) {
        let fade = g.fade.or(g.crossfade).unwrap_or(DEFAULT_FADE);
        let sides: Vec<Vec<String>> = g
            .members
            .iter()
            .map(|m| resolve(m, groups, pads))
            .filter(|s| !s.is_empty())
            .collect();
        for (i, a) in sides.iter().enumerate() {
            for b in sides.iter().skip(i + 1) {
                for x in a {
                    for y in b.iter().filter(|y| *y != x) {
                        let key = if x < y {
                            (x.clone(), y.clone())
                        } else {
                            (y.clone(), x.clone())
                        };
                        let e = edges.entry(key).or_insert(fade);
                        *e = e.max(fade);
                    }
                }
            }
        }
    }
    let mut partners: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (a, b) in edges.keys() {
        partners.entry(a).or_default().insert(b);
        partners.entry(b).or_default().insert(a);
    }
    // Connected sets, by flood fill over partners.
    let mut set_of: BTreeMap<&str, usize> = BTreeMap::new();
    let mut sets = 0usize;
    for &start in partners.keys() {
        if set_of.contains_key(start) {
            continue;
        }
        let mut stack = vec![start];
        while let Some(p) = stack.pop() {
            if set_of.insert(p, sets).is_none() {
                stack.extend(partners.get(p).into_iter().flatten().copied());
            }
        }
        sets += 1;
    }
    // Classes: same set, same partners.
    let mut class_of: BTreeMap<(usize, Vec<&str>), usize> = BTreeMap::new();
    let mut out = Chokes::default();
    for (&pad, ps) in &partners {
        let set = set_of.get(pad).copied().unwrap_or(0);
        let key = (set, ps.iter().copied().collect::<Vec<_>>());
        let next = class_of.len();
        let class = *class_of.entry(key).or_insert(next);
        if class == out.voice_groups.len() {
            out.voice_groups.push(ir::VoiceGroup {
                exclusive: u8::try_from(set).ok(),
                fade_ms: 0.0,
                ..ir::VoiceGroup::DEFAULT
            });
        }
        let fade = ps
            .iter()
            .filter_map(|q| {
                let key = if pad < *q { (pad, *q) } else { (*q, pad) };
                edges.get(&(key.0.to_owned(), key.1.to_owned()))
            })
            .fold(0.0f64, |a, &b| a.max(b));
        if let Some(vg) = out.voice_groups.get_mut(class) {
            vg.fade_ms = vg.fade_ms.max((fade * 1000.0) as f32);
        }
        out.of_pad.insert(pad.to_owned(), class);
    }
    // Pairs that now choke (same set, different class) without an edge.
    let pads_in: Vec<&str> = partners.keys().copied().collect();
    for (i, a) in pads_in.iter().enumerate() {
        for b in pads_in.iter().skip(i + 1) {
            let same_set = set_of.get(a) == set_of.get(b);
            let differ = out.of_pad.get(*a) != out.of_pad.get(*b);
            let edge = partners.get(a).is_some_and(|p| p.contains(b));
            out.extra_pairs += usize::from(same_set && differ && !edge);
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

    /// Two pads choke exactly when the library gives them an edge (oracle:
    /// the group sides, checked pair by pair against the voice groups the
    /// engine will use: same exclusive set, different voice group).
    #[test]
    fn choking_pairs_match_the_sides_when_the_graph_is_multipartite() {
        let g = groups(
            "group BUNDLE open {\nmember R\nmember FO\n}\ngroup BUNDLE closed {\nmember MR\n}\n\
             group TRANSMUTE t {\ncrossfade 0.1\nmember open\nmember closed\n}\n\
             group MUTE m {\nfade 0.18\nmember C\nmember CM\n}\n",
        );
        let all = pads(&["R", "FO", "MR", "C", "CM", "K"]);
        let c = build(&g, &all);
        let choke = |a: &str, b: &str| {
            let (Some(&x), Some(&y)) = (c.of_pad.get(a), c.of_pad.get(b)) else {
                return false;
            };
            x != y && c.voice_groups[x].exclusive == c.voice_groups[y].exclusive
        };
        let want = [("R", "MR"), ("FO", "MR"), ("C", "CM")];
        for a in &all {
            for b in &all {
                let edge = want
                    .iter()
                    .any(|&(x, y)| (x == a && y == b) || (x == b && y == a));
                assert_eq!(choke(a, b), edge, "{a} {b}");
            }
        }
        assert_eq!(c.extra_pairs, 0);
        assert!(!c.of_pad.contains_key("K"));
        assert_eq!(c.voice_groups[c.of_pad["MR"]].fade_ms, 100.0);
        assert_eq!(c.voice_groups[c.of_pad["C"]].fade_ms, 180.0);
    }

    #[test]
    fn a_non_multipartite_graph_over_chokes_and_counts_it() {
        // A path A–B–C–D: every pad has its own partners, so all four are
        // classes of one set and A–C, A–D, B–D choke too.
        let g = groups(
            "group MUTE x {\nmember A\nmember B\n}\ngroup MUTE y {\nmember B\nmember C\n}\n\
             group MUTE z {\nmember C\nmember D\n}\n",
        );
        let c = build(&g, &pads(&["A", "B", "C", "D"]));
        let classes: BTreeSet<usize> = c.of_pad.values().copied().collect();
        assert_eq!(classes.len(), 4);
        assert_eq!(c.extra_pairs, 3);
        // A star (B against A and C) is multipartite: A and C share a class.
        let star = groups(
            "group MUTE x {\nmember A\nmember B\n}\ngroup MUTE y {\nmember B\nmember C\n}\n",
        );
        let s = build(&star, &pads(&["A", "B", "C"]));
        assert_eq!(s.of_pad["A"], s.of_pad["C"]);
        assert_eq!(s.extra_pairs, 0);
    }

    #[test]
    fn a_plain_distribution_does_not_choke() {
        let g = groups("group DISTRIBUTION d {\nmember A\nmember B\n}\n");
        assert!(build(&g, &pads(&["A", "B"])).of_pad.is_empty());
        let g = groups("group DISTRIBUTION d {\ntransmute\nmember A\nmember B\n}\n");
        assert_eq!(build(&g, &pads(&["A", "B"])).of_pad.len(), 2);
    }
}
