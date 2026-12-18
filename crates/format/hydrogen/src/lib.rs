//! Hydrogen (`.h2drumkit` `tar.gz` / `.tar` and loose `drumkit.xml`) drumkit
//! translator into KONTRA's shared [`kontra_ir::Instrument`] model (`#1558`).

#![forbid(unsafe_code)]

mod archive;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub use archive::MAX_ARCHIVE_BYTES;
use archive::{
    MAX_XML_BYTES, SampleSource, io_err, is_ustar_header, open_tar_source, read_bounded_file,
};
use kontra_format::builder::{GroupBuilder, InstrumentBuilder, SamplePool, ZoneBuilder};
use kontra_format::math::gain_to_db;
use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, Notes, ProtectionStatus,
    ScanEntry, ScanSink, scan_dir,
};
use kontra_ir as ir;
use roxmltree::Node;

const ENVELOPE_RATE_HZ: f32 = 44_100.0;
const MIN_RELEASE_S: f32 = 0.001;

/// Hydrogen drumkit format plugin for [`kontra_format::Registry`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Hydrogen;

impl Hydrogen {
    pub const ID: FormatId = FormatId::Hydrogen;
}

/// Returns `true` if `path` is a `.h2drumkit` archive or loose `drumkit.xml`.
#[must_use]
pub fn is_hydrogen(path: &Path) -> bool {
    is_h2drumkit_ext(path) || is_drumkit_xml_name(path)
}

fn is_h2drumkit_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("h2drumkit"))
}

fn is_drumkit_xml_name(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("drumkit.xml"))
}

/// Loads and translates a `.h2drumkit` archive or loose `drumkit.xml` file.
pub fn read_file(path: &Path) -> Result<ir::Instrument, FormatError> {
    let meta = std::fs::metadata(path).map_err(|e| io_err(path, e))?;
    let mut head = [0u8; 264];
    let head_len = File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| io_err(path, e))?;
    let head_slice = head.get(..head_len).unwrap_or(&[]);
    let is_gzip = head_slice.starts_with(&[0x1F, 0x8B]);
    let is_tar = is_ustar_header(head_slice);

    let (xml_bytes, source) = if is_gzip || is_tar {
        open_tar_source(path, meta.len(), meta.modified().ok(), is_gzip)?
    } else {
        let raw = read_bounded_file(path, MAX_XML_BYTES)?;
        let base = path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        (raw, SampleSource::Dir(base))
    };
    translate_bytes(path, &xml_bytes, &source)
}

fn translate_bytes(
    source_path: &Path,
    xml_bytes: &[u8],
    samples: &SampleSource,
) -> Result<ir::Instrument, FormatError> {
    let stripped = xml_bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(xml_bytes);
    let xml_text = String::from_utf8_lossy(stripped);
    let doc = roxmltree::Document::parse(&xml_text)
        .map_err(|e| FormatError::malformed(source_path, "drumkit.xml", e.to_string()))?;
    let root = doc.root_element();
    if root.tag_name().name() != "drumkit_info" {
        return Err(FormatError::malformed(
            source_path,
            "drumkit.xml",
            "missing <drumkit_info>",
        ));
    }

    let fallback = if is_drumkit_xml_name(source_path) {
        source_path.parent().and_then(Path::file_name)
    } else {
        source_path.file_stem()
    }
    .map_or_else(
        || "Hydrogen Kit".to_owned(),
        |s| s.to_string_lossy().into_owned(),
    );
    let kit_name = child_text(root, "name")
        .filter(|s| !s.is_empty())
        .unwrap_or(&fallback);

    let mut notes = Notes::default();
    let mut pool = SamplePool::new();
    let mut builder = InstrumentBuilder::new(kit_name).source_path(source_path);
    let Some(inst_list) = child_elem(root, "instrumentList") else {
        let mut inst = builder.build(notes);
        inst.diagnostics.extend(ir::validate(&inst));
        return Ok(inst);
    };

    let mut mute_members: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    let mut group_mute_tags: Vec<(usize, i32, usize)> = Vec::new();
    let mut next_zone_id = 0u32;

    for (pos, inst_node) in inst_list
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "instrument")
        .enumerate()
    {
        let id_label = child_text(inst_node, "id").unwrap_or("0");
        let inst_name = child_text(inst_node, "name")
            .filter(|s| !s.is_empty())
            .map_or_else(|| format!("Instrument {id_label}"), str::to_owned);
        let volume = child_f32(inst_node, "volume").unwrap_or(1.0).max(0.0);
        let gain = child_f32(inst_node, "gain").unwrap_or(1.0).max(0.0);
        let is_muted = child_bool(inst_node, "isMuted").unwrap_or(false);
        let apply_velocity = child_bool(inst_node, "applyVelocity").unwrap_or(true);
        let (pan, pan_gain) = parse_pan(inst_node);
        let default_note = u8::try_from((36usize.saturating_add(pos)).min(127)).unwrap_or(127);
        let midi_note = child_i32(inst_node, "midiOutNote")
            .and_then(|n| u8::try_from(n.clamp(0, 127)).ok())
            .unwrap_or(default_note);

        let attack_s = (child_f32(inst_node, "Attack").unwrap_or(0.0) / ENVELOPE_RATE_HZ).max(0.0);
        let decay_s = (child_f32(inst_node, "Decay").unwrap_or(0.0) / ENVELOPE_RATE_HZ).max(0.0);
        let sustain = child_f32(inst_node, "Sustain")
            .unwrap_or(1.0)
            .clamp(0.0, 1.0);
        let release_s = (child_f32(inst_node, "Release").unwrap_or(1000.0) / ENVELOPE_RATE_HZ)
            .max(MIN_RELEASE_S);
        let random_pitch = child_f32(inst_node, "randomPitchFactor")
            .unwrap_or(0.0)
            .max(0.0);
        let filter_fx = build_filter(inst_node);

        let mute_group = child_i32(inst_node, "muteGroup").filter(|&mg| mg >= 0);
        let vg_idx = mute_group.map(|mg| {
            let idx = builder.push_voice_group(ir::VoiceGroup {
                voices: 1,
                per_note: true,
                fade_ms: 5.0,
                ..ir::VoiceGroup::DEFAULT
            });
            mute_members.entry(mg).or_default().push(idx);
            idx
        });

        for (comp_idx, (comp_gain, mut layers)) in
            collect_components(inst_node).into_iter().enumerate()
        {
            if layers.is_empty() {
                continue;
            }
            layers.sort_by(|a, b| {
                a.min
                    .total_cmp(&b.min)
                    .then_with(|| a.max.total_cmp(&b.max))
            });
            let mut valid = Vec::with_capacity(layers.len());
            let mut valid_specs = Vec::with_capacity(layers.len());
            for layer in layers {
                let (sample_idx, frames) = samples.register(&layer.filename, &mut pool, &mut notes);
                if frames > 0 {
                    valid_specs.push(layer.clone());
                    valid.push((layer, sample_idx, frames));
                }
            }
            if valid.is_empty() {
                continue;
            }
            let vel_ranges = monotonic_velocity_ranges(&valid_specs);
            let group_db = linear_to_db(volume * gain * pan_gain * comp_gain);
            let label = if comp_idx == 0 {
                inst_name.clone()
            } else {
                format!("{inst_name} #{comp_idx}")
            };

            let mut gb = GroupBuilder::new(label)
                .gain_db(group_db)
                .pan(pan)
                .keytrack(0.0)
                .adsr(attack_s, decay_s, sustain, release_s)
                .one_shot(false)
                .voice_group(vg_idx);
            if apply_velocity {
                gb = gb.with_velocity_tracking(1.0);
            }
            if let Some(fx) = filter_fx.clone() {
                gb = gb.add_insert(fx);
            }
            if random_pitch > 0.0 {
                let route = ir::ModRoute::new(
                    ir::Source::Random { bipolar: true },
                    ir::ParamAddr::Pitch,
                    1.0,
                )
                .span(random_pitch);
                gb = gb.add_mod(ir::Mod {
                    name: "random_pitch".into(),
                    slot: 1,
                    target: 0,
                    bypass: false,
                    route,
                });
            }

            for ((layer, sample_idx, frames), vel_range) in valid.into_iter().zip(vel_ranges) {
                gb = gb.add_zone(
                    ZoneBuilder::new(sample_idx, frames)
                        .id(next_zone_id)
                        .key(midi_note)
                        .velocities(vel_range)
                        .gain_db(linear_to_db(layer.gain))
                        .tune(layer.pitch)
                        .build(),
                );
                next_zone_id = next_zone_id.saturating_add(1);
            }
            let mut ir_group = gb.build();
            ir_group.muted = is_muted;
            let g_idx = builder.push_group(ir_group);
            if let (Some(mg), Some(vg)) = (mute_group, vg_idx) {
                group_mute_tags.push((g_idx, mg, vg));
            }
        }
    }

    for (g_idx, mg, own_vg) in group_mute_tags {
        if let (Some(peers), Some(group)) =
            (mute_members.get(&mg), builder.groups_mut().get_mut(g_idx))
        {
            group.off_by = peers.iter().copied().filter(|&vg| vg != own_vg).collect();
        }
    }

    let mut instrument = builder.samples(pool.into_samples()).build(notes);
    instrument.diagnostics.extend(ir::validate(&instrument));
    Ok(instrument)
}

fn build_filter(inst_node: Node<'_, '_>) -> Option<ir::Effect> {
    if !child_bool(inst_node, "filterActive").unwrap_or(false) {
        return None;
    }
    let raw_cutoff = child_f32(inst_node, "filterCutoff").unwrap_or(1.0);
    let hz = if raw_cutoff <= 1.0 {
        20.0 * 1000.0_f32.powf(raw_cutoff.clamp(0.0, 1.0))
    } else {
        raw_cutoff.clamp(20.0, 22_000.0)
    };
    let res = child_f32(inst_node, "filterResonance")
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    let damping = 1.0 / (0.707 + res * 8.0);
    Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz,
            stages: 1,
            ladder: None,
            damping: [damping; 3],
            gain: 1.0,
            octaves: 10.0,
            q_octaves: 4.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })
}

#[derive(Clone, Debug)]
struct LayerSpec {
    filename: String,
    min: f32,
    max: f32,
    gain: f32,
    pitch: f64,
}

fn collect_components(inst_node: Node<'_, '_>) -> Vec<(f32, Vec<LayerSpec>)> {
    let mut out = Vec::new();
    for comp in inst_node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "instrumentComponent")
    {
        let comp_gain = child_f32(comp, "gain").unwrap_or(1.0).max(0.0);
        let layers = collect_layers(comp);
        if !layers.is_empty() {
            out.push((comp_gain, layers));
        }
    }
    let direct = collect_layers(inst_node);
    if !direct.is_empty() {
        out.push((1.0, direct));
    }
    out
}

fn collect_layers(parent: Node<'_, '_>) -> Vec<LayerSpec> {
    parent
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "layer")
        .filter_map(|layer| {
            let filename = child_text(layer, "filename")?.trim().to_owned();
            let min = child_f32(layer, "min").unwrap_or(0.0).clamp(0.0, 1.0);
            let raw_max = child_f32(layer, "max").unwrap_or(1.0).clamp(0.0, 1.0);
            let max = raw_max.max(min);
            (!filename.is_empty()).then(|| LayerSpec {
                filename,
                min,
                max,
                gain: child_f32(layer, "gain").unwrap_or(1.0).max(0.0),
                pitch: f64::from(child_f32(layer, "pitch").unwrap_or(0.0)),
            })
        })
        .collect()
}

fn vel_to_midi(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 127.0).round().clamp(1.0, 127.0) as u8
}

fn monotonic_velocity_ranges(layers: &[LayerSpec]) -> Vec<std::ops::RangeInclusive<u8>> {
    let mut buckets: Vec<(f32, f32, usize)> = Vec::with_capacity(layers.len());
    for layer in layers {
        if let Some(last) = buckets.last_mut()
            && (last.0 - layer.min).abs() <= f32::EPSILON
            && (last.1 - layer.max).abs() <= f32::EPSILON
        {
            last.2 = last.2.saturating_add(1);
        } else {
            buckets.push((layer.min, layer.max, 1));
        }
    }
    let total = buckets.len();
    let mut out = Vec::with_capacity(layers.len());
    let mut prev_hi = 0u8;
    let mut prev_max = 0.0f32;
    for (idx, &(min, max, count)) in buckets.iter().enumerate() {
        let rem = total.saturating_sub(1).saturating_sub(idx).min(126) as u8;
        let upper = 127u8.saturating_sub(rem).max(1);
        let lo = if idx == 0 {
            if min > 0.0 {
                vel_to_midi(min).min(upper)
            } else {
                1
            }
        } else {
            let next_lo = prev_hi.saturating_add(1).min(127);
            if min > prev_max {
                next_lo.max(vel_to_midi(min).min(upper.max(next_lo)))
            } else {
                next_lo
            }
        };
        let max_allowed = upper.max(lo);
        let hi = if idx.saturating_add(1) == total {
            if max < 1.0 {
                vel_to_midi(max).max(lo)
            } else {
                127
            }
        } else {
            vel_to_midi(max).clamp(lo, max_allowed)
        };
        prev_hi = hi;
        prev_max = max;
        for _ in 0..count {
            out.push(lo..=hi);
        }
    }
    out
}

fn parse_pan(inst_node: Node<'_, '_>) -> (f32, f32) {
    if let Some(pan) = child_f32(inst_node, "pan") {
        return (pan.clamp(-1.0, 1.0), 1.0);
    }
    let (pan_l, pan_r) = (child_f32(inst_node, "pan_L"), child_f32(inst_node, "pan_R"));
    if pan_l.is_some() || pan_r.is_some() {
        let (l, r) = (
            pan_l.unwrap_or(1.0).clamp(0.0, 1.0),
            pan_r.unwrap_or(1.0).clamp(0.0, 1.0),
        );
        let sum = l + r;
        let pan = if sum > 1e-6 {
            ((r - l) / sum).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        return (pan, l.max(r));
    }
    (0.0, 1.0)
}

fn linear_to_db(gain: f32) -> f32 {
    if gain <= 0.0 {
        -144.0
    } else {
        gain_to_db(gain)
    }
}

fn child_elem<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> Option<Node<'a, 'i>> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == tag)
}

fn child_text<'a>(node: Node<'a, '_>, tag: &str) -> Option<&'a str> {
    child_elem(node, tag)?.text().map(str::trim)
}

fn child_f32(node: Node<'_, '_>, tag: &str) -> Option<f32> {
    child_text(node, tag)?
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn child_i32(node: Node<'_, '_>, tag: &str) -> Option<i32> {
    child_text(node, tag)?.parse::<i32>().ok()
}

fn child_bool(node: Node<'_, '_>, tag: &str) -> Option<bool> {
    let raw = child_text(node, tag)?;
    if raw.eq_ignore_ascii_case("true") || raw == "1" {
        Some(true)
    } else if raw.eq_ignore_ascii_case("false") || raw == "0" {
        Some(false)
    } else {
        None
    }
}

impl Format for Hydrogen {
    fn id(&self) -> FormatId {
        Self::ID
    }

    fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
        let h2_ext = is_h2drumkit_ext(path);
        let xml_name = is_drumkit_xml_name(path);
        let is_archive = head.starts_with(&[0x1F, 0x8B]) || is_ustar_header(head);
        let text = kontra_format::head_text(head).trim_start();
        let has_tag = text.contains("<drumkit_info");
        let starts_xml = text.starts_with("<?xml") || text.starts_with('<');
        if h2_ext {
            if is_archive || has_tag {
                Confidence::Exact
            } else {
                Confidence::Extension
            }
        } else if xml_name {
            if has_tag || starts_xml {
                Confidence::Exact
            } else {
                Confidence::Extension
            }
        } else if has_tag {
            Confidence::Header
        } else {
            Confidence::None
        }
    }

    fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
        scan_dir(root, out, |path, sink| {
            let name = if is_h2drumkit_ext(path) {
                Some(
                    path.file_stem()
                        .map_or_else(String::new, |s| s.to_string_lossy().into_owned()),
                )
            } else if is_drumkit_xml_name(path) {
                Some(path.parent().and_then(Path::file_name).map_or_else(
                    || "drumkit".to_owned(),
                    |s| s.to_string_lossy().into_owned(),
                ))
            } else {
                None
            };
            if let Some(name) = name {
                sink.entry(ScanEntry {
                    format: Self::ID,
                    path: path.to_path_buf(),
                    name,
                    protection: ProtectionStatus::Open,
                });
            }
        })
    }

    fn load(&self, entry: &EntryRef, cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError> {
        let inst = read_file(&entry.full_path())?;
        cx.diag.record_diagnostics(&inst.diagnostics);
        Ok(inst)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn spec(min: f32, max: f32) -> LayerSpec {
        LayerSpec {
            filename: "x.wav".into(),
            min,
            max: max.max(min),
            gain: 1.0,
            pitch: 0.0,
        }
    }

    #[test]
    fn velocity_ranges_handle_stacked_layers_narrow_subranges_inverted_bounds_and_256_plus_layers()
    {
        // Single narrow sub-range is respected instead of stretching to 1..=127.
        assert_eq!(monotonic_velocity_ranges(&[spec(0.5, 0.8)]), vec![64..=102]);
        // Inverted max < min clamps max = min.
        assert_eq!(monotonic_velocity_ranges(&[spec(0.5, 0.2)]), vec![64..=64]);
        // Stacked layers with identical (min, max) share identical [lo..=hi] spans.
        assert_eq!(
            monotonic_velocity_ranges(&[spec(0.0, 0.5), spec(0.0, 0.5), spec(0.5, 1.0)]),
            vec![1..=64, 1..=64, 65..=127]
        );
        // >256 distinct layers saturate rem.min(126) as u8 cleanly without wrapping.
        let many: Vec<LayerSpec> = (0..300)
            .map(|i| {
                let lo = i as f32 / 300.0;
                let hi = (i + 1) as f32 / 300.0;
                spec(lo, hi)
            })
            .collect();
        let ranges = monotonic_velocity_ranges(&many);
        assert_eq!(ranges.len(), 300);
        assert!(
            ranges
                .iter()
                .all(|r| *r.start() >= 1 && *r.start() <= *r.end() && *r.end() <= 127)
        );
        assert_eq!(ranges[0], 1..=1);
        assert_eq!(ranges[299], 127..=127);
    }
}
