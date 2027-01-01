//! What a program's script does as it loads, carried into the model. A UVI
//! program may hold template samples that its script replaces when it loads
//! (`loadSample` from `onLoad`); the caller runs the script once and hands
//! back the samples it loaded, which go on their oscillators' zones here.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use kontra_format::Notes;
use kontra_ir as ir;

use super::{Library, Sampled, lookup, sample_entry};

/// A sample a script puts on an oscillator as the program loads: the engine
/// group of the oscillator's keygroup, the oscillator's slot there, the path
/// the script names (relative to the script) and the base note it set.
#[derive(Clone, Debug, PartialEq)]
pub struct Swap {
    pub group: u32,
    pub slot: u16,
    pub path: String,
    pub root: Option<u8>,
}

/// A program translated but for its scripts' load pass: the model and what
/// the pass needs to put samples on it, without the program's document (a
/// big program's DOM would otherwise stay resident while the pass builds a
/// whole script state).
pub(crate) struct Unfinished<'a, L> {
    pub(super) program_dir: &'a str,
    pub(super) library: &'a L,
    pub(super) out: ir::Instrument,
    pub(super) notes: Notes,
    pub(super) samples: HashMap<(PathBuf, u64), usize>,
    pub(super) lookups: HashMap<String, Result<super::Sampled, String>>,
    pub(super) script_dirs: Vec<String>,
    /// Group and oscillator slots with authored playback geometry.
    pub(super) playback_overrides: HashSet<(usize, u16)>,
    /// Authored zones waiting for a script to supply the sample.
    pub(super) empty_players: HashMap<usize, HashMap<u16, ir::Zone>>,
}

impl<L: Library> Unfinished<'_, L> {
    /// Runs each script's load through `swaps`, puts the samples it loads on
    /// the zones of their oscillators, and closes the diagnostics.
    pub(crate) fn finish(mut self, swaps: &dyn Fn(&ir::Script) -> Vec<Swap>) -> ir::Instrument {
        self.swap_samples(swaps);
        self.out.diagnostics = self.notes.finish();
        self.out.diagnostics.extend(ir::validate(&self.out));
        self.out
    }

    fn swap_samples(&mut self, swaps: &dyn Fn(&ir::Script) -> Vec<Swap>) {
        for (script, dir) in self.out.scripts.iter().zip(&self.script_dirs) {
            let mut loaded = 0usize;
            let mut missing: Vec<(bool, String)> = Vec::new();
            for swap in swaps(script) {
                let path = resolve_script_sample_path(self.program_dir, dir, &swap.path);
                let Sampled { sample, loops } =
                    match lookup(&mut self.lookups, self.library, self.program_dir, &path) {
                        Ok(sampled) => sampled,
                        Err(e) => {
                            let has_fallback = self
                                .out
                                .groups
                                .get(swap.group as usize)
                                .is_some_and(|g| g.zones.iter().any(|z| z.slot == swap.slot));
                            missing.push((has_fallback, e));
                            continue;
                        }
                    };
                loaded += 1;
                let frames = sample.frames;
                let index = sample_entry(&mut self.samples, &mut self.out.samples, sample);
                let group_index = swap.group as usize;
                let has_options = self.playback_overrides.contains(&(group_index, swap.slot));
                let Some(group) = self.out.groups.get_mut(group_index) else {
                    continue;
                };
                if let Some(zone) = self
                    .empty_players
                    .get_mut(&group_index)
                    .and_then(|m| m.remove(&swap.slot))
                {
                    group.zones.push(zone);
                }
                for zone in group.zones.iter_mut().filter(|z| z.slot == swap.slot) {
                    zone.sample = index;
                    zone.start = 0;
                    zone.end = frames;
                    if has_options {
                        zone.loops.clear();
                    } else {
                        zone.loops.clone_from(&loops);
                    }
                    zone.root = swap.root.unwrap_or(zone.root);
                }
            }
            for (has_fallback, err) in missing {
                // A bank missing one sample of a set the script loads: UVI's
                // load fails for that key alone (`success = false`) and the
                // oscillator keeps its saved sample, as here.
                let impact = if loaded > 0 && has_fallback {
                    ir::Impact::Audible
                } else {
                    ir::Impact::Broken
                };
                self.notes.add(impact, "script sample", err);
            }
        }
    }
}

/// Lexically resolves a script `loadSample` `swap_path` relative to `script_dir`
/// (which itself may be bank-rooted via `$/`/`/` or relative to `program_dir`),
/// collapsing `.` and `..` segments without escaping the UFS archive root.
pub(super) fn resolve_script_sample_path(
    program_dir: &str,
    script_dir: &str,
    swap_path: &str,
) -> String {
    let strip = |raw: &str| {
        let s = raw.trim().replace(['\\', '|'], "/");
        match s.strip_prefix('$').or_else(|| s.strip_prefix('/')) {
            Some(r) => (true, r.trim_start_matches('/').to_owned()),
            None => (false, s),
        }
    };
    let (swap_root, swap) = strip(swap_path);
    let combined = if swap_root {
        swap
    } else {
        match strip(script_dir) {
            (true, dir) | (false, dir) if program_dir.is_empty() => format!("{dir}/{swap}"),
            (true, dir) => format!("{dir}/{swap}"),
            (false, dir) => format!("{program_dir}/{dir}/{swap}"),
        }
    };
    let norm = crate::bank::normalize(&combined);
    if norm.is_empty() {
        norm
    } else {
        format!("$/{norm}")
    }
}

/// The JSON a script saved (`onSave`) as a Lua module returning the same
/// value: arrays and objects become tables, `null` nil.
pub(super) fn lua_literal(json: &str) -> String {
    let mut out = String::from("return ");
    let mut chars = json.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut text = String::from('"');
                while let Some(c) = chars.next() {
                    match c {
                        '\\' if chars.peek() == Some(&'u') => {
                            chars.next();
                            let hex: String = chars.by_ref().take(4).collect();
                            text.push_str(&format!("\\u{{{hex}}}"));
                        }
                        // JSON's `\/` is not a Lua escape.
                        '\\' if chars.peek() == Some(&'/') => {
                            text.extend(chars.next());
                        }
                        '\\' => {
                            text.push(c);
                            text.extend(chars.next());
                        }
                        '"' => break,
                        _ => text.push(c),
                    }
                }
                text.push('"');
                while chars.peek().is_some_and(|c| c.is_whitespace()) {
                    chars.next();
                }
                // A key: `"name":` becomes `["name"]=`.
                if chars.peek() == Some(&':') {
                    chars.next();
                    out.push_str(&format!("[{text}]="));
                } else {
                    out.push_str(&text);
                }
            }
            '[' => out.push('{'),
            ']' => out.push('}'),
            // Outside strings an `n` starts `null`.
            'n' => {
                chars.by_ref().take(3).for_each(drop);
                out.push_str("nil");
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{lua_literal, resolve_script_sample_path};

    #[test]
    fn saved_json_becomes_a_lua_table() {
        assert_eq!(
            lua_literal(r#"[{"loadedLayer":"A\/B \"x\""},{"n":1.5,"u":"\u00e9"},null]"#),
            r#"return {{["loadedLayer"]="A/B \"x\""},{["n"]=1.5,["u"]="\u{00e9}"},nil}"#
        );
    }

    #[test]
    fn script_sample_paths_collapse_dot_dot_without_escaping_archive_root() {
        assert_eq!(
            resolve_script_sample_path(
                "Presets/00 Orchestra/05 FX",
                "./../../../Scripts",
                "./../Samples/Orchestral FX/FX Riser Cluster Fast/FX Riser Cluster Fast-C2.wav",
            ),
            "$/Samples/Orchestral FX/FX Riser Cluster Fast/FX Riser Cluster Fast-C2.wav"
        );
        assert_eq!(
            resolve_script_sample_path(
                "Presets",
                "./../../../../Scripts",
                "../../../../../../Samples/a.wav",
            ),
            "$/Samples/a.wav"
        );
        assert_eq!(
            resolve_script_sample_path("Presets/Sub", "$/Scripts", r".\..\Samples\Sub\hit.flac",),
            "$/Samples/Sub/hit.flac"
        );
        assert_eq!(
            resolve_script_sample_path("Presets", "./../../../Scripts", "$/Samples/root.wav"),
            "$/Samples/root.wav"
        );
        assert_eq!(
            resolve_script_sample_path("Presets", "./../../../Scripts", "/Samples/abs.wav"),
            "$/Samples/abs.wav"
        );
        assert_eq!(resolve_script_sample_path("Presets", ".", "../../.."), "");
    }
}
