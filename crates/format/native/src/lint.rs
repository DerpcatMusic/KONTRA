//! Preflight patch linter for `.kontra` instruments and `*.kontra.d/` folders.
//!
//! Catches broken or non-portable patches before release:
//! - Missing sample / impulse / artwork / tuning files
//! - Unused audio files sitting in `samples/` or `impulses/`
//! - Cross-OS case-sensitivity mismatches (e.g. `Kick.WAV` vs `kick.wav`)
//! - Duplicate sample files with identical SHA-256 content hashes
//! - Out-of-range key, velocity, zone, and loop bounds
//! - Invalid bus targets, bus send cycles, voice-group indices, impulse refs,
//!   audio-graph indices, UI bindings, and modulation targets/sources

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use kontra_format::header::probe_region;
use kontra_ir as ir;

use crate::Error;
use crate::effects_schema::{EffectKindSpec, EffectSpec};
use crate::folder::{normalize_rel_str, read_manifest};
use crate::mods_schema::{ModRouteSpec, ParamAddrSpec, SourceSpec};
use crate::schema::{GraphNodeSpec, InstrumentSpec, NativeUiSpec};
use crate::sha256::Sha256;

/// Severity of a preflight lint finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LintSeverity {
    Info,
    Warning,
    Error,
}

/// Stable machine-readable diagnostic code emitted by [`lint_patch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LintCode {
    InvalidBuilder,
    MissingSampleFile,
    UnusedSampleFile,
    CaseSensitivityMismatch,
    DuplicateSampleHash,
    OutOfRangeKeyBounds,
    OutOfRangeVelocityBounds,
    OutOfRangeZoneBounds,
    OutOfRangeLoopBounds,
    InvalidBusTarget,
    InvalidModTarget,
    InvalidVoiceGroupTarget,
    InvalidImpulseTarget,
    InvalidGraphReference,
    InvalidUiBinding,
}

/// One structured diagnostic finding from the patch preflight linter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LintIssue {
    pub severity: LintSeverity,
    pub code: LintCode,
    pub location: String,
    pub message: String,
}

/// Aggregated preflight report for a patch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LintReport {
    pub issues: Vec<LintIssue>,
}

impl LintReport {
    /// Returns `true` when zero [`LintSeverity::Error`] issues were found.
    #[must_use]
    pub fn is_ok(&self) -> bool {
        !self
            .issues
            .iter()
            .any(|i| i.severity == LintSeverity::Error)
    }

    /// Returns `true` when no issues of any severity were reported.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.issues.is_empty()
    }

    /// Returns `true` if any issue carries `code`.
    #[must_use]
    pub fn has_code(&self, code: LintCode) -> bool {
        self.issues.iter().any(|i| i.code == code)
    }

    fn push(
        &mut self,
        severity: LintSeverity,
        code: LintCode,
        location: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.issues.push(LintIssue {
            severity,
            code,
            location: location.into(),
            message: message.into(),
        });
    }
}

enum FileResolution {
    Exact(PathBuf),
    CaseMismatch {
        actual: PathBuf,
        display_rel: String,
    },
    Missing,
}

/// Walks every relative path component via `read_dir` so cross-OS case
/// mismatches are detected reliably on both case-sensitive (Linux) and
/// case-insensitive (macOS/Windows) filesystems.
fn resolve_case_checked(base_dir: &Path, raw: &str) -> FileResolution {
    let norm = normalize_rel_str(raw);
    if norm.is_empty() {
        return FileResolution::Missing;
    }
    let rel = Path::new(&norm);
    if rel.is_absolute() {
        return if rel.is_file() {
            FileResolution::Exact(rel.to_path_buf())
        } else {
            FileResolution::Missing
        };
    }

    let mut cur = base_dir.to_path_buf();
    let mut actual_parts = Vec::new();
    let mut had_case_mismatch = false;

    for comp in rel.components() {
        let Component::Normal(want_os) = comp else {
            return FileResolution::Missing;
        };
        let want_str = want_os.to_string_lossy();
        let Ok(entries) = fs::read_dir(&cur) else {
            return FileResolution::Missing;
        };
        let mut exact_match: Option<PathBuf> = None;
        let mut ci_match: Option<(PathBuf, String)> = None;
        for entry in entries.flatten() {
            let name_os = entry.file_name();
            if name_os == want_os {
                exact_match = Some(entry.path());
                break;
            }
            let name_str = name_os.to_string_lossy();
            if ci_match.is_none() && name_str.eq_ignore_ascii_case(&want_str) {
                ci_match = Some((entry.path(), name_str.into_owned()));
            }
        }
        if let Some(p) = exact_match {
            actual_parts.push(want_str.into_owned());
            cur = p;
        } else if let Some((p, actual_name)) = ci_match {
            had_case_mismatch = true;
            actual_parts.push(actual_name);
            cur = p;
        } else {
            return FileResolution::Missing;
        }
    }

    if !cur.is_file() {
        return FileResolution::Missing;
    }
    if had_case_mismatch {
        FileResolution::CaseMismatch {
            actual: cur,
            display_rel: actual_parts.join("/"),
        }
    } else {
        FileResolution::Exact(cur)
    }
}

fn is_audio_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "wav" | "flac" | "aif" | "aiff" | "ogg" | "opus" | "mp3" | "ncw"
    )
}

fn collect_audio_files(root: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_audio_files(&path, out);
        } else if path.is_file() && is_audio_file(&path) {
            out.push(path);
        }
    }
}

/// Runs all preflight checks on an [`InstrumentSpec`] and optional [`NativeUiSpec`]
/// resolved against `base_dir`.
#[must_use]
pub fn lint_patch(spec: &InstrumentSpec, ui: Option<&NativeUiSpec>, base_dir: &Path) -> LintReport {
    let mut report = LintReport::default();

    let resolved = match crate::builder::resolve(spec) {
        Ok(value) => value,
        Err(err) => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidBuilder,
                "builder",
                err.to_string(),
            );
            return report;
        }
    };
    let spec = resolved.as_ref();

    // Track referenced sample files (raw_ref -> Vec<location>) to check presence,
    // case sensitivity, duplicate hashes, and probed frame counts.
    let mut referenced_files: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut resolved_actual_paths: BTreeSet<PathBuf> = BTreeSet::new();
    let mut probed_frames: BTreeMap<String, u64> = BTreeMap::new();

    for (gi, g) in spec.groups.iter().enumerate() {
        if let Some(gen_spec) = g.generator.as_ref()
            && let Some(sample) = gen_spec.sample_path()
            && !sample.is_empty()
        {
            referenced_files
                .entry(normalize_rel_str(sample))
                .or_default()
                .push(format!("groups[{gi}].generator"));
        }
        let synth_no_sample = g
            .generator
            .as_ref()
            .is_some_and(|gen_spec| gen_spec.is_synth_without_sample());
        for (zi, z) in g.zones.iter().enumerate() {
            if !z.sample.is_empty() {
                referenced_files
                    .entry(normalize_rel_str(&z.sample))
                    .or_default()
                    .push(format!("groups[{gi}].zones[{zi}]"));
            } else if !synth_no_sample {
                report.push(
                    LintSeverity::Error,
                    LintCode::MissingSampleFile,
                    format!("groups[{gi}].zones[{zi}]"),
                    "zone has empty sample path without a sample-less synth generator",
                );
            }
        }
    }
    for (ii, imp) in spec.impulses.iter().enumerate() {
        if !imp.sample.is_empty() {
            referenced_files
                .entry(normalize_rel_str(&imp.sample))
                .or_default()
                .push(format!("impulses[{ii}]"));
        } else {
            report.push(
                LintSeverity::Error,
                LintCode::MissingSampleFile,
                format!("impulses[{ii}]"),
                "impulse has empty sample path",
            );
        }
    }
    for (ri, resp) in spec.responses.iter().enumerate() {
        if !resp.sample.is_empty() {
            referenced_files
                .entry(normalize_rel_str(&resp.sample))
                .or_default()
                .push(format!("responses[{ri}]"));
        }
    }

    // Resolve each unique referenced file, check case sensitivity, probe headers, and hash.
    let mut hash_to_paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (rel_path, locs) in &referenced_files {
        let first_loc = locs.first().cloned().unwrap_or_else(|| "samples".into());
        let actual_path = match resolve_case_checked(base_dir, rel_path) {
            FileResolution::Exact(p) => Some(p),
            FileResolution::CaseMismatch {
                actual,
                display_rel,
            } => {
                report.push(
                    LintSeverity::Error,
                    LintCode::CaseSensitivityMismatch,
                    &first_loc,
                    format!(
                        "path `{rel_path}` mismatches on-disk case `{display_rel}` (breaks case-sensitive filesystems)"
                    ),
                );
                Some(actual)
            }
            FileResolution::Missing => {
                report.push(
                    LintSeverity::Error,
                    LintCode::MissingSampleFile,
                    &first_loc,
                    format!("referenced sample file `{rel_path}` does not exist"),
                );
                None
            }
        };

        if let Some(actual) = actual_path {
            let canon = actual.canonicalize().unwrap_or_else(|_| actual.clone());
            resolved_actual_paths.insert(canon);
            if let Ok(hdr) = probe_region(&actual, 0, None) {
                probed_frames.insert(rel_path.clone(), hdr.frames);
            }
            if let Ok(hash) = Sha256::hash_file(&actual) {
                hash_to_paths
                    .entry(hash)
                    .or_default()
                    .push(rel_path.clone());
            }
        }
    }

    // Duplicate sample hash detection.
    for (hash, paths) in &hash_to_paths {
        if paths.len() > 1 {
            report.push(
                LintSeverity::Warning,
                LintCode::DuplicateSampleHash,
                "samples",
                format!(
                    "duplicate sample content (sha256 {}): {}",
                    hash.get(..12).unwrap_or(hash),
                    paths.join(", ")
                ),
            );
        }
    }

    // Unused audio files inside `samples/` and `impulses/`.
    let mut disk_audio = Vec::new();
    for sub in ["samples", "impulses"] {
        let sub_dir = base_dir.join(sub);
        if sub_dir.is_dir() {
            collect_audio_files(&sub_dir, &mut disk_audio);
        }
    }
    for disk_file in disk_audio {
        let canon = disk_file
            .canonicalize()
            .unwrap_or_else(|_| disk_file.clone());
        if !resolved_actual_paths.contains(&canon) {
            let display = disk_file
                .strip_prefix(base_dir)
                .unwrap_or(&disk_file)
                .to_string_lossy()
                .replace('\\', "/");
            report.push(
                LintSeverity::Warning,
                LintCode::UnusedSampleFile,
                display.clone(),
                format!("unreferenced audio file `{display}` found in package directory"),
            );
        }
    }

    // Validate buses & bus sends.
    let bus_count = spec.buses.len();
    let vg_count = spec.voice_groups.len();
    let impulse_count = spec.impulses.len();

    for (bi, bus) in spec.buses.iter().enumerate() {
        for (si, send) in bus.sends.iter().enumerate() {
            if send.bus >= bus_count {
                report.push(
                    LintSeverity::Error,
                    LintCode::InvalidBusTarget,
                    format!("buses[{bi}].sends[{si}]"),
                    format!("bus send targets bus {} (buses: {bus_count})", send.bus),
                );
            } else if send.bus <= bi {
                report.push(
                    LintSeverity::Error,
                    LintCode::InvalidBusTarget,
                    format!("buses[{bi}].sends[{si}]"),
                    format!(
                        "bus {bi} sends to earlier/self bus {} (must feed a strictly later bus)",
                        send.bus
                    ),
                );
            }
        }
        check_rack_impulses(
            &bus.inserts,
            impulse_count,
            &format!("buses[{bi}].inserts"),
            &mut report,
        );
        let max_slot = max_rack_len(&bus.inserts, bus.inserts_len);
        for (mi, route) in bus.mods.iter().enumerate() {
            lint_bus_mod_route(
                route,
                max_slot,
                bus.sends.len(),
                bus.blends.len(),
                bus.lfos.len(),
                &format!("buses[{bi}].mods[{mi}]"),
                &mut report,
            );
        }
    }

    // Validate instrument-level racks.
    check_rack_impulses(&spec.inserts, impulse_count, "inserts", &mut report);
    check_rack_impulses(&spec.sends, impulse_count, "sends", &mut report);
    check_rack_impulses(&spec.main, impulse_count, "main", &mut report);

    // Validate groups, zones, loops, and group mod routes.
    for (gi, g) in spec.groups.iter().enumerate() {
        if bus_count > 0 && g.bus >= bus_count {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidBusTarget,
                format!("groups[{gi}].bus"),
                format!("group {gi} targets bus {} (buses: {bus_count})", g.bus),
            );
        }
        if let Some(vg) = g.voice_group
            && vg >= vg_count
        {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidVoiceGroupTarget,
                format!("groups[{gi}].voice_group"),
                format!("group {gi} references voice_group {vg} (voice_groups: {vg_count})"),
            );
        }
        for (oi, &vg) in g.off_by.iter().enumerate() {
            if vg >= vg_count {
                report.push(
                    LintSeverity::Error,
                    LintCode::InvalidVoiceGroupTarget,
                    format!("groups[{gi}].off_by[{oi}]"),
                    format!(
                        "group {gi} off_by references voice_group {vg} (voice_groups: {vg_count})"
                    ),
                );
            }
        }
        check_rack_impulses(
            &g.inserts,
            impulse_count,
            &format!("groups[{gi}].inserts"),
            &mut report,
        );

        let group_insert_len = max_rack_len(&g.inserts, g.inserts_len);
        for (mi, m) in g.mods.iter().enumerate() {
            let route = m.as_route();
            lint_group_mod_route(
                &route,
                group_insert_len,
                g.envelopes.len(),
                g.lfos.len(),
                g.shapers.len(),
                g.blends.len(),
                g.followers.len(),
                g.zones.len(),
                bus_count,
                &format!("groups[{gi}].mods[{mi}]"),
                &mut report,
            );
        }

        for (zi, z) in g.zones.iter().enumerate() {
            let zloc = format!("groups[{gi}].zones[{zi}]");
            if z.keys[0] > z.keys[1] || z.keys[1] > 127 {
                report.push(
                    LintSeverity::Error,
                    LintCode::OutOfRangeKeyBounds,
                    &zloc,
                    format!("invalid key range [{}, {}]", z.keys[0], z.keys[1]),
                );
            }
            if z.root > 127 {
                report.push(
                    LintSeverity::Error,
                    LintCode::OutOfRangeKeyBounds,
                    &zloc,
                    format!("root key {} exceeds MIDI 127", z.root),
                );
            }
            if z.velocities[0] > z.velocities[1] || z.velocities[0] == 0 || z.velocities[1] > 127 {
                report.push(
                    LintSeverity::Error,
                    LintCode::OutOfRangeVelocityBounds,
                    &zloc,
                    format!(
                        "invalid velocity range [{}, {}]",
                        z.velocities[0], z.velocities[1]
                    ),
                );
            }

            let sample_frames = probed_frames.get(&normalize_rel_str(&z.sample)).copied();
            if let Some(end) = z.end
                && end > 0
                && z.start > end
            {
                report.push(
                    LintSeverity::Error,
                    LintCode::OutOfRangeZoneBounds,
                    &zloc,
                    format!("zone start {} > end {end}", z.start),
                );
            }
            if let (Some(end), Some(frames)) = (z.end, sample_frames)
                && frames > 0
                && end > frames
            {
                report.push(
                    LintSeverity::Error,
                    LintCode::OutOfRangeZoneBounds,
                    &zloc,
                    format!("zone end {end} exceeds sample frame count {frames}"),
                );
            }

            let effective_end = z.end.or(sample_frames).unwrap_or(0);
            for (li, lp) in z.loops.iter().enumerate() {
                let lloc = format!("{zloc}.loops[{li}]");
                if lp.start > lp.end {
                    report.push(
                        LintSeverity::Error,
                        LintCode::OutOfRangeLoopBounds,
                        &lloc,
                        format!("loop start {} > end {}", lp.start, lp.end),
                    );
                } else {
                    if effective_end > 0 && lp.end > effective_end {
                        report.push(
                            LintSeverity::Error,
                            LintCode::OutOfRangeLoopBounds,
                            &lloc,
                            format!(
                                "loop end {} exceeds zone/sample end {effective_end}",
                                lp.end
                            ),
                        );
                    }
                    let loop_len = lp.end - lp.start;
                    if lp.crossfade > loop_len {
                        report.push(
                            LintSeverity::Error,
                            LintCode::OutOfRangeLoopBounds,
                            &lloc,
                            format!(
                                "loop crossfade {} exceeds loop length {loop_len}",
                                lp.crossfade
                            ),
                        );
                    }
                }
            }
        }
    }

    // Validate optional AudioGraph references.
    if let Some(graph) = spec.graph.as_ref() {
        let fx_len = graph.effects.len();
        let node_len = graph.nodes.len();
        for (ei, fx) in graph.effects.iter().enumerate() {
            check_effect_impulse(
                fx,
                impulse_count,
                &format!("graph.effects[{ei}]"),
                &mut report,
            );
        }
        for (ni, node) in graph.nodes.iter().enumerate() {
            match node {
                GraphNodeSpec::GroupInput { group } => {
                    if usize::from(*group) >= spec.groups.len() {
                        report.push(
                            LintSeverity::Error,
                            LintCode::InvalidGraphReference,
                            format!("graph.nodes[{ni}]"),
                            format!(
                                "group_input references group {group} (groups: {})",
                                spec.groups.len()
                            ),
                        );
                    }
                }
                GraphNodeSpec::Bus { effects, .. } | GraphNodeSpec::Rack { effects, .. } => {
                    for &fx_id in effects {
                        if fx_id as usize >= fx_len {
                            report.push(
                                LintSeverity::Error,
                                LintCode::InvalidGraphReference,
                                format!("graph.nodes[{ni}]"),
                                format!("node references effect {fx_id} (effects: {fx_len})"),
                            );
                        }
                    }
                }
                GraphNodeSpec::Split {
                    pre_amp, post_amp, ..
                } => {
                    for &fx_id in pre_amp.iter().chain(post_amp.iter()) {
                        if fx_id as usize >= fx_len {
                            report.push(
                                LintSeverity::Error,
                                LintCode::InvalidGraphReference,
                                format!("graph.nodes[{ni}]"),
                                format!("split references effect {fx_id} (effects: {fx_len})"),
                            );
                        }
                    }
                }
                GraphNodeSpec::Mix { .. } | GraphNodeSpec::Output { .. } => {}
            }
        }
        for (ei, edge) in graph.edges.iter().enumerate() {
            if usize::from(edge.from) >= node_len || usize::from(edge.to) >= node_len {
                report.push(
                    LintSeverity::Error,
                    LintCode::InvalidGraphReference,
                    format!("graph.edges[{ei}]"),
                    format!(
                        "edge {} -> {} out of bounds (nodes: {node_len})",
                        edge.from, edge.to
                    ),
                );
            }
            if !edge.gain.is_finite() {
                report.push(
                    LintSeverity::Error,
                    LintCode::InvalidGraphReference,
                    format!("graph.edges[{ei}]"),
                    format!("edge gain {} is not finite", edge.gain),
                );
            }
        }
    }

    // Validate Performance UI (explicit arg or inline `spec.ui`).
    if let Some(ui_spec) = ui.or(spec.ui.as_ref()) {
        for issue in ui_spec.validate() {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidUiBinding,
                issue.location,
                issue.detail,
            );
        }
    }

    report
}

/// Runs [`lint_patch`] on an unpacked `*.kontra.d/` folder on disk.
pub fn lint_folder(folder_dir: &Path) -> Result<LintReport, Error> {
    let (spec, ui) = read_manifest(folder_dir)?;
    Ok(lint_patch(&spec, ui.as_ref(), folder_dir))
}

fn max_rack_len(slots: &[crate::effects_schema::EffectSlotSpec], explicit: Option<usize>) -> usize {
    let max_needed = slots
        .iter()
        .map(|s| usize::from(s.slot).saturating_add(1))
        .max()
        .unwrap_or(0);
    explicit.unwrap_or(0).max(max_needed)
}

fn check_rack_impulses(
    slots: &[crate::effects_schema::EffectSlotSpec],
    impulse_count: usize,
    rack_loc: &str,
    report: &mut LintReport,
) {
    for entry in slots {
        check_effect_impulse(
            &entry.effect,
            impulse_count,
            &format!("{rack_loc}[{}]", entry.slot),
            report,
        );
    }
}

fn check_effect_impulse(fx: &EffectSpec, impulse_count: usize, loc: &str, report: &mut LintReport) {
    if let EffectKindSpec::Convolution { impulse } = fx.kind
        && impulse != ir::Impulse::NONE
        && usize::from(impulse) >= impulse_count
    {
        report.push(
            LintSeverity::Error,
            LintCode::InvalidImpulseTarget,
            loc,
            format!("convolution references impulse {impulse} (impulses: {impulse_count})"),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn lint_group_mod_route(
    route: &ModRouteSpec,
    insert_len: usize,
    env_len: usize,
    lfo_len: usize,
    shaper_len: usize,
    blend_len: usize,
    follower_len: usize,
    zone_len: usize,
    bus_count: usize,
    loc: &str,
    report: &mut LintReport,
) {
    if !route.depth.is_finite() || !route.span.is_finite() || !route.smooth_ms.is_finite() {
        report.push(
            LintSeverity::Error,
            LintCode::InvalidModTarget,
            loc,
            "mod route contains non-finite depth, span, or smooth_ms",
        );
    }
    match route.source {
        SourceSpec::Envelope { index } if usize::from(index) >= env_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod source envelope {index} out of bounds (envelopes: {env_len})"),
            );
        }
        SourceSpec::Lfo { index } if usize::from(index) >= lfo_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod source lfo {index} out of bounds (lfos: {lfo_len})"),
            );
        }
        SourceSpec::Shaped { index } if usize::from(index) >= shaper_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod source shaper {index} out of bounds (shapers: {shaper_len})"),
            );
        }
        SourceSpec::Blend { index } if usize::from(index) >= blend_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod source blend {index} out of bounds (blends: {blend_len})"),
            );
        }
        SourceSpec::EnvelopeFollower { index } if usize::from(index) >= follower_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod source follower {index} out of bounds (followers: {follower_len})"),
            );
        }
        _ => {}
    }

    match route.target {
        ParamAddrSpec::FilterCutoff { insert }
        | ParamAddrSpec::FilterResonance { insert }
        | ParamAddrSpec::EqBandGain { insert, .. }
        | ParamAddrSpec::EffectParam { insert, .. }
            if usize::from(insert) >= insert_len =>
        {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod target insert slot {insert} out of bounds (inserts: {insert_len})"),
            );
        }
        ParamAddrSpec::EnvelopeStage {
            envelope: Some(idx),
            ..
        }
        | ParamAddrSpec::FlexStageLevel { envelope: idx, .. }
        | ParamAddrSpec::FlexStageTime { envelope: idx, .. }
        | ParamAddrSpec::FlexStageSlope { envelope: idx, .. }
            if usize::from(idx) >= env_len =>
        {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod target envelope {idx} out of bounds (envelopes: {env_len})"),
            );
        }
        ParamAddrSpec::LfoParam { lfo, .. } if usize::from(lfo) >= lfo_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod target lfo {lfo} out of bounds (lfos: {lfo_len})"),
            );
        }
        ParamAddrSpec::ZoneMix { zone, .. } if usize::from(zone) >= zone_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod target zone {zone} out of bounds (zones: {zone_len})"),
            );
        }
        ParamAddrSpec::StepModStepAmp {
            shaper: Some(idx), ..
        } if usize::from(idx) >= shaper_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod target shaper {idx} out of bounds (shapers: {shaper_len})"),
            );
        }
        ParamAddrSpec::SidechainLevel { bus: Some(b) }
            if bus_count > 0 && usize::from(b) >= bus_count =>
        {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("mod target sidechain bus {b} out of bounds (buses: {bus_count})"),
            );
        }
        _ => {}
    }
}

fn lint_bus_mod_route(
    route: &ModRouteSpec,
    insert_len: usize,
    send_len: usize,
    blend_len: usize,
    lfo_len: usize,
    loc: &str,
    report: &mut LintReport,
) {
    if !route.depth.is_finite() || !route.span.is_finite() || !route.smooth_ms.is_finite() {
        report.push(
            LintSeverity::Error,
            LintCode::InvalidModTarget,
            loc,
            "bus mod route contains non-finite depth, span, or smooth_ms",
        );
    }
    match route.source {
        SourceSpec::Blend { index } if usize::from(index) >= blend_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("bus mod source blend {index} out of bounds (blends: {blend_len})"),
            );
        }
        SourceSpec::Lfo { index } if usize::from(index) >= lfo_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("bus mod source lfo {index} out of bounds (lfos: {lfo_len})"),
            );
        }
        _ => {}
    }
    match route.target {
        ParamAddrSpec::EffectParam { insert, .. }
        | ParamAddrSpec::FilterCutoff { insert }
        | ParamAddrSpec::FilterResonance { insert }
        | ParamAddrSpec::EqBandGain { insert, .. }
            if usize::from(insert) >= insert_len =>
        {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!(
                    "bus mod target insert slot {insert} out of bounds (inserts: {insert_len})"
                ),
            );
        }
        ParamAddrSpec::BusSend { send } if usize::from(send) >= send_len => {
            report.push(
                LintSeverity::Error,
                LintCode::InvalidModTarget,
                loc,
                format!("bus mod target send {send} out of bounds (sends: {send_len})"),
            );
        }
        _ => {}
    }
}
