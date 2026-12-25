//! `cargo xtask deps-check`: every workspace→workspace dependency edge must be listed in
//! `tools/xtask/dag.toml`, no GPU crate may be reachable from the engine-side packages
//! (01-LAYOUT.md §2), and the zero-DRM open-source build profiles must not pull any
//! proprietary/DRM crates into their normal dependency tree.

use crate::Verdict;
use crate::args;
use crate::walk;
use crate::workspace;
use cargo_metadata::{Metadata, PackageId};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::Path;
use std::process::Command;

const DAG_PATH: &str = "tools/xtask/dag.toml";

/// The allowed edges, forbidden GPU reachability rule, and zero-DRM profile rules from `dag.toml`.
#[derive(Debug, Default)]
struct Dag {
    allowed: BTreeMap<String, BTreeSet<String>>,
    forbidden_roots: Vec<String>,
    forbidden_crates: Vec<String>,
    zero_drm: ZeroDrm,
}

#[derive(Debug, Default)]
struct ZeroDrm {
    crates: Vec<String>,
    checks: Vec<ZeroDrmCheck>,
}

#[derive(Debug)]
struct ZeroDrmCheck {
    package: String,
    features: Vec<String>,
}

/// One package. `dir` is relative to the repository root (empty outside it).
#[derive(Debug)]
struct Node {
    name: String,
    dir: String,
    workspace: bool,
    deps: Vec<usize>,
}

#[derive(Debug)]
struct Graph {
    nodes: Vec<Node>,
}

pub fn run(args: &[String]) -> Result<Verdict, String> {
    args::reject_unknown(args, &[])?;
    let metadata = workspace::load()?;
    let root = workspace::root(&metadata);
    let dag = Dag::load(&root.join(DAG_PATH))?;
    let graph = Graph::from_metadata(&metadata, &root)?;

    let mut problems = violations(&dag, &graph);
    problems.extend(zero_drm_check(&root, &dag.zero_drm)?);
    if problems.is_empty() {
        println!(
            "deps-check: {} workspace edges are all in {DAG_PATH}; no forbidden crate is reachable; {} zero-DRM build trees clean",
            graph.workspace_edges().len(),
            dag.zero_drm.checks.len(),
        );
        return Ok(Verdict::Pass);
    }
    for problem in &problems {
        eprintln!("deps-check: {problem}");
    }
    Ok(Verdict::Fail)
}

/// Every edge or reachability problem, as one line each.
fn violations(dag: &Dag, graph: &Graph) -> Vec<String> {
    let mut out: Vec<String> = graph
        .workspace_edges()
        .into_iter()
        .filter(|(from, to)| !dag.allowed.get(from).is_some_and(|set| set.contains(to)))
        .map(|(from, to)| format!("edge {from} -> {to} is not in {DAG_PATH}"))
        .collect();
    for (start, node) in graph.nodes.iter().enumerate() {
        let is_root = node.workspace
            && dag
                .forbidden_roots
                .iter()
                .any(|pattern| dir_matches(pattern, &node.dir));
        if !is_root {
            continue;
        }
        let forbidden = |candidate: &Node| {
            dag.forbidden_crates
                .iter()
                .any(|pattern| name_matches(pattern, &candidate.name))
        };
        if let Some(path) = graph.path_to(start, forbidden) {
            out.push(format!(
                "{} must not reach a GPU crate: {}",
                node.name,
                path.join(" -> ")
            ));
        }
    }
    out
}

impl Dag {
    fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let table: toml::Table =
            toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;

        let allowed = section(&table, "allowed")?
            .iter()
            .map(|(from, targets)| {
                let targets = strings(targets, &format!("allowed.{from}"))?;
                Ok((from.clone(), targets.into_iter().collect()))
            })
            .collect::<Result<BTreeMap<_, _>, String>>()?;
        let forbidden = section(&table, "forbidden")?;
        let zero_drm_table = section(&table, "zero_drm")?;
        let zero_drm_crates = strings(required(zero_drm_table, "crates")?, "zero_drm.crates")?;
        let zero_drm_checks = required(zero_drm_table, "checks")?
            .as_array()
            .ok_or_else(|| "zero_drm.checks must be an array of tables".to_string())?
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let entry = item
                    .as_table()
                    .ok_or_else(|| format!("zero_drm.checks[{idx}] must be a table"))?;
                let package = required(entry, "package")?
                    .as_str()
                    .ok_or_else(|| format!("zero_drm.checks[{idx}].package must be a string"))?
                    .to_string();
                let features = strings(
                    required(entry, "features")?,
                    &format!("zero_drm.checks[{idx}].features"),
                )?;
                Ok(ZeroDrmCheck { package, features })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            allowed,
            forbidden_roots: strings(required(forbidden, "roots")?, "forbidden.roots")?,
            forbidden_crates: strings(required(forbidden, "crates")?, "forbidden.crates")?,
            zero_drm: ZeroDrm {
                crates: zero_drm_crates,
                checks: zero_drm_checks,
            },
        })
    }
}

fn section<'a>(table: &'a toml::Table, key: &str) -> Result<&'a toml::Table, String> {
    table
        .get(key)
        .and_then(toml::Value::as_table)
        .ok_or_else(|| format!("{DAG_PATH} needs a [{key}] table"))
}

fn required<'a>(table: &'a toml::Table, key: &str) -> Result<&'a toml::Value, String> {
    table
        .get(key)
        .ok_or_else(|| format!("{DAG_PATH} needs `{key}`"))
}

fn strings(value: &toml::Value, what: &str) -> Result<Vec<String>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("{what} must be an array"))?
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| format!("{what} must hold strings"))
        })
        .collect()
}

impl Graph {
    fn from_metadata(metadata: &Metadata, root: &Path) -> Result<Self, String> {
        let resolve = metadata
            .resolve
            .as_ref()
            .ok_or("cargo metadata returned no dependency graph")?;
        let index: HashMap<&PackageId, usize> = metadata
            .packages
            .iter()
            .enumerate()
            .map(|(at, package)| (&package.id, at))
            .collect();
        let edges: HashMap<&PackageId, Vec<&PackageId>> = resolve
            .nodes
            .iter()
            .map(|node| {
                let normal: Vec<&PackageId> = node
                    .deps
                    .iter()
                    .filter(|dep| {
                        dep.dep_kinds.is_empty()
                            || dep
                                .dep_kinds
                                .iter()
                                .any(|k| k.kind == cargo_metadata::DependencyKind::Normal)
                    })
                    .map(|dep| &dep.pkg)
                    .collect();
                (&node.id, normal)
            })
            .collect();
        let members: BTreeSet<&PackageId> = metadata.workspace_members.iter().collect();

        let nodes = metadata
            .packages
            .iter()
            .map(|package| {
                let deps: Vec<usize> = edges
                    .get(&package.id)
                    .into_iter()
                    .flat_map(|ids| ids.iter().copied())
                    .filter_map(|id| index.get(id).copied())
                    .collect();
                let dir = workspace::package_dir(package)
                    .strip_prefix(root)
                    .map(|rel| walk::relative(rel, Path::new("")))
                    .unwrap_or_default();
                Node {
                    name: package.name.to_string(),
                    dir,
                    workspace: members.contains(&package.id),
                    deps,
                }
            })
            .collect();
        Ok(Self { nodes })
    }

    /// Distinct (from, to) pairs where both packages are in the workspace.
    fn workspace_edges(&self) -> BTreeSet<(String, String)> {
        self.nodes
            .iter()
            .filter(|from| from.workspace)
            .flat_map(|from| {
                from.deps
                    .iter()
                    .filter_map(|&to| self.nodes.get(to))
                    .filter(|to| to.workspace)
                    .map(|to| (from.name.clone(), to.name.clone()))
            })
            .collect()
    }

    /// Shortest dependency path from `start` to a node matching `is_target`, by name.
    fn path_to(&self, start: usize, is_target: impl Fn(&Node) -> bool) -> Option<Vec<String>> {
        // Each reached node's parent on the path (itself for `start`).
        let mut parent: Vec<Option<usize>> = vec![None; self.nodes.len()];
        *parent.get_mut(start)? = Some(start);
        let mut queue = VecDeque::from([start]);
        while let Some(current) = queue.pop_front() {
            for &next in &self.nodes.get(current)?.deps {
                let slot = parent.get_mut(next)?;
                if slot.is_some() {
                    continue;
                }
                *slot = Some(current);
                if is_target(self.nodes.get(next)?) {
                    let mut names = Vec::new();
                    let mut at = next;
                    loop {
                        names.push(self.nodes.get(at)?.name.clone());
                        let up = (*parent.get(at)?)?;
                        if up == at {
                            break;
                        }
                        at = up;
                    }
                    names.reverse();
                    return Some(names);
                }
                queue.push_back(next);
            }
        }
        None
    }
}

/// `crates/base/**` matches the directory and everything under it; other patterns are exact.
fn dir_matches(pattern: &str, dir: &str) -> bool {
    match pattern.strip_suffix("/**") {
        Some(prefix) => {
            dir == prefix
                || dir
                    .strip_prefix(prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
        }
        None => dir == pattern,
    }
}

/// `wgpu*` is a prefix match; other patterns are exact.
fn name_matches(pattern: &str, name: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => name.starts_with(prefix),
        None => name == pattern,
    }
}

/// Runs `cargo tree --no-default-features ... --edges normal --format "{p}"` for each
/// configured zero-DRM profile and verifies no forbidden crate appears.
fn zero_drm_check(root: &Path, zero_drm: &ZeroDrm) -> Result<Vec<String>, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let manifest = root.join("Cargo.toml");
    let mut problems = Vec::new();
    for check in &zero_drm.checks {
        let mut cmd = Command::new(&cargo);
        cmd.current_dir(root)
            .arg("tree")
            .arg("--manifest-path")
            .arg(&manifest)
            .arg("-p")
            .arg(&check.package)
            .arg("--no-default-features");
        let label = if check.features.is_empty() {
            format!("{} --no-default-features", check.package)
        } else {
            let csv = check.features.join(",");
            cmd.arg("--features").arg(&csv);
            format!("{} --no-default-features --features {csv}", check.package)
        };
        cmd.args(["--edges", "normal", "--format", "{p}"]);
        let output = cmd
            .output()
            .map_err(|error| format!("failed to run cargo tree for `{label}`: {error}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "cargo tree failed for `{label}` ({}): {}",
                output.status,
                stderr.trim()
            ));
        }
        let stdout = String::from_utf8(output.stdout)
            .map_err(|error| format!("cargo tree output for `{label}` was not UTF-8: {error}"))?;
        let packages = parse_tree_packages(&stdout);
        if packages.is_empty() {
            return Err(format!("cargo tree for `{label}` returned zero packages"));
        }
        problems.extend(zero_drm_violations(&label, &packages, &zero_drm.crates));
    }
    Ok(problems)
}

/// Extracts distinct crate names from `cargo tree --format "{p}"` lines (with or without tree glyphs).
fn parse_tree_packages(stdout: &str) -> BTreeSet<String> {
    stdout
        .lines()
        .filter_map(|line| {
            let trimmed = line
                .trim_start_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
            let name = trimmed.split_whitespace().next()?;
            (!name.is_empty()).then(|| name.to_string())
        })
        .collect()
}

/// Returns one diagnostic per forbidden crate present in `packages`.
fn zero_drm_violations(
    profile_label: &str,
    packages: &BTreeSet<String>,
    forbidden_crates: &[String],
) -> Vec<String> {
    packages
        .iter()
        .filter(|pkg| {
            forbidden_crates
                .iter()
                .any(|pattern| name_matches(pattern, pkg))
        })
        .map(|pkg| {
            format!("zero-DRM profile `{profile_label}` must not depend on forbidden crate `{pkg}`")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, dir: &str, workspace: bool, deps: &[usize]) -> Node {
        Node {
            name: name.to_string(),
            dir: dir.to_string(),
            workspace,
            deps: deps.to_vec(),
        }
    }

    /// base → wgpu-core (external); sampler-core → sampler-ir (workspace).
    fn sample_graph(base_pulls_gpu: bool) -> Graph {
        let base_deps: &[usize] = if base_pulls_gpu { &[1] } else { &[] };
        Graph {
            nodes: vec![
                node("base", "crates/base/core", true, base_deps),
                node("wgpu-core", "", false, &[]),
                node("sampler-core", "crates/sampler-core", true, &[3]),
                node("sampler-ir", "crates/sampler-ir", true, &[]),
            ],
        }
    }

    fn dag(allowed: &[(&str, &[&str])], forbidden: bool) -> Dag {
        Dag {
            allowed: allowed
                .iter()
                .map(|(from, to)| (from.to_string(), to.iter().map(|s| s.to_string()).collect()))
                .collect(),
            forbidden_roots: if forbidden {
                vec!["crates/base/**".to_string()]
            } else {
                Vec::new()
            },
            forbidden_crates: vec!["wgpu*".to_string()],
            zero_drm: ZeroDrm::default(),
        }
    }

    #[test]
    fn allowed_edges_pass_and_missing_ones_fail() {
        let graph = sample_graph(false);
        assert!(violations(&dag(&[("sampler-core", &["sampler-ir"])], false), &graph).is_empty());
        let problems = violations(&dag(&[], false), &graph);
        assert_eq!(
            problems,
            vec!["edge sampler-core -> sampler-ir is not in tools/xtask/dag.toml"]
        );
    }

    #[test]
    fn gpu_crate_reachable_from_a_root_is_reported_with_its_path() {
        let graph = sample_graph(true);
        let problems = violations(&dag(&[("sampler-core", &["sampler-ir"])], true), &graph);
        assert_eq!(
            problems,
            vec!["base must not reach a GPU crate: base -> wgpu-core"]
        );
    }

    #[test]
    fn glob_patterns_match_directories_and_names() {
        assert!(dir_matches("crates/base/**", "crates/base"));
        assert!(dir_matches("crates/base/**", "crates/base/inner"));
        assert!(!dir_matches("crates/base/**", "crates/baseline"));
        assert!(name_matches("wgpu*", "wgpu-core"));
        assert!(name_matches("ash", "ash"));
        assert!(!name_matches("ash", "ash-tools"));
    }

    #[test]
    fn parse_tree_packages_extracts_names_from_tree_and_flat_lines() {
        let sample = "\
kontra-plugin v1.2.1 (/path/to/plugin)
├── kontra-host v0.0.0 (/path/to/host)
│   ├── kontra-format-sfz v0.0.0 (/path/to/sfz)
│   └── ni-file v0.0.1 (/path/to/ni-file) (*)
└── aes v0.8.4
";
        let pkgs = parse_tree_packages(sample);
        assert!(pkgs.contains("kontra-plugin"));
        assert!(pkgs.contains("kontra-host"));
        assert!(pkgs.contains("kontra-format-sfz"));
        assert!(pkgs.contains("ni-file"));
        assert!(pkgs.contains("aes"));
        assert_eq!(pkgs.len(), 5);
    }

    #[test]
    fn zero_drm_violations_flags_forbidden_and_allows_open_crates() {
        let forbidden: Vec<String> = ["kontra-format-kontakt", "ni-file", "uvi-file", "ncw", "aes"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let clean = parse_tree_packages(
            "kontra-plugin v1.2.1\n├── kontra-format-sfz v0.0.0\n└── kontra-format-native v0.0.0\n",
        );
        assert!(zero_drm_violations("open", &clean, &forbidden).is_empty());

        let tainted =
            parse_tree_packages("kontra-plugin v1.2.1\n├── ni-file v0.0.1\n└── aes v0.8.4\n");
        assert_eq!(
            zero_drm_violations("open", &tainted, &forbidden),
            vec![
                "zero-DRM profile `open` must not depend on forbidden crate `aes`",
                "zero-DRM profile `open` must not depend on forbidden crate `ni-file`",
            ]
        );
    }

    #[test]
    fn repo_dag_locks_out_ncw_from_stream_and_declares_zero_drm_profiles() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("dag.toml");
        let loaded = Dag::load(&path);
        assert!(loaded.is_ok(), "dag.toml must parse: {loaded:?}");
        if let Ok(loaded) = loaded {
            let stream_edges = loaded.allowed.get("kontra-stream");
            assert!(
                stream_edges.is_some_and(|edges| !edges.contains("ncw")),
                "kontra-stream must permanently exclude ncw in dag.toml"
            );
            assert!(
                loaded
                    .zero_drm
                    .checks
                    .iter()
                    .any(|c| c.package == "kontra-plugin"
                        && c.features == ["clap", "vst3", "matari"]),
                "dag.toml must guard kontra-plugin clap,vst3,matari"
            );
            assert!(
                loaded
                    .zero_drm
                    .checks
                    .iter()
                    .any(|c| c.package == "kontra-plugin"
                        && c.features == ["standalone", "matari"]),
                "dag.toml must guard kontra-plugin standalone,matari"
            );
            assert!(
                loaded
                    .zero_drm
                    .checks
                    .iter()
                    .any(|c| c.package == "kontra-host" && c.features.is_empty()),
                "dag.toml must guard kontra-host --no-default-features"
            );
            for must_ban in [
                "kontra-format-kontakt",
                "kontra-format-uvi",
                "kontra-format-ample",
                "kontra-format-toontrack",
                "kontra-kontakt-effects",
                "kontra-ksp",
                "ni-file",
                "uvi-file",
                "ncw",
                "kontra-fastlz",
                "aes",
            ] {
                assert!(
                    loaded.zero_drm.crates.iter().any(|c| c == must_ban),
                    "dag.toml zero_drm.crates missing {must_ban}"
                );
            }
        }
    }
}
