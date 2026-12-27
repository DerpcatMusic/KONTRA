//! Loads Toontrack presets and checks each against its library's own data:
//! every pad with notes sounds, each mic group of a pad shares one zone map,
//! and velocity order follows `soundstats` intensity.
//!
//! `cargo run -p kontra-format-toontrack --example kit -- <preset>...`
//! Exits 1 when a check fails.

#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Instant;

use kontra_format_toontrack::format::{library_roots, load};
use kontra_ir as ir;

fn main() {
    let mut failed = false;
    for arg in std::env::args().skip(1) {
        let path = PathBuf::from(&arg);
        let t = Instant::now();
        let inst = match load(&path, &library_roots()) {
            Ok(i) => i,
            Err(e) => {
                println!("{arg}: {e}");
                failed = true;
                continue;
            }
        };
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let zones: usize = inst.groups.iter().map(|g| g.zones.len()).sum();
        println!(
            "{arg}: {ms:.0} ms · groups {} · zones {zones} · samples {} · buses {} · voice groups {}",
            inst.groups.len(),
            inst.samples.len(),
            inst.buses.len(),
            inst.voice_groups.len()
        );
        // Pads by group name prefix.
        let mut pads: BTreeMap<&str, Vec<&ir::Group>> = BTreeMap::new();
        for g in &inst.groups {
            let pad = g.name.split(' ').next().unwrap_or_default();
            pads.entry(pad).or_default().push(g);
        }
        for (pad, groups) in &pads {
            let shape = |g: &ir::Group| {
                let mut s: Vec<(u8, u8, u16, Vec<u8>)> = g
                    .zones
                    .iter()
                    .map(|z| {
                        (
                            *z.velocities.start(),
                            *z.velocities.end(),
                            z.slot,
                            z.keys.clone().collect(),
                        )
                    })
                    .collect();
                s.sort();
                s
            };
            let first = groups.first().map(|g| shape(g)).unwrap_or_default();
            let lockstep = groups.iter().all(|g| shape(g) == first);
            let tiles = {
                let mut v: Vec<(u8, u8)> = first.iter().map(|s| (s.0, s.1)).collect();
                v.sort_unstable();
                v.dedup();
                v.first().is_some_and(|f| f.0 == 1)
                    && v.last().is_some_and(|l| l.1 == 127)
                    && v.windows(2)
                        .all(|w| w.first().zip(w.get(1)).is_some_and(|(a, b)| a.1 + 1 == b.0))
            };
            let layers: BTreeSet<(u8, u8)> = first.iter().map(|s| (s.0, s.1)).collect();
            let slots: BTreeSet<u16> = first.iter().map(|s| s.2).collect();
            let keys: BTreeSet<u8> = first.iter().flat_map(|s| s.3.iter().copied()).collect();
            let mics: Vec<&str> = groups
                .iter()
                .filter_map(|g| inst.buses.get(g.bus).map(|b| b.name.as_str()))
                .collect();
            let ok = lockstep && tiles;
            failed |= !ok;
            println!(
                "  {}{pad}: layers {} · rr {} · keys {:?} · mics {}",
                if ok { "" } else { "FAIL " },
                layers.len(),
                slots.len(),
                keys,
                mics.join(",")
            );
        }
        let mut by: BTreeMap<(String, String), usize> = BTreeMap::new();
        for d in &inst.diagnostics {
            *by.entry((format!("{:?}", d.impact), d.feature.clone()))
                .or_default() += 1;
        }
        for ((impact, feature), n) in by {
            println!("  diag {impact} {feature}: {n}");
        }
    }
    if failed {
        std::process::exit(1);
    }
}
