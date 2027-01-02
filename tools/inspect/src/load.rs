//! Inventory the v3 instrument model and the plan prepared from it.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use kontra_engine::{
    Callbacks, Engine,
    ir::{Impact, Law},
};
use kontra_stream::{Store, StoreConfig};
use serde_json::{Value, json};

use super::RATE;

/// Reuse the actual picture worker and keep only one asset resident at a time.
fn decoder(
    path: &Path,
    preferred: Option<&str>,
) -> impl FnMut(&kontra_ui_model::Asset) -> Result<Option<String>> {
    use kontra_ui_model::{AssetKind, AssetRef};
    let library = RefCell::new(super::library(path, preferred));
    let (tx, rx) = std::sync::mpsc::channel();
    let mut pictures = kontra_ui_pictures::Pictures::with_wake(
        Box::new(move |path| library.borrow_mut().read(path)),
        Arc::new(move || {
            let _ = tx.send(());
        }),
    );
    move |asset| {
        let id = AssetRef(0);
        match asset.kind {
            AssetKind::Image(meta) => {
                pictures.frame(id, &asset.path, meta, 0, 1.0);
            }
            AssetKind::TrueTypeFont => {
                pictures.outline_font(id, &asset.path);
            }
            AssetKind::BitmapFont => {
                pictures.font(id, &asset.path);
            }
        }
        while pictures.pending() > 0 {
            rx.recv().context("picture worker stopped")?;
            pictures.poll();
        }
        Ok(pictures.failures().first().map(|f| f.reason.clone()))
    }
}

/// A script without an interface: nothing is missing.
const NO_UI: &str = "no UI model";

/// Assets that were read and then failed to decode. An unresolved one is
/// counted apart.
fn undecoded(ui: &[Value]) -> usize {
    (ui.iter().filter_map(|m| m.get("assets")?.as_array()))
        .flatten()
        .filter(|a| {
            let is = |key, want| a.get(key).and_then(Value::as_str) == Some(want);
            is("decode_status", "failed") && is("read_status", "resolved")
        })
        .count()
}

pub fn run(path: &Path, decode_assets: bool) -> Result<(Value, String)> {
    let (instrument, law_applications) =
        kontra_law::collect(|| kontra_host::instrument::read_timed(path));
    let (instrument, read_time, translate_time) =
        instrument.map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    // Prepare requests samples referenced by at least one non-purged group.
    let resident_samples: HashSet<usize> = instrument
        .groups
        .iter()
        .filter(|g| !g.purged)
        .flat_map(|g| g.zones.iter().map(|z| z.sample))
        .collect();
    let samples: Vec<_> = instrument
        .samples
        .iter()
        .enumerate()
        .map(|(id, s)| {
            json!({
                "id": id, "name": s.name, "file": s.file, "offset": s.offset, "length": s.len,
                "channels": s.channels, "frames": s.frames, "rate": s.rate,
            })
        })
        .collect();
    let mut groups: Vec<_> = instrument
        .groups
        .iter()
        .enumerate()
        .map(|(id, g)| {
            json!({
                "id": id, "name": g.name, "trigger": format!("{:?}", g.trigger),
                "start_rules": format!("{:?}", g.start), "purged": g.purged,
                "stream": format!("{:?}", g.stream), "envelope": format!("{:?}", g.envelope),
                "wavetable": g.effective_wavetable().map(|w| format!("{w:?}")),
                "zones": g.zones.iter().map(|z| json!({
                    "sample": z.sample, "keys": [z.keys.start(), z.keys.end()],
                    "velocities": [z.velocities.start(), z.velocities.end()], "root": z.root,
                    "start": z.start, "end": z.end, "start_mod": z.start_mod,
                    "tune": z.tune, "volume_db": z.volume_db, "pan": z.pan,
                    "loops": format!("{:?}", z.loops), "reverse": z.reverse, "slot": z.slot,
                })).collect::<Vec<_>>(),
                "modulators": g.mods.iter().map(|m| json!({
                    "name": m.name, "slot": m.slot, "target": m.target,
                    "bypass": m.bypass, "route": super::routes::route(m.route),
                })).collect::<Vec<_>>(),
                "route_names": g.routes.iter().map(|r| json!({"slot":r.slot, "name":r.name, "names":r.names})).collect::<Vec<_>>(),
                "shapers": g.shapers.iter().map(|s| json!({"source":super::routes::source(s.source), "table":s.table})).collect::<Vec<_>>(),
                "blends": format!("{:?}", g.blends), "effects": format!("{:?}", g.inserts),
            })
        })
        .collect();
    let mut scripts: Vec<_> = instrument.scripts.iter().enumerate().map(|(slot, s)| json!({
        "original_slot": slot, "name": s.name, "dialect": format!("{:?}", s.dialect),
        "data": s.data.iter().map(|(name, bytes)| json!({"name": name, "bytes": bytes.len()})).collect::<Vec<_>>(),
        "runtime_slot": null, "compile_status": "unknown", "callbacks": null,
    })).collect();
    let parameter_laws: Vec<_> = instrument
        .slot_laws
        .iter()
        .map(|l| {
            json!({
                "rack":format!("{:?}", l.at), "slot":l.slot, "knob":format!("{:?}", l.knob),
                "field":format!("{:?}", l.field), "law":law(&l.law)
            })
        })
        .collect();
    let effects = json!({"inserts": format!("{:?}", instrument.inserts),
        "sends": format!("{:?}", instrument.sends), "main": format!("{:?}", instrument.main),
        "buses": format!("{:?}", instrument.buses), "slot_laws": format!("{:?}", instrument.slot_laws)});
    let mut store = Store::new(StoreConfig::DEFAULT).context("creating sample store")?;
    // KONTRA_DEFER_HEADS: the plugin's path, a part playable before its heads are in.
    store.defer_heads(std::env::var_os("KONTRA_DEFER_HEADS").is_some());
    let loaded = kontra_host::instrument::build(instrument, RATE, &mut store);
    let build_times = loaded.timings;
    let heads_start = std::time::Instant::now();
    let heads = store.take_heads().map(|heads| {
        let lanes = std::thread::available_parallelism().map_or(4, |n| n.get() * 3);
        std::thread::spawn(move || heads.load(lanes))
    });
    let pinned_bytes = store.pinned_bytes();
    let original_slots: Vec<_> = loaded.persist.iter().map(|vars| vars.script).collect();
    let mapping = script_mapping(scripts.len(), &original_slots, loaded.plan.scripts.len());
    let mut callback_count = 0usize;
    for (original, row) in scripts.iter_mut().enumerate() {
        let runtime = mapping
            .as_ref()
            .and_then(|slots| slots.get(original))
            .copied()
            .flatten();
        let compiled = runtime.and_then(|slot| loaded.plan.scripts.get(slot));
        if let Some(fields) = row.as_object_mut() {
            fields.insert("runtime_slot".into(), json!(runtime));
            if let Some(status) = loaded.script_statuses.get(original) {
                fields.insert("source_slot".into(), json!(status.slot));
                fields.insert("compile_error".into(), json!(status.error));
            }
            fields.insert(
                "compile_status".into(),
                json!(if compiled.is_some() {
                    "compiled"
                } else if mapping.is_some() {
                    "not_compiled"
                } else {
                    "mapping_unavailable"
                }),
            );
            if let Some(script) = compiled {
                let (entries, count) = callbacks(&script.callbacks);
                callback_count += count;
                fields.insert("callbacks".into(), entries);
                fields.insert(
                    "knob_laws".into(),
                    json!(script.knobs.iter().map(|(target, curve)|
                    json!({"target":format!("{target:?}"), "law":law(curve)})).collect::<Vec<_>>()),
                );
                fields.insert(
                    "reverb_laws".into(),
                    json!(
                        kontra_engine::ir::ReverbPar::ALL
                            .iter()
                            .enumerate()
                            .map(|(index, par)| json!({"index":index, "id":par.id(), "law":law(script.reverb_laws.get(*par))}))
                            .collect::<Vec<_>>()
                    ),
                );
                fields.insert(
                    "callback_entry_kind".into(),
                    json!(if script.is_foreign() {
                        "foreign_dispatch"
                    } else {
                        "bytecode_offset"
                    }),
                );
            }
        }
    }
    let zones = loaded.plan.zones.len();
    let prepared: HashSet<_> = loaded
        .plan
        .zones
        .iter()
        .filter_map(|z| Some((usize::try_from(z.group).ok()?, usize::from(z.member))))
        .collect();
    let mut input_zones = 0usize;
    let mut unprepared_reasons: BTreeMap<&str, usize> = BTreeMap::new();
    for (group_id, group) in groups.iter_mut().enumerate() {
        let dormant = group.get("purged").and_then(Value::as_bool) == Some(true);
        if let Some(items) = group.get_mut("zones").and_then(Value::as_array_mut) {
            input_zones += items.len();
            for (member, zone) in items.iter_mut().enumerate() {
                if let Some(fields) = zone.as_object_mut() {
                    let present = (member < usize::from(u16::MAX))
                        .then(|| prepared.contains(&(group_id, member)));
                    let reason = match present {
                        Some(true) => None,
                        _ if dormant => Some("purged_group"),
                        Some(false) => fields
                            .get("sample")
                            .and_then(Value::as_u64)
                            .and_then(|n| usize::try_from(n).ok())
                            .map(|sample| absent_reason(sample, samples.len(), &resident_samples))
                            .or(Some("unknown")),
                        None => Some("unknown"),
                    };
                    if let Some(reason) = reason {
                        *unprepared_reasons.entry(reason).or_default() += 1;
                    }
                    fields.insert("prepared".into(), json!(present));
                    fields.insert("unprepared_reason".into(), json!(reason));
                }
            }
        }
    }
    let diagnostics: Vec<_> = loaded
        .diagnostics
        .iter()
        .map(|d| {
            json!({
                "impact": format!("{:?}", d.impact), "feature": d.feature, "kind": format!("{:?}", d.kind()), "detail": d.detail,
            })
        })
        .collect();
    let plan = Arc::new(loaded.plan);
    let started = std::time::Instant::now();
    let engine = Engine::new(Arc::clone(&plan), store.client(), RATE);
    let engine_init_time = started.elapsed();
    let preferred = loaded.preferred_container.as_deref();
    let library = RefCell::new(super::library(path, preferred));
    let mut decode = decode_assets.then(|| decoder(path, preferred));
    let mut asset_cache = HashMap::<String, Option<usize>>::new();
    let metadata = |name: &str| library.borrow_mut().meta(name);
    let mut ui_time = build_times.faces;
    let mut ui = Vec::new();
    for (slot, (face, page)) in loaded.faces.iter().zip(&loaded.pages).enumerate() {
        let started = std::time::Instant::now();
        let tree = if let Some(face) = face {
            kontra_host::ui::interface(face, u8::try_from(slot)?, &engine, &metadata)
                .map_err(|e| e.to_string())
        } else if let Some(page) = page {
            Ok(kontra_host::ui::lua::tree(page, &metadata))
        } else {
            Err(NO_UI.to_owned())
        };
        ui_time += started.elapsed();
        let tree = match tree {
            Ok(tree) => tree,
            Err(error) => {
                ui.push(json!({"runtime_slot":slot, "error":error}));
                continue;
            }
        };
        let mut assets = Vec::new();
        for a in &tree.assets {
            let size = *asset_cache
                .entry(a.path.clone())
                .or_insert_with(|| library.borrow_mut().read(&a.path).map(|bytes| bytes.len()));
            let mut asset = json!({"path": a.path, "kind": format!("{:?}", a.kind),
                "found": size.map(|_| true), "bytes": size,
                "read_status": if size.is_some() { "resolved" } else { "not_resolved" }});
            if let Some(decode) = &mut decode {
                let failure = decode(a)?;
                if let Some(fields) = asset.as_object_mut() {
                    fields.insert(
                        "decode_status".into(),
                        if failure.is_some() {
                            "failed"
                        } else {
                            "decoded"
                        }
                        .into(),
                    );
                    fields.insert("decode_error".into(), failure.into());
                }
            }
            assets.push(asset);
        }
        let widgets = tree
            .widgets
            .iter()
            .map(|w| {
                json!({"name":w.name,"source_id":w.source_id,
            "kind":format!("{:?}",w.kind),"hidden":w.hidden,"enabled":w.enabled,"text":w.text,
            "details":format!("{w:?}")})
            })
            .collect::<Vec<_>>();
        ui.push(json!({"runtime_slot":slot,
            "original_slot":mapping.as_ref().and_then(|_| loaded.persist.get(slot)).map(|p| p.script),
            "widgets":widgets,"assets":assets,
            "unsupported":tree.unsupported.iter().map(|u| format!("{u:?}")).collect::<Vec<_>>() }));
    }

    let undecoded_assets = undecoded(&ui);
    let (resolved_assets, unresolved_assets) = ui
        .iter()
        .filter_map(|model| model.get("assets").and_then(Value::as_array))
        .flatten()
        .fold((0usize, 0usize), |(resolved, unresolved), asset| {
            if asset.get("read_status").and_then(Value::as_str) == Some("resolved") {
                (resolved + 1, unresolved)
            } else {
                (resolved, unresolved + 1)
            }
        });
    let callback_count = mapping.as_ref().map(|_| callback_count);
    let callback_summary =
        callback_count.map_or_else(|| "unavailable".to_owned(), |n| n.to_string());
    let mut unavailable = vec![
        "law application provenance outside instrumented Kontakt and UVI paths; UVI cross-node mapper inputs",
        "reason for unresolved UI assets",
    ];
    if !decode_assets {
        unavailable.push("whether UI assets decode (run with --decode-assets)");
    }
    if mapping.is_none() {
        unavailable.extend([
            "original-to-runtime script slot mapping",
            "script callbacks",
        ]);
    }
    let unanswered = format!("{:?}", engine.unhandled_actions());
    let unanswered_pars: Vec<_> = (engine.unanswered_pars().into_iter())
        .map(|([par, group, slot, generic], calls)| {
            // An engine-parameter id is a symbol of the script that passed
            // it, so an address is named by every script that resolves its id
            // to an engine parameter, as the engine compiled it.
            let n = usize::try_from(par - kontra_ksp::SYMBOL_BASE).ok();
            let mut names: Vec<&str> = (loaded.symbols.iter())
                .filter_map(|s| s.get(n?).map(|n| &**n))
                .filter(|n| n.starts_with("$ENGINE_PAR"))
                .collect();
            names.dedup();
            json!({"par": par, "names": names, "group": group, "slot": slot, "generic": generic, "calls": calls})
        })
        .collect();
    let faults = format!("{:?}", engine.script_faults());
    let impact = |want| {
        (loaded.diagnostics.iter())
            .filter(|d| d.impact == want)
            .count()
    };
    let gaps = engine.runtime_gaps();
    // Counts only what this command looked at; `unavailable` names the rest.
    let losses = [
        ("broken diagnostics", impact(Impact::Broken)),
        ("audible diagnostics", impact(Impact::Audible)),
        ("cosmetic diagnostics", impact(Impact::Cosmetic)),
        (
            "failed zones",
            (loaded.load_summary.unprepared_reasons.iter())
                .map(|(_, n)| n)
                .sum::<usize>()
                .max(input_zones.saturating_sub(zones + loaded.load_summary.zones_dormant)),
        ),
        (
            "scripts not compiled",
            (loaded.script_statuses.iter())
                .filter(|s| !s.compiled)
                .count(),
        ),
        (
            "interfaces not built",
            (ui.iter().filter_map(|m| m.get("error")?.as_str()))
                .filter(|e| *e != NO_UI)
                .count(),
        ),
        (
            "interface gaps",
            (ui.iter().filter_map(|m| m.get("unsupported")?.as_array()))
                .map(Vec::len)
                .sum(),
        ),
        ("unresolved interface assets", unresolved_assets),
        ("undecodable interface assets", undecoded_assets),
        ("unhandled script actions", engine.unhandled_actions().len()),
        (
            "engine parameter gaps",
            gaps.par_gaps().len() + usize::from(gaps.par_gaps_overflow_calls > 0),
        ),
        (
            "scripts with faults",
            (engine.script_slot_faults().into_iter().flatten())
                .filter(|f| *f != kontra_engine::Faults::default())
                .count(),
        ),
    ];
    let losses: BTreeMap<&str, usize> = losses.into_iter().filter(|(_, n)| *n > 0).collect();
    let summary = format!(
        "{}\n  samples: {}; groups: {}; zones: {} translated / {} prepared; scripts: {}; UI models: {}\n  unprepared zones by reason: {unprepared_reasons:?}\n  diagnostics: {}; init unanswered: {}; unanswered engine parameters: {}; script faults: {}\n  compiled callback/dispatch entries: {callback_summary}; referenced UI assets: {resolved_assets} resolved / {unresolved_assets} not resolved\n  recorded translator law applications: {}; other law provenance unavailable\n",
        loaded.name,
        samples.len(),
        groups.len(),
        input_zones,
        zones,
        scripts.len(),
        ui.len(),
        diagnostics.len(),
        unanswered,
        unanswered_pars.len(),
        faults,
        law_applications.len()
    );
    let first_note = read_time
        + translate_time.unwrap_or_default()
        + build_times.files
        + build_times.prepare
        + build_times.scripts
        + engine_init_time;
    let heads_time = heads.map(|h| {
        let _ = h.join();
        heads_start.elapsed()
    });
    let timings = json!({"time_to_first_note_seconds": first_note.as_secs_f64(), "heads_seconds": heads_time.map(|t| t.as_secs_f64()), "read_seconds": read_time.as_secs_f64(),"translate_seconds": translate_time.map(|t| t.as_secs_f64()), "file_open_seconds": build_times.files.as_secs_f64(), "prepare_seconds": build_times.prepare.as_secs_f64(), "script_seconds": build_times.scripts.as_secs_f64(), "engine_init_seconds": engine_init_time.as_secs_f64(), "ui_seconds": ui_time.as_secs_f64(), "pinned_bytes": pinned_bytes});
    let summary = format!(
        "{summary}  known losses: {}\n  load stages: {timings}\n",
        if losses.is_empty() {
            "none".to_owned()
        } else {
            format!("{losses:?}")
        }
    );
    Ok((
        json!({"timings": timings, "schema_version": 1, "command": "load", "instrument": path,
        "engine": "v3", "result": {"name": loaded.name, "samples": samples, "groups": groups,
        "dormant_zones":loaded.load_summary.zones_dormant, "failed_zone_reasons":loaded.load_summary.unprepared_reasons, "translated_zones": input_zones, "prepared_zones": zones, "unprepared_reasons": unprepared_reasons, "effects": effects, "slot_parameter_laws": parameter_laws, "scripts": scripts, "ui": ui,
        "no_known_losses": losses.is_empty(), "known_losses": losses,
        "diagnostics": diagnostics, "init_unanswered": unanswered, "init_unanswered_pars": unanswered_pars, "script_faults": faults,
        "laws": null, "law_applications": law_applications.iter().map(|a| json!({"law_id":a.id.0, "location":a.location, "input":a.input, "output":a.output})).collect::<Vec<_>>(), "law_coverage":"partial: Kontakt group/zone gain-pan-tune, group envelopes/release counter, timed envelopes/LFO/flex gate/EQ, external volume/lag/EQ/LFO rate/shapers saved EQ/filters, compressor/limiter, time floor, stream and filter lookups; UVI keygroup/zone gain-pan-tune, amplitude/AHD envelopes, LFO shape, matrix cell, filter and key/velocity fades", "compiled_callback_count": callback_count, "script_mapping_available": mapping.is_some(), "unavailable": unavailable}}),
        summary,
    ))
}

/// The curve as retained in the IR; no translator provenance is inferred.
pub(crate) fn law(curve: &Law) -> Value {
    match curve {
        Law::Linear { lo, hi } => json!({"kind":"linear", "lo":lo, "hi":hi}),
        Law::Exp { lo, hi } => json!({"kind":"exp", "lo":lo, "hi":hi}),
        Law::ExpAffine {
            base,
            offset,
            factor,
            shift,
            scale,
        } => {
            json!({"kind":"exp_affine", "base":base, "offset":offset, "factor":factor, "shift":shift, "scale":scale})
        }
        Law::Exp2Index {
            origin,
            divisor,
            offset,
            scale,
        } => {
            json!({"kind":"exp2_index", "origin":origin, "divisor":divisor, "offset":offset, "scale":scale})
        }
        Law::PowIndex {
            base,
            origin,
            divisor,
            scale,
        } => {
            json!({"kind":"pow_index", "base":base, "origin":origin, "divisor":divisor, "scale":scale})
        }
        Law::Db { lo, hi } => json!({"kind":"db", "lo":lo, "hi":hi}),
        Law::Power { lo, hi, exponent } => {
            json!({"kind":"power", "lo":lo, "hi":hi, "exponent":exponent})
        }
        Law::IntegerPower { exponent, bipolar } => {
            json!({"kind":"integer_power", "exponent":exponent, "bipolar":bipolar})
        }
        Law::Sine { power } => json!({"kind":"sine", "power":power}),
        Law::Table(values) => json!({"kind":"table", "values":values.iter().collect::<Vec<_>>() }),
        Law::Breakpoints(points) => {
            json!({"kind":"breakpoints", "points":points.iter().map(|(x,y,curve)| json!({"x":x, "y":y, "curve":curve})).collect::<Vec<_>>() })
        }
        Law::Formula(id) => json!({"kind":"formula", "id":format!("{id:?}")}),
    }
}

/// Original-to-runtime mapping from the host's preserved original script IDs.
fn script_mapping(
    original_count: usize,
    original_slots: &[usize],
    compiled_count: usize,
) -> Option<Vec<Option<usize>>> {
    if original_slots.len() != compiled_count {
        return None;
    }
    let mut result = vec![None; original_count];
    for (runtime, &original) in original_slots.iter().enumerate() {
        let target = result.get_mut(original)?;
        if target.is_some() {
            return None;
        }
        *target = Some(runtime);
    }
    Some(result)
}

/// The compiled engine dispatch entries; null means no entry was compiled.
fn callbacks(c: &Callbacks) -> (Value, usize) {
    let entries = [
        c.init,
        c.note,
        c.release,
        c.controller,
        c.persistence_changed,
        c.listener,
        c.pgs_changed,
        c.ui_controls,
        c.async_complete,
        c.widget,
    ];
    let count = entries.iter().filter(|e| e.is_some()).count()
        + c.ui_control.iter().filter(|(_, e)| e.is_some()).count();
    (
        json!({"init":c.init,"note":c.note,"release":c.release,"controller":c.controller,
        "persistence_changed":c.persistence_changed,"listener":c.listener,"pgs_changed":c.pgs_changed,
        "ui_controls":c.ui_controls,"async_complete":c.async_complete,"widget_dispatch":c.widget,
        "ui_control":c.ui_control.iter().map(|(id,entry)| json!({"control_id":id,"entry":entry})).collect::<Vec<_>>()}),
        count,
    )
}

/// Mirrors the prepare path's sample admission, without attributing an I/O error
/// to one of its open/load stages when the plan does not retain that detail.
fn absent_reason(sample: usize, sample_count: usize, resident: &HashSet<usize>) -> &'static str {
    if sample >= sample_count {
        "invalid_sample_index"
    } else if !resident.contains(&sample) {
        "sample_only_referenced_by_purged_groups"
    } else {
        "resident_sample_unavailable"
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use kontra_engine::ir::FormulaId;

    #[test]
    fn a_load_says_what_it_lost_and_what_it_did_not_look_at() {
        let dir = std::env::temp_dir().join(format!("kontra-inspect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tone.sfz");
        let load = |text: &str| {
            std::fs::write(&path, text).unwrap();
            run(&path, false).unwrap()
        };
        let (whole, summary) = load("<region> sample=*sine key=60\n");
        assert_eq!(whole["result"]["no_known_losses"], true, "{summary}");
        assert!(summary.contains("known losses: none"), "{summary}");
        let unavailable = whole["result"]["unavailable"].to_string();
        assert!(unavailable.contains("--decode-assets"), "{unavailable}");

        let (partial, summary) =
            load("<region> sample=*sine key=60\n<region> sample=gone.wav key=61\n");
        assert_eq!(partial["result"]["no_known_losses"], false, "{summary}");
        assert!(!summary.contains("known losses: none"), "{summary}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_corrupt_asset_is_a_loss_and_a_missing_one_is_not_counted_twice() {
        let asset = |read, decode| json!({"read_status": read, "decode_status": decode});
        let ui = [json!({"assets": [
            asset("resolved", "decoded"),
            asset("resolved", "failed"),
            asset("not_resolved", "failed"),
        ]})];
        assert_eq!(undecoded(&ui), 1);
    }

    #[test]
    fn law_shapes_preserve_parameters_and_points() {
        assert_eq!(
            law(&Law::IntegerPower {
                exponent: 3,
                bipolar: false
            }),
            json!({"kind":"integer_power", "exponent":3, "bipolar":false})
        );
        assert_eq!(
            law(&Law::ExpAffine {
                base: 10.0,
                offset: -0.5,
                factor: 3.0,
                shift: 0.0,
                scale: 1.0
            }),
            json!({"kind":"exp_affine", "base":10.0, "offset":-0.5, "factor":3.0, "shift":0.0, "scale":1.0})
        );
        assert_eq!(
            law(&Law::PowIndex {
                base: 2.0,
                origin: 69.0,
                divisor: 12.0,
                scale: 440.0
            }),
            json!({"kind":"pow_index", "base":2.0, "origin":69.0, "divisor":12.0, "scale":440.0})
        );
        assert_eq!(
            law(&Law::Formula(FormulaId::AttackShape)),
            json!({"kind":"formula", "id":"AttackShape"})
        );
        assert_eq!(
            law(&Law::Exp2Index {
                origin: 0.0,
                divisor: 60.0,
                offset: -20.0,
                scale: 1.0
            }),
            json!({"kind":"exp2_index", "origin":0.0, "divisor":60.0, "offset":-20.0, "scale":1.0})
        );
        assert_eq!(
            law(&Law::Sine { power: 2.0 }),
            json!({"kind":"sine", "power":2.0})
        );
        assert_eq!(
            law(&Law::Power {
                lo: 1.0,
                hi: 4.0,
                exponent: 0.5
            }),
            json!({"kind":"power", "lo":1.0, "hi":4.0, "exponent":0.5})
        );
        assert_eq!(
            law(&Law::Table(vec![0.0, 2.0].into())),
            json!({"kind":"table", "values":[0.0, 2.0]})
        );
        assert_eq!(
            law(&Law::Breakpoints(vec![(0.0, 1.0, 0.25)].into())),
            json!({"kind":"breakpoints", "points":[{"x":0.0,"y":1.0,"curve":0.25}]})
        );
    }

    #[test]
    fn script_mapping_preserves_gaps_and_rejects_inconsistent_host_data() {
        assert_eq!(
            script_mapping(4, &[0, 2, 3], 3),
            Some(vec![Some(0), None, Some(1), Some(2)])
        );
        assert_eq!(script_mapping(2, &[0, 0], 2), None);
        assert_eq!(script_mapping(2, &[3], 1), None);
        assert_eq!(script_mapping(2, &[0], 2), None);
    }

    #[test]
    fn callbacks_distinguish_absent_entries_from_zero_offset() {
        let c = Callbacks {
            init: Some(0),
            controller: Some(9),
            ui_control: vec![(17, None), (18, Some(20))],
            ..Callbacks::default()
        };
        let (value, count) = callbacks(&c);
        assert_eq!(count, 3);
        assert_eq!(value["init"], json!(0));
        assert!(value["note"].is_null());
        assert!(value["ui_control"][0]["entry"].is_null());
        assert_eq!(value["ui_control"][1]["entry"], json!(20));
    }

    #[test]
    fn absent_zone_reasons_follow_prepare_sample_admission() {
        let resident = HashSet::from([1]);
        assert_eq!(
            absent_reason(0, 2, &resident),
            "sample_only_referenced_by_purged_groups"
        );
        assert_eq!(
            absent_reason(1, 2, &resident),
            "resident_sample_unavailable"
        );
        assert_eq!(absent_reason(2, 2, &resident), "invalid_sample_index");
    }
}
