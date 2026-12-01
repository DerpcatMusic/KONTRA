//! Census of every Toontrack config under the given roots: each library's
//! configs, `GraphicsV3/KitLayout`, `soundstats` and bank indexes, and every
//! `.s20`/`.sd3p` preset. Prints the counts, every structure error and every
//! key a typed view does not know; exits 1 on any structure error.
//!
//! `cargo run -p kontra-format-toontrack --example census -- <root>...`

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kontra_format_toontrack::config::{self, Unknowns};
use kontra_format_toontrack::{bank, library, stats, text};

#[derive(Default)]
struct Census {
    files: usize,
    presets: usize,
    libraries: usize,
    banks: usize,
    takes: usize,
    offset_mismatches: usize,
    stat_layers: usize,
    errors: Vec<String>,
    unknown: BTreeMap<(String, String), usize>,
}

impl Census {
    fn tree(&mut self, path: &str, bytes: &[u8]) -> Vec<text::Node> {
        self.files += 1;
        text::parse_bytes(bytes).unwrap_or_else(|e| {
            self.errors.push(format!("{path}: {e}"));
            Vec::new()
        })
    }

    fn unknowns(&mut self, u: Unknowns) {
        for (context, key, _) in u.0 {
            let context = context.split(' ').next().unwrap_or_default().to_owned();
            *self.unknown.entry((context, key)).or_default() += 1;
        }
    }

    fn library(&mut self, dir: &Path) {
        let lib = match library::Library::open(dir) {
            Ok(lib) => lib,
            Err(e) => return self.errors.push(format!("{}: {e}", dir.display())),
        };
        self.libraries += 1;
        let mut u = Unknowns::default();
        for (name, bytes) in lib.files() {
            let nodes = self.tree(&format!("{}/{name}", dir.display()), bytes);
            match name.as_str() {
                "uberconf" => drop(config::uber(&nodes, &mut u)),
                "micconf" => drop(config::mics(&nodes, &mut u)),
                "instrumentgroups" => drop(config::instrument_groups(&nodes, &mut u)),
                "kitconf" => {}
                _ => drop(config::padconf(&nodes, &mut u)),
            }
        }
        self.unknowns(u);
        if let Ok(bytes) = std::fs::read(dir.join("GraphicsV3/KitLayout")) {
            self.tree(&format!("{}/GraphicsV3/KitLayout", dir.display()), &bytes);
        }
        match std::fs::read_to_string(dir.join("Sounds/soundstats")).map(|t| stats::parse(&t)) {
            Ok(Ok(s)) => self.stat_layers += s.layers.len(),
            Ok(Err(e)) => self.errors.push(format!("{}: {e}", dir.display())),
            Err(e) => self
                .errors
                .push(format!("{}/Sounds/soundstats: {e}", dir.display())),
        }
        for path in library::banks(dir) {
            match std::fs::File::open(&path).and_then(|f| bank::read(&f)) {
                Ok(b) => {
                    self.banks += 1;
                    self.offset_mismatches += b.offset_mismatches;
                    self.takes += b
                        .hits
                        .iter()
                        .flat_map(|h| &h.mics)
                        .map(|m| m.takes.len())
                        .sum::<usize>();
                }
                Err(e) => self.errors.push(format!("{}: {e}", path.display())),
            }
        }
    }

    fn preset(&mut self, path: &Path) {
        let Ok(bytes) = std::fs::read(path) else {
            return self.errors.push(format!("{}: unreadable", path.display()));
        };
        self.presets += 1;
        let nodes = self.tree(&path.display().to_string(), &bytes);
        let mut u = Unknowns::default();
        let p = config::preset(&nodes, &mut u);
        if p.soundlib.is_empty() {
            self.errors.push(format!("{}: no soundlib", path.display()));
        }
        self.unknowns(u);
    }

    fn walk(&mut self, dir: &Path) {
        if library::is_library(dir) {
            self.library(dir);
        }
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        for p in entries {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase);
            if p.is_dir() {
                self.walk(&p);
            } else if matches!(ext.as_deref(), Some("s20" | "sd3p")) {
                self.preset(&p);
            }
        }
    }
}

fn main() {
    let mut c = Census::default();
    for root in std::env::args().skip(1) {
        c.walk(Path::new(&root));
    }
    println!(
        "libraries {} · config files {} · presets {} · soundstats layers {} · banks {} · takes {} · offset mismatches {}",
        c.libraries, c.files, c.presets, c.stat_layers, c.banks, c.takes, c.offset_mismatches
    );
    println!("structure errors {}", c.errors.len());
    for e in &c.errors {
        println!("  {e}");
    }
    println!("unknown keys {}", c.unknown.values().sum::<usize>());
    for ((context, key), n) in &c.unknown {
        println!("  {context}.{key}: {n}");
    }
    if !c.errors.is_empty() {
        std::process::exit(1);
    }
}
