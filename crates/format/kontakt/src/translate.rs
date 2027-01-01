//! A Kontakt program as the instrument model: groups, zones, start rules,
//! envelopes and scripts. Kontakt stores gains and tunes as ratios.

use std::collections::HashMap;
use std::path::Path;

use kontra_format::Notes;
use kontra_ir as ir;
use ni_file::kontakt::KontaktChunks;
use ni_file::kontakt::objects::{
    BParScript, Group, GroupList, InternalModArray16, LoopArray, Modulator, StartCriteriaList,
    StartCriteriaParams, VoiceGroups, VoiceLimit, ZoneList, ZoneSlices,
};

use crate::Error;
use crate::external::external;
use crate::laws;
use crate::resources::Resources;
use crate::samples::Resolver;
use crate::timed::{knob_route, knob_routes, timed};

const GROUP_LIST: u16 = 0x33;
const ZONE_LIST: u16 = 0x34;
const ZONE_SLICES: u16 = 0x35;
const LOOPS: u16 = 0x39;
const INTERNAL_MODS: u16 = 0x3b;
const GROUP_DYNAMICS: u16 = 0x4a;
const SCRIPT: u16 = 6;
const VOICE_GROUPS: u16 = 0x32;
const START_CRITERIA: u16 = 0x38;
/// The browser's preview data.
const QUICK_BROWSE: u16 = 0x4e;

fn zone_loops(
    chunk: Option<&ni_file::kontakt::Chunk>,
    muted: bool,
    notes: &mut Notes,
) -> Result<Option<LoopArray>, ni_file::Error> {
    match chunk.map(LoopArray::try_from).transpose() {
        Ok(loops) => Ok(loops),
        Err(e) if muted => {
            notes.add(ir::Impact::Audible, "muted zone loops", e);
            Ok(None)
        }
        Err(e) => Err(e),
    }
}
/// Stored fields the translator maps, and those that are editor state only.
// `unknown_tail` is the opaque public suffix every program stores.
#[cfg(test)]
const USED_PROGRAM: &[&str] = &[
    "name",
    "transpose",
    "volume",
    "pan",
    "tune",
    "dfd_channel_preload_size",
    "low_key",
    "high_key",
    "low_velocity",
    "high_velocity",
    "default_key_switch",
];
#[cfg(test)]
const COSMETIC_PROGRAM: &[&str] = &[
    "unknown_tail",
    "loading_flags",
    "num_bytes_samples_total",
    "library_id",
    "fingerprint",
    "cat_icon_idx",
    "instrument_credits",
    "instrument_author",
    "instrument_url",
    "instrument_cat1",
    "instrument_cat2",
    "instrument_cat3",
    "resource_container_filename",
    "wallpaper_filename",
];
#[cfg(test)]
const USED_GROUP: &[&str] = &[
    "name",
    "volume",
    "pan",
    "tune",
    "key_tracking",
    "release_trigger",
    "rls_trig_counter",
    "start_criteria",
    "voice_group_index",
    "muted",
    "soloed",
    "midi_channel",
    "interp_quality",
    "fx_idx_amp_split_point",
    "release_trigger_note_monophonic",
    "reverse",
];
#[cfg(test)]
const COSMETIC_GROUP: &[&str] = &[];
#[cfg(test)]
const USED_ZONE: &[&str] = &[
    "sample_start",
    "sample_end",
    "sample_start_mod_range",
    "low_velocity",
    "high_velocity",
    "low_key",
    "high_key",
    "fade_low_velocity",
    "fade_high_velocity",
    "fade_low_key",
    "fade_high_key",
    "root_key",
    "zone_volume",
    "zone_pan",
    "zone_tune",
    "sample_present",
    "filename_id",
    "sample_rate",
    "num_channels",
    "num_frames",
];
// The sample header's own copies (`root_note`, `tuning`, format); the zone's
// `root_key` and `zone_tune` carry what plays.
// `filename_prefix` is the sample's name prefix; the file table resolves the sample.
#[cfg(test)]
const COSMETIC_ZONE: &[&str] = &[
    "filename_prefix",
    "reserved1",
    "reserved2",
    "reserved3",
    "reserved4",
    "root_note",
    "tuning",
    "sample_data_type",
];

/// Fast typed equivalent of `notes.ignored_fields("program", p, USED_PROGRAM, COSMETIC_PROGRAM)`,
/// exhaustively destructuring [`ProgramPublicParams`](ni_file::kontakt::objects::ProgramPublicParams)
/// so a new field fails to compile until classified.
fn check_ignored_program_fields(
    notes: &mut Notes,
    p: &ni_file::kontakt::objects::ProgramPublicParams,
) {
    let ni_file::kontakt::objects::ProgramPublicParams {
        name: _,
        num_bytes_samples_total: _,
        transpose: _,
        volume: _,
        pan: _,
        tune: _,
        low_velocity: _,
        high_velocity: _,
        low_key: _,
        high_key: _,
        default_key_switch: _,
        dfd_channel_preload_size: _,
        library_id: _,
        fingerprint: _,
        loading_flags: _,
        group_solo,
        cat_icon_idx: _,
        instrument_credits: _,
        instrument_author: _,
        instrument_url: _,
        instrument_cat1: _,
        instrument_cat2: _,
        instrument_cat3: _,
        resource_container_filename: _,
        wallpaper_filename: _,
        unknown_tail: _,
    } = p;
    if *group_solo {
        notes.ignored("program.group_solo", group_solo);
    }
}

/// Fast typed equivalent of `notes.ignored_fields("zone", z, USED_ZONE, COSMETIC_ZONE)`.
/// Avoids formatting `{z:#?}` once per zone (42k+ allocations on large libraries)
/// while exhaustively destructuring [`ZoneParams`] so any newly added field fails
/// to compile until explicitly classified.
fn check_ignored_zone_fields(notes: &mut Notes, z: &ni_file::kontakt::objects::ZoneParams) {
    let ni_file::kontakt::objects::ZoneParams {
        sample_start: _,
        sample_end: _,
        sample_start_mod_range: _,
        low_velocity: _,
        high_velocity: _,
        low_key: _,
        high_key: _,
        fade_low_velocity: _,
        fade_high_velocity: _,
        fade_low_key: _,
        fade_high_key: _,
        root_key: _,
        zone_volume: _,
        zone_pan: _,
        zone_tune: _,
        sample_present: _,
        filename_id: _,
        filename_prefix: _,
        sample_data_type: _,
        sample_rate: _,
        num_channels: _,
        num_frames: _,
        reserved1: _,
        reserved2: _,
        root_note: _,
        tuning: _,
        reserved3: _,
        reserved4: _,
        unknown_tail,
    } = z;
    if !unknown_tail.is_empty() {
        notes.ignored("zone.unknown_tail", "(nested)");
    }
}

/// Fast typed equivalent of `notes.ignored_fields("group", v, USED_GROUP, COSMETIC_GROUP)`,
/// exhaustively destructuring [`GroupParams`](ni_file::kontakt::objects::GroupParams)
/// so a new field fails to compile until classified.
fn check_ignored_group_fields(notes: &mut Notes, v: &ni_file::kontakt::objects::GroupParams) {
    let ni_file::kontakt::objects::GroupParams {
        name: _,
        volume: _,
        pan: _,
        tune: _,
        key_tracking: _,
        reverse: _,
        release_trigger: _,
        release_trigger_note_monophonic: _,
        rls_trig_counter: _,
        midi_channel: _,
        voice_group_index: _,
        fx_idx_amp_split_point: _,
        muted: _,
        soloed: _,
        interp_quality: _,
        start_criteria: _,
        unknown_tail,
    } = v;
    if !unknown_tail.is_empty() {
        notes.ignored("group.unknown_tail", "(nested)");
    }
}

/// The translated instrument with its notes and every structural issue
/// [`ir::validate`] finds, so a bad reference is reported at load.
fn finish(mut out: ir::Instrument, notes: Notes) -> ir::Instrument {
    out.diagnostics = notes.finish();
    let issues = ir::validate(&out);
    out.diagnostics.extend(issues);
    out
}

/// `saved`: a snapshot's persistent values per script slot, over the
/// instrument's own.
pub(crate) fn instrument(
    path: &Path,
    chunks: &KontaktChunks,
    monolith: Option<crate::container::Monolith>,
    saved: &[Vec<String>],
    encrypted: Option<bool>,
    native: Option<crate::snapshot::Native>,
) -> Result<ir::Instrument, Error> {
    use kontra_format::timing::span;
    let decode = |what| move |e: ni_file::Error| Error::new(path, what, e);
    let phase = span("program");
    let mut program = chunks
        .program()
        .ok_or_else(|| Error::new(path, "program", "missing"))?
        .map_err(decode("program"))?;
    let params = program.params().map_err(decode("program parameters"))?;
    let mut notes = Notes::default();
    check_ignored_program_fields(&mut notes, &params);
    crate::ignored::chunks(
        &mut notes,
        "program",
        &program.0,
        &[
            SCRIPT,
            GROUP_LIST,
            ZONE_LIST,
            VOICE_GROUPS,
            crate::aet::AET_LAYER,
            crate::aet::DYX_MORPH_GROUP,
            crate::aet::DYX_MORPH_MAP,
            0x3a,
            0x3d,
            0x45,
            0x4b,
        ],
        &[QUICK_BROWSE],
    );
    let mut prog_aet_layers: Vec<[f32; crate::aet::SPECTRAL_BANDS]> = Vec::new();
    for aet in crate::aet::collect(&program.0) {
        if let Some(map) = &aet.morph_map {
            prog_aet_layers.extend(map.layers.iter().map(|l| l.bands_db));
        }
        if aet.non_empty && aet.morph_map.as_ref().is_none_or(|m| m.layers.is_empty()) {
            notes.add(
                ir::Impact::Audible,
                "AET spectral morphing",
                format!(
                    "program chunk {:#04x} ({} bytes)",
                    aet.id, aet.payload_bytes
                ),
            );
        }
    }
    let prog_aet_fp: Option<std::sync::Arc<[[f32; crate::aet::SPECTRAL_BANDS]]>> =
        (!prog_aet_layers.is_empty()).then(|| std::sync::Arc::from(prog_aet_layers));
    let mut out = ir::Instrument {
        name: params.name.clone(),
        // −1 (none) and anything off the keyboard fail the conversion.
        default_keyswitch: u8::try_from(params.default_key_switch)
            .ok()
            .filter(|k| *k < 128),
        source_path: std::path::absolute(path).ok(),
        library_path: (encrypted == Some(true))
            .then(|| std::path::absolute(path).ok())
            .flatten()
            .and_then(|p| crate::resources::known_root(&p)),
        voices: 256,
        output: ir::Output {
            volume_db: db(params.volume),
            pan: params.pan.clamp(-1.0, 1.0),
            controllers: output_controllers(program.version(), &program.0.private_data),
            ..ir::Output::UNITY
        },
        ..ir::Instrument::DEFAULT
    };
    // Its pitch modulation's 2^x is the quadratic at [ref]: the
    // mantissa `f − 0.33971·(f − f²)` on the exponent
    // `n + 127`. Measured on a ±2 st pitch-bend route: +1 → 1.954 st,
    // −1 → −1.958, ±¼ → 0.480/−0.485, within 0.02 cents of this.
    out.route_pitch = ir::Exp2::Quadratic { c: 0.33971 };
    // The instrument's tune applies to every group.
    let base = Base {
        tune: laws::semitones(params.tune) + f64::from(params.transpose),
        preload: params.dfd_channel_preload_size,
    };
    drop(phase);
    let phase = span("scripts");
    let public_record = program.public_record().ok();
    let (special_filetable, other_filetable) = chunks
        .find_first(0x4b)
        .and_then(|c| ni_file::kontakt::objects::FNTableImpl::try_from(c).ok())
        .map(|t| (t.special_filetable, t.other_filetable))
        .or_else(|| {
            chunks
                .find_first(0x3d)
                .and_then(|c| ni_file::kontakt::objects::FileNameListPreK51::try_from(c).ok())
                .map(|t| (t.special_filetable, t.other_filetable))
        })
        .unwrap_or_default();
    let resolve_special = |id: Option<i32>| -> Option<String> {
        let id = u32::try_from(id?).ok()?;
        special_filetable
            .get(&id)
            .filter(|s| !s.is_empty())
            .cloned()
    };
    let preferred_container: Option<String> = public_record.as_ref().and_then(|r| {
        resolve_special(
            r.resource_container_filename_ref
                .or(r.prefix.resource_container_filename),
        )
    });
    out.preferred_container = preferred_container.clone();
    let program_wallpaper: Option<String> = public_record.as_ref().and_then(|r| {
        let is_image = |s: &str| {
            let lower = s.to_ascii_lowercase();
            lower.ends_with(".png")
                || lower.ends_with(".tga")
                || lower.ends_with(".jpg")
                || lower.ends_with(".jpeg")
        };
        // The two later references count in the table's other files. Kontakt
        // 4.2 has neither: its wallpaper is the one picture among them.
        let resolve_other = |id: i32| other_filetable.get(&u32::try_from(id).ok()?).cloned();
        let only = || {
            let mut pictures = other_filetable.values().filter(|s| is_image(s));
            pictures.next().filter(|_| pictures.next().is_none())
        };
        let refs = [r.terminal_filename_ref, r.filename_ref_1];
        let later = refs.into_iter().flatten().filter_map(resolve_other);
        let first = refs.iter().all(Option::is_none).then(only).flatten();
        let special = [
            r.prefix.wallpaper_filename,
            r.terminal_filename_ref,
            r.filename_ref_1,
        ];
        later
            .chain(first.cloned())
            .chain(special.into_iter().filter_map(&resolve_special))
            .chain(
                [r.tail_string_0.as_deref(), r.tail_string_1.as_deref()]
                    .into_iter()
                    .flatten()
                    .map(str::to_owned),
            )
            .find(|s| is_image(s))
    });
    let mut resources = None;
    let (links, host_links) = crate::links::links(&program.0.private_data);
    for (slot, script) in program.scripts().into_iter().enumerate() {
        let script = script.and_then(|s| s.params()).map_err(decode("script"))?;
        if script.bypass {
            continue;
        }
        let linked_name = script
            .textfile_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty());
        let linked_outcome = linked_name.map(|file| {
            let res = resources.get_or_insert_with(|| {
                Resources::open_preferring(path, preferred_container.as_deref())
            });
            read_linked_script(file, res)
        });
        if let Some(text) = resolve_script_source(
            slot,
            script.description.as_deref(),
            script.text,
            linked_name.zip(linked_outcome),
            &mut notes,
        ) {
            let mut data = data_files(&text, path, preferred_container.as_deref(), &mut resources);
            if let Some(wp) = &program_wallpaper {
                data.push(("program.wallpaper".into(), wp.as_bytes().to_vec()));
            }
            out.scripts.push(ir::Script {
                name: script.description.unwrap_or_default(),
                slot,
                dialect: ir::Dialect::Ksp,
                data,
                source: text,
                saved: crate::snapshot::over(
                    script.persistent,
                    saved.get(slot).map_or(&[], Vec::as_slice),
                ),
                links: (links.iter())
                    .filter(|(s, _)| usize::from(*s) == slot)
                    .map(|&(_, l)| l)
                    .collect(),
                container: None,
                player: false,
                midi_channel: None,
            });
        }
    }
    for why in resources.iter().flat_map(|r| &r.unreadable) {
        notes.add(ir::Impact::Broken, "resource archive", why);
    }
    drop(phase);
    let phase = span("group list, samples resolver, tables");
    let mut groups = program
        .0
        .find_first(GROUP_LIST)
        .ok_or_else(|| Error::new(path, "group list", "missing"))
        .and_then(|c| GroupList::try_from(c).map_err(decode("group list")))?;
    let mut resolver = Resolver::new(path, monolith).map_err(|e| Error::new(path, "samples", e))?;
    let (table, others) = crate::impulse::file_tables(chunks)
        .transpose()
        .map_err(decode("sample table"))?
        .unwrap_or_default();
    let mut impulses =
        crate::impulse::Impulses::new(others, &mut resolver, path, resources, preferred_container);
    let mut criteria = Vec::new();
    let mut slots = crate::effects::Slots::default();
    // A snapshot's racks and group effects stand in for the base's.
    let mut group_fx = Vec::new();
    let snapshot_racks = native.is_some();
    if let Some(native) = native {
        crate::effects::replace_racks(&mut program.0.children, native.racks);
        crate::snapshot::unmatched(native.groups.len(), groups.groups.len(), &mut notes);
        group_fx = native.groups;
    }
    drop(phase);
    let phase = span("groups");
    for (index, group) in groups.groups.iter_mut().enumerate() {
        let mut saved = group_fx.get_mut(index).and_then(Option::take);
        // A snapshot's params, source and modulators stand in for the group's own.
        if let Some(s) = &mut saved {
            s.apply(group)
                .map_err(|e| Error::new(path, "snapshot group", format!("{index}: {e}")))?;
        }
        let group = &*group;
        let t = translate_group(group, index, &base, &mut notes)
            .map_err(|e| Error::new(path, "group", format!("{index}: {e}")))?;
        let mut g = t.group;
        if let Some(purged) = saved.as_ref().and_then(|s| s.purged) {
            g.purged = purged;
        }
        let fx = saved.map(|s| s.fx);
        impulses.snapshot = fx.is_some();
        g.inserts = crate::effects::group(group, fx, index, &mut impulses, &mut notes, &mut slots);
        let group_aet_layers: Vec<[f32; crate::aet::SPECTRAL_BANDS]> =
            crate::aet::collect(&group.0)
                .into_iter()
                .filter_map(|c| c.morph_map)
                .flat_map(|m| m.layers.into_iter().map(|l| l.bands_db))
                .collect();
        let group_aet_fp = if !group_aet_layers.is_empty() {
            Some(std::sync::Arc::from(group_aet_layers))
        } else {
            prog_aet_fp.clone()
        };
        if let Some(fp) = &group_aet_fp {
            for eff in g.inserts.iter_mut().flatten() {
                if let ir::EffectKind::SpectralMorph(m) = &mut eff.kind {
                    m.fingerprints = Some(fp.clone());
                }
            }
        }
        crate::drive::unmoved(&g.inserts, &g.mods, &mut notes);
        out.groups.push(g);
        criteria.push(t.criteria);
    }
    drop(phase);
    let phase = span("program racks");
    impulses.snapshot = snapshot_racks;
    let racks = crate::effects::program(&program, &mut impulses, &mut notes);
    let mut buses = racks.buses;
    (out.inserts, out.sends, out.main) = (racks.inserts, racks.sends, racks.main);
    if let Some(fp) = &prog_aet_fp {
        for eff in out
            .inserts
            .iter_mut()
            .chain(out.sends.iter_mut())
            .chain(out.main.iter_mut())
            .chain(buses.iter_mut().flat_map(|b| b.inserts.iter_mut()))
            .flatten()
        {
            if let ir::EffectKind::SpectralMorph(m) = &mut eff.kind {
                m.fingerprints = Some(fp.clone());
            }
        }
    }
    slots.laws.extend(racks.laws.laws);
    slots.shape_slots.extend(racks.laws.shape_slots);
    slots.subtypes.extend(racks.laws.subtypes);
    slots.types.extend(racks.laws.types);
    slots.models.extend(racks.laws.models);
    slots.held.extend(racks.laws.held);
    out.slot_laws = std::mem::take(&mut slots.laws);
    out.slot_models = std::mem::take(&mut slots.models);
    slot_shapes(&mut out, slots, &mut buses);
    // A script may load any response of the library's `ir_samples` by name.
    if out
        .scripts
        .iter()
        .any(|s| contains_ascii_ci(&s.source, "load_ir_sample"))
    {
        out.responses = impulses.library();
    }
    out.impulses = impulses.out;
    // Responses are samples after the zones' (indices into the same table).
    let responses = impulses.samples;
    // Bus 0 is the main mix; Kontakt's bus n is n + 1.
    if !buses.is_empty() {
        out.buses.push(ir::Bus::new("Main"));
        out.buses.extend(buses);
        for (g, group) in out.groups.iter_mut().zip(&groups.groups) {
            if let Some(n) = group
                .bus_route()
                .filter(|&n| usize::from(n) + 1 < out.buses.len())
            {
                g.bus = usize::from(n) + 1;
            }
        }
    }
    for (g, group) in out.groups.iter_mut().zip(&groups.groups) {
        if group.bus_route().is_none() {
            let data = &group.0.private_data;
            if let Some(at) = data.len().checked_sub(20)
                && data.get(at).copied() == Some(ir::Bus::BYPASS_INSERTS)
            {
                g.set_direct_out(Some(0));
            }
        }
    }
    apply_program_controller_options(&mut out, program.version(), &program.0.private_data);
    start_rules(&mut out.groups, &criteria, &mut notes);
    if out.scripts.iter().any(|s| switches_cycles(&s.source)) {
        switched_cycles(&mut out.groups);
    }
    let limits = program
        .0
        .find_first(VOICE_GROUPS)
        .map(VoiceGroups::try_from)
        .transpose()
        .map_err(decode("voice groups"))?;
    voice_groups(&mut out, &groups, limits.as_ref());
    // Effective group mute: when any group is soloed, every non-soloed group
    // is muted (`soloed` overrides `muted`); otherwise each group keeps its
    // own `muted` flag. Zones still load so scripts and future un-muting see them.
    let any_soloed = groups
        .groups
        .iter()
        .any(|g| g.params().is_ok_and(|p| p.soloed));
    for (out_group, raw_group) in out.groups.iter_mut().zip(&groups.groups) {
        if let Ok(p) = raw_group.params() {
            out_group.muted = if any_soloed { !p.soloed } else { p.muted };
        }
    }
    drop(phase);
    let phase = span("zone list");
    let zones = program
        .0
        .find_first(ZONE_LIST)
        .ok_or_else(|| Error::new(path, "zone list", "missing"))
        .and_then(|c| ZoneList::try_from(c).map_err(decode("zone list")))?;
    let mut sample_of: HashMap<u32, Option<usize>> =
        HashMap::with_capacity(table.len().min(zones.zones().len()));
    drop(phase);
    let phase = span("warm zones");
    resolver.warm_zones(&zones, &table);
    drop(phase);
    let phase = span("zones");
    // A zone's id is its place in the zone list, saved or not.
    for (zone_id, (zone, &group)) in (0u32..).zip(zones.zones().iter().zip(&zones.group_ids)) {
        let z = zone.params().map_err(decode("zone"))?;
        check_ignored_zone_fields(&mut notes, &z);
        crate::ignored::chunks(
            &mut notes,
            "zone",
            &zone.0,
            &[LOOPS, ZONE_SLICES],
            &[QUICK_BROWSE],
        );
        let parsed_slices = zone.0.find_first(ZONE_SLICES).and_then(|chunk| {
            // `ZoneSlices` (0x35) stores wave-editor slice markers; Beat Machine
            // groups forward them into the voice slice sequencer.
            match ZoneSlices::try_from(chunk) {
                Ok(zs) => Some(zs),
                Err(e) => {
                    notes.ignored("zone chunk 0x35 ZoneSlices", e.to_string());
                    None
                }
            }
        });
        if !z.sample_present {
            continue;
        }
        let id = u32::try_from(z.filename_id).unwrap_or(u32::MAX);
        let group_idx = group as usize;
        if group_idx >= out.groups.len() {
            notes.add(
                ir::Impact::Broken,
                "zone skipped (invalid group)",
                zone_rejection_detail(
                    group,
                    None,
                    Some(out.groups.len()),
                    zone_id,
                    &z,
                    table.get(&id).map(String::as_str),
                ),
            );
            continue;
        }
        let sample = *sample_of.entry(id).or_insert_with(|| {
            let Some(name) = table.get(&id) else {
                notes.add(
                    ir::Impact::Broken,
                    "missing sample table entry",
                    format!("zone {zone_id} filename_id {}", z.filename_id),
                );
                return None;
            };
            let resolving = span("zones: resolve");
            let found = resolver
                .resolve(name)
                .and_then(|at| at.ok_or("not found".into()));
            drop(resolving);
            match found {
                Ok(at) => {
                    out.samples.push(ir::Sample {
                        name: name.clone(),
                        file: at.file,
                        offset: at.offset,
                        len: at.size,
                        channels: z.num_channels,
                        frames: u64::try_from(z.num_frames).unwrap_or(0),
                        rate: u32::try_from(z.sample_rate).unwrap_or(0),
                        keystream: at.keystream,
                        raw: None,
                    });
                    Some(out.samples.len() - 1)
                }
                Err(e) if e == "not found" => {
                    // Where the first folder looked would have it, which is
                    // how the player finds a moved one.
                    let at = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
                    let at = at
                        .parent()
                        .unwrap_or(Path::new(""))
                        .join(name.replace(['\\', '|'], "/"));
                    notes.add_missing(&at);
                    None
                }
                Err(e) => {
                    notes.add(ir::Impact::Broken, "missing sample", format!("{name}: {e}"));
                    None
                }
            }
        });
        let Some(sample) = sample else {
            let group_name = out
                .groups
                .get(group_idx)
                .map(|g| g.name.as_str())
                .filter(|n| !n.is_empty());
            notes.add(
                ir::Impact::Broken,
                "zone skipped (unresolved sample)",
                zone_rejection_detail(
                    group,
                    group_name,
                    None,
                    zone_id,
                    &z,
                    table.get(&id).map(String::as_str),
                ),
            );
            continue;
        };
        let Some(g) = out.groups.get_mut(group_idx) else {
            continue;
        };
        if let Some(zs) = parsed_slices
            && crate::source_pars::is_beat_machine_held(&g.held)
        {
            let sr = u32::try_from(z.sample_rate).unwrap_or(48_000).max(1);
            let slices = crate::source_pars::decode_zone_slices(&zs, sr, 120.0);
            g.held
                .extend(crate::source_pars::encode_beat_slices(&slices));
        }
        let frames = out.samples.get(sample).map_or(0, |s| s.frames);
        let loops = zone_loops(zone.0.find_first(LOOPS), g.muted, &mut notes)
            .map_err(decode("zone loops"))?;
        // Reverse is group-wide. Reuse the first zone for both values so
        // forward playback doesn't decode the group for every sample.
        let reverse = g
            .zones
            .first()
            .map_or_else(|| criteria_reverse(group, &groups), |z| z.reverse);
        let streaming = g.stream.is_some();
        if let Some(mut translated) = translate_zone(
            &z,
            loops.as_ref(),
            sample,
            frames,
            reverse,
            streaming,
            &mut notes,
        ) {
            translated.id = zone_id;
            if !zone.0.private_data.is_empty() {
                match zone.zone_envelopes() {
                    Ok(envs) => {
                        translated.envelopes =
                            envs.iter().filter_map(laws::zone_envelope).collect();
                    }
                    Err(e) => {
                        notes.add(ir::Impact::Audible, "zone envelopes", e.to_string());
                    }
                }
            }
            kontra_law::record(|| kontra_law::Application {
                id: kontra_law::LawId("kontakt.zone_gain_pan_tune.v1"),
                location: format!("groups/{group}/zones/{}", g.zones.len()),
                input: format!(
                    "volume={:?}, pan={:?}, tune_ratio={:?}",
                    z.zone_volume, z.zone_pan, z.zone_tune
                ),
                output: format!(
                    "volume_db={:?}, pan={:?}, tune={:?}",
                    translated.volume_db, translated.pan, translated.tune
                ),
            });
            g.zones.push(translated);
        }
    }
    apply_program_range(
        &mut out.groups,
        params.low_key,
        params.high_key,
        params.low_velocity,
        params.high_velocity,
    );
    let first = out.samples.len();
    out.impulses.iter_mut().for_each(|i| i.sample += first);
    for (_, sample) in &mut out.responses {
        *sample += first;
    }
    out.samples.extend(responses);
    apply_host_links(&mut out.groups, &host_links, &mut notes);
    drop(phase);
    let _phase = span("finish");
    Ok(finish(out, notes))
}

/// Applies non-script `BAutomationObject` (`0x01`) MIDI CC automation onto group
/// parameters (`volume`, `pan`, `tune`/`pitch`), preserving the initial state
/// before CC arrival via `ControllerFrom`.
fn apply_host_links(groups: &mut [ir::Group], links: &[crate::links::HostLink], notes: &mut Notes) {
    for link in links {
        let (target, start, route_fn): (
            _,
            u8,
            fn(crate::links::HostLink, ir::Source) -> ir::ModRoute,
        ) = match link.name.as_str() {
            "volume" => {
                // `GainCurve::Depth` reaches unity at x=1 for positive depth and x=0 for
                // inverted automation (`to < from`, e.g. CC12 1.0 -> 0.0). Starting at the
                // unity endpoint keeps the saved volume intact until the CC arrives.
                let start = if link.to < link.from { 0 } else { 127 };
                (ir::ParamAddr::Volume, start, |l, src| {
                    ir::ModRoute::new(src, ir::ParamAddr::Volume, (l.to - l.from).clamp(-1.0, 1.0))
                        .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 3 }))
                })
            }
            "pan" => (ir::ParamAddr::Pan, 0, |l, src| {
                ir::ModRoute::new(src, ir::ParamAddr::Pan, l.to - l.from)
            }),
            "tune" | "pitch" => (ir::ParamAddr::Pitch, 0, |l, src| {
                ir::ModRoute::new(src, ir::ParamAddr::Pitch, (l.to - l.from).clamp(-1.0, 1.0))
                    .span(laws::PITCH_SEMITONES)
            }),
            _ => {
                let kind = link
                    .name
                    .trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
                notes.add(
                    ir::Impact::Audible,
                    &format!("MIDI automation of {kind}"),
                    &link.name,
                );
                continue;
            }
        };
        let _ = target;
        let src = ir::Source::ControllerFrom { cc: link.cc, start };
        let route = route_fn(link.clone(), src);
        for g in groups.iter_mut() {
            let slot = u16::try_from(g.mods.len()).unwrap_or(u16::MAX);
            g.mods.push(ir::Mod {
                name: format!("cc{}_{}", link.cc, link.name),
                slot,
                target: 0,
                bypass: false,
                route,
            });
        }
    }
}

/// The slots a script may read, load into or switch shapes on.
fn slot_shapes(out: &mut ir::Instrument, slots: crate::effects::Slots, buses: &mut [ir::Bus]) {
    if !slots.shape_slots.is_empty() {
        out.slot_shapes.shapes = crate::laws::filter_shapes();
        kontra_law::record(|| kontra_law::Application {
            id: kontra_law::LawId("kontakt.filter_shapes.v1"),
            location: "slot_shapes/shapes".into(),
            input: "()".into(),
            output: format!("{:?}", out.slot_shapes.shapes),
        });
        out.slot_shapes.slots = slots.shape_slots;
    }
    // What a script reads of a saved slot, whether or not it loads types:
    // Conflux reads $ENGINE_PAR_BITE_BITS with no `$ENGINE_PAR_EFFECT_`.
    out.slot_shapes.saved_types = slots.types;
    out.slot_shapes.held = slots.held;
    let loads = |s: &ir::Script| {
        contains_ascii_ci(&s.source, "$ENGINE_PAR_EFFECT_")
            || contains_ascii_ci(&s.source, "$ENGINE_PAR_SEND_EFFECT_")
    };
    if out.scripts.iter().any(loads) {
        // Every Kontakt rack has 8 slots, and a script may load into an
        // empty one the file does not save.
        let racks = [&mut out.inserts, &mut out.sends, &mut out.main].into_iter();
        let groups = out.groups.iter_mut().map(|g| &mut g.inserts);
        for rack in racks
            .chain(groups)
            .chain(buses.iter_mut().map(|b| &mut b.inserts))
        {
            if rack.len() < SLOTS {
                rack.resize(SLOTS, None);
            }
        }
        // A filter a script loads into an empty slot switches shapes as a
        // saved one does (group slots load in `on init` only).
        let empty = |at, rack: &[Option<ir::Effect>]| {
            let slots = (0u8..).zip(rack.iter());
            slots
                .filter(|(_, s)| s.is_none())
                .map(move |(n, _)| (at, n))
                .collect::<Vec<_>>()
        };
        let mut open = empty(ir::RackAt::Inserts, &out.inserts);
        open.extend(empty(ir::RackAt::Sends, &out.sends));
        open.extend(empty(ir::RackAt::Main, &out.main));
        for (b, bus) in (0u8..).zip(buses.iter()) {
            open.extend(empty(ir::RackAt::Bus(b), &bus.inserts));
        }
        if !open.is_empty() && out.slot_shapes.shapes.is_empty() {
            out.slot_shapes.shapes = crate::laws::filter_shapes();
            kontra_law::record(|| kontra_law::Application {
                id: kontra_law::LawId("kontakt.filter_shapes.v1"),
                location: "slot_shapes/shapes".into(),
                input: "()".into(),
                output: format!("{:?}", out.slot_shapes.shapes),
            });
        }
        out.slot_shapes.slots.extend(open);
        out.slot_shapes.types = crate::script_knobs::slot_types();
        out.slot_shapes.fresh = crate::held::fresh();
        // A fresh IRC reads back AUTO_GAIN 1, every other setting plain.
        out.slot_shapes.fresh_normalize = Some(crate::laws::AUTO_GAIN);
        out.slot_shapes.subtypes = slots.subtypes;
    }
}

/// "Accept standard controllers for Volume and Pan" (MIDI CC 7 and 10; the
/// program's private byte 4) and the CC 7 range in dB (an i32 at byte 6),
/// program versions 0xa8..=0xb5; earlier versions keep on, 0 dB. Kontakt
/// 8.13.1 runs them as generated KSP ([ref], "use std. CC7 / CC10"):
/// `$ENGINE_PAR_VOLUME = %CC[7]·k`, k by range −12/−6/0/+6/+12 dB =
/// 3113/3937/4956/6243/7874 and any other range 4956; the volume par's gain
/// is `(par/629960.52)³`. So the fader is `top·(v/127)³`, `top` that cube at
/// 127 (−0.023 dB for "0 dB"); CC 10 is `(v − 63.5)/63.5`. A script's
/// `ignore_controller` stops both.
fn output_controllers(version: u16, private: &[u8]) -> Option<ir::OutputControllers> {
    let saved = (version >= 0xa8).then(|| {
        let top = private.get(6..10).and_then(|b| b.try_into().ok());
        (private.get(4).copied(), top.map(i32::from_le_bytes))
    });
    let (on, range) = match saved {
        Some((Some(on), Some(range))) => (on != 0, range),
        _ => (true, 0),
    };
    let k = match range {
        -12 => 3113.0,
        -6 => 3937.0,
        6 => 6243.0,
        12 => 7874.0,
        _ => 4956.0,
    };
    let top_db = 60.0 * (127.0 * k / kontra_law::common::UNITY_VOLUME as f32).log10();
    on.then_some(ir::OutputControllers {
        volume: 7,
        pan: 10,
        top_db,
        power: 3,
        expression: None,
    })
}

/// Decodes instrument-wide controller options (v0xa8..=0xb5).
///
/// NOTE: Only `private[4]` (std CC7/10) and `private[6..10]` (CC7 range i32) are
/// empirically verified against Kontakt `.nki` binary dumps. Instrument-wide
/// Sustain Pedal mode and Accept All Notes/Sounds Off remain at their safe
/// Kontakt defaults (`SustainMode::Standard`, `accept_all_notes_off = true`)
/// until their exact binary offsets are verified against real Kontakt 8.x exports.
fn apply_program_controller_options(_out: &mut ir::Instrument, _version: u16, _private: &[u8]) {}

struct Base {
    tune: f64,
    /// The program's DFD preload, bytes per channel.
    preload: i32,
}

pub(crate) fn db(linear: f32) -> f32 {
    kontra_law::common::DB_GAIN
        .inverse(linear.max(1e-6))
        .unwrap_or(0.0)
}

/// Slots in each Kontakt effect rack.
const SLOTS: usize = 8;
fn criteria_reverse(group: u32, groups: &GroupList) -> bool {
    groups
        .groups
        .get(group as usize)
        .and_then(|g| g.params().ok())
        .is_some_and(|p| p.reverse)
}

/// Groups name a voice group 1-based (0 is none). All 128 exist in Kontakt;
/// the file stores only those changed from the default (1 voice, oldest
/// first, released first, 10 ms fade).
///
/// The instrument's own limit (Instrument Options: Max Voices, the stealing
/// mode and fade) is the chunk's first voice limit: measured in the oracle,
/// it steals as a voice group does, "any" the oldest, voices released but
/// still sounding counted.
fn voice_groups(out: &mut ir::Instrument, groups: &GroupList, limits: Option<&VoiceGroups>) {
    if let Some(l) = limits.map(|l| voice_group(&l.voice_limit)) {
        out.voices = l.voices;
        out.steal = l.steal;
        out.steal_released_first = l.prefer_released;
        out.steal_fade_ms = l.fade_ms;
    }
    let mut index = [None::<usize>; 128];
    for (g, group) in out.groups.iter_mut().zip(&groups.groups) {
        let Some((n, slot)) = group
            .params()
            .ok()
            .and_then(|p| usize::try_from(p.voice_group_index - 1).ok())
            .and_then(|n| Some((n, index.get_mut(n)?)))
        else {
            continue;
        };
        let at = *slot.get_or_insert_with(|| {
            let limit = limits.and_then(|l| l.groups.get(n)?.as_ref());
            out.voice_groups.push(limit.map_or(
                ir::VoiceGroup {
                    voices: 1,
                    steal: ir::Steal::Oldest,
                    prefer_released: true,
                    fade_ms: 10.0,
                    exclusive: None,
                    per_note: false,
                    legato: false,
                    returns: false,
                    ..ir::VoiceGroup::DEFAULT
                },
                |l| voice_group(&l.voice_limit),
            ));
            out.voice_groups.len() - 1
        });
        g.voice_group = Some(at);
    }
}

fn voice_group(v: &VoiceLimit) -> ir::VoiceGroup {
    ir::VoiceGroup {
        voices: u16::try_from(v.max_num_voices.max(1)).unwrap_or(u16::MAX),
        // Kontakt 8.13 "Any" (0) selects the oldest voice in the measured case.
        steal: match v.kill_mode {
            2 => ir::Steal::Newest,
            3 => ir::Steal::Highest,
            4 => ir::Steal::Lowest,
            _ => ir::Steal::Oldest,
        },
        prefer_released: v.prefer_released,
        fade_ms: v.ms_fade_time.max(0) as f32,
        exclusive: u8::try_from(v.exclusion_group).ok().filter(|&s| s < 16),
        per_note: false,
        legato: false,
        returns: false,
        ..ir::VoiceGroup::DEFAULT
    }
}

/// ASCII case-insensitive substring check (KSP identifiers and keywords are case-insensitive).
fn contains_ascii_ci(haystack: &str, needle: &str) -> bool {
    let n = needle.len();
    let Some(first) = needle.as_bytes().first().copied() else {
        return true;
    };
    let starts = [
        first.to_ascii_lowercase() as char,
        first.to_ascii_uppercase() as char,
    ];
    haystack.match_indices(starts).any(|(at, _)| {
        haystack
            .as_bytes()
            .get(at..at + n)
            .is_some_and(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
    })
}

/// Split `source` on ASCII case-insensitive occurrences of `needle`, returning
/// the slices immediately after each match (preserving original casing in payloads).
fn split_ascii_ci<'a>(source: &'a str, needle: &str) -> Vec<&'a str> {
    let lower = source.to_ascii_lowercase();
    let pat = needle.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find(&pat) {
        let after = from + rel + pat.len();
        if let Some(rest) = source.get(after..) {
            out.push(rest);
        }
        from = after;
    }
    out
}

/// The library data files a script loads with a literal `load_array(%x, 2)`:
/// `Resources/data/x.nka`, by lowercase array name without its sigil.
fn data_files(
    source: &str,
    path: &Path,
    preferred: Option<&str>,
    resources: &mut Option<Resources>,
) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for call in split_ascii_ci(source, "load_array(") {
        let Some((array, mode)) = call.split_once(')').and_then(|(a, _)| a.split_once(',')) else {
            continue;
        };
        let stem = array.trim().get(1..).unwrap_or_default().to_lowercase();
        if mode.trim() != "2" || stem.is_empty() || files.iter().any(|(s, _)| *s == stem) {
            continue;
        }
        let found = resources
            .get_or_insert_with(|| Resources::open_preferring(path, preferred))
            .read(&format!("data/{stem}.nka"));
        if let Some(bytes) = found {
            files.push((stem, bytes));
        }
    }
    // Large performance scripts often load no view at all. Only strip
    // comments when a view call could actually be present.
    if !contains_ascii_ci(source, "load_performance_view(")
        && !contains_ascii_ci(source, "load_native_ui(")
    {
        return files;
    }
    // Strip `{ ... }` KSP comments (preserving `"..."` strings) so commented
    // calls never hijack `load_performance_view(...)` or `load_native_ui(...)`.
    let uncommented = strip_ksp_comments(source);
    // A Creator Tools performance view the script loads by a literal name:
    // `Resources/performance_view/<name>.nckp`, kept as `<name>.nckp`.
    for call in split_ascii_ci(&uncommented, "load_performance_view(") {
        let Some(raw) = call
            .split_once(')')
            .map(|(a, _)| a.trim().trim_matches('"'))
        else {
            continue;
        };
        let Some(name) = safe_relative_subpath(raw) else {
            continue;
        };
        let file = format!("{name}.nckp");
        if files.iter().any(|(s, _)| *s == file) {
            continue;
        }
        let found = resources
            .get_or_insert_with(|| Resources::open_preferring(path, preferred))
            .read(&format!("performance_view/{file}"));
        if let Some(bytes) = found {
            files.push((file, bytes));
        }
    }
    // A Kontakt 8 `native_ui` page the script loads by a literal name: every
    // module under `Resources/native_ui/`, kept as `native_ui/<path>`, and
    // the entry's name as `native_ui.entry`.
    if let Some(entry) = split_ascii_ci(&uncommented, "load_native_ui(")
        .into_iter()
        .next()
        .and_then(|call| call.split_once(')'))
        .map(|(a, _)| a.trim().trim_matches('"').to_owned())
        .filter(|e| !e.is_empty() && !e.contains(['"', '\\']))
    {
        let resources =
            resources.get_or_insert_with(|| Resources::open_preferring(path, preferred));
        for module in resources.under("native_ui") {
            if !module.rsplit('.').next().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("nui") || ext.eq_ignore_ascii_case("lua")
            }) {
                continue;
            }
            if let Some(bytes) = resources.read(&format!("native_ui/{module}")) {
                files.push((format!("native_ui/{module}"), bytes));
            }
        }
        files.push(("native_ui.entry".into(), entry.into_bytes()));
    }
    files
}

/// Strips KSP `{ ... }` block comments while preserving `"..."` string literals.
pub(crate) fn strip_ksp_comments(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut in_string = false;
    let mut in_comment = false;
    for ch in source.chars() {
        if in_comment {
            if ch == '}' {
                in_comment = false;
                out.push(' ');
            } else if ch == '\n' {
                out.push('\n');
            }
            continue;
        }
        if in_string {
            out.push(ch);
            if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '{' => in_comment = true,
            '"' => {
                in_string = true;
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

/// Normalizes a safe relative `/`-separated resource subpath (rejecting `..`,
/// `.`, empty segments, or embedded quotes).
pub(crate) fn safe_relative_subpath(raw: &str) -> Option<String> {
    let norm = raw.trim().replace('\\', "/");
    let norm = norm.trim_start_matches('/');
    if norm.is_empty() || norm.contains('"') {
        return None;
    }
    if norm
        .split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
    {
        Some(norm.to_owned())
    } else {
        None
    }
}

struct Translated {
    group: ir::Group,
    criteria: Vec<StartCriteriaParams>,
}

fn translate_group(
    group: &Group,
    group_index: usize,
    base: &Base,
    notes: &mut Notes,
) -> Result<Translated, ni_file::Error> {
    let v = group.params()?;
    check_ignored_group_fields(notes, &v);
    crate::ignored::chunks(
        notes,
        "group",
        &group.0,
        &[
            INTERNAL_MODS,
            crate::aet::AET_LAYER,
            crate::aet::DYX_MORPH_GROUP,
            crate::aet::DYX_MORPH_MAP,
            0x3c,
            0x3a,
            0x45,
            0x3d,
            0x4b,
            GROUP_DYNAMICS,
            START_CRITERIA,
        ],
        &[],
    );
    for aet in crate::aet::collect(&group.0) {
        if aet.non_empty && aet.morph_map.as_ref().is_none_or(|m| m.layers.is_empty()) {
            notes.add(
                ir::Impact::Audible,
                "AET spectral morphing",
                format!(
                    "{} chunk {:#04x} ({} bytes)",
                    v.name, aet.id, aet.payload_bytes
                ),
            );
        }
    }
    // `BParGroupDynamics` (0x4A, 64 floats at BGroup + 0x680, [ref]
    // / [ref]) has zero audio-engine consumers in Kontakt 8.13.1
    // and is all-zero in every measured library; report only non-zero or broken payloads.
    match group.dynamics() {
        Ok(Some(d)) if d.has_nonzero() => {
            notes.add(ir::Impact::Audible, "group dynamics (0x4a)", &v.name);
        }
        Ok(Some(_) | None) => {}
        Err(e) => notes.add(
            ir::Impact::Audible,
            "unreadable group dynamics",
            format!("{}: {e}", v.name),
        ),
    }
    let source_identity = match group.source_identity() {
        Ok(id) => Some(id),
        Err(e) => {
            notes.add(
                ir::Impact::Audible,
                "unreadable source mode",
                format!("{}: {e}", v.name),
            );
            None
        }
    };
    let stream_mode = source_identity.map_or(0, |s| s.mode);
    if !is_supported_source_mode(stream_mode) {
        notes.add(
            ir::Impact::Audible,
            &format!("source mode {stream_mode}"),
            &v.name,
        );
    }
    let source_record = group.source_params().ok().map(|(record, _)| record);
    let decoded_source = source_record
        .as_ref()
        .map(|rec| crate::source_pars::decode_source_mode(rec, &v, None, 48_000, 120.0));
    let saved_speed = decoded_source.as_ref().map_or(1.0, |d| d.speed_ratio);
    let mut out = ir::Group {
        name: v.name.clone(),
        volume_db: db(v.volume),
        pan: v.pan.clamp(-1.0, 1.0),
        tune: laws::semitones(v.tune) + base.tune,
        keytrack: if v.key_tracking { 1.0 } else { 0.0 },
        trigger: if v.release_trigger {
            ir::Trigger::Release
        } else {
            ir::Trigger::Attack
        },
        // Monophonic (on by default with Release Trigger): measured per key,
        // a repeat's note-on cuts the key's sounding release voice; other
        // keys' release voices sound on (release_trigger.lua, Kontakt 8.13).
        repeat_cuts: v.release_trigger && v.release_trigger_note_monophonic,
        // KSP manual, play_note(): in DFD mode a sample offset greater than
        // the zone's S.Mod is ignored and no offset applies.
        offset_limited: stream_mode == 3,
        purged: source_identity.is_some_and(|s| s.flag == 1),
        stream: laws::stream(stream_mode, base.preload),
        // Tone Machine (1) and Time Machine 1/2/Pro (2/5/8) read `g.speed` via
        // `VoiceStart.speed`; Beat Machine (4) carries saved speed in source metadata.
        speed: matches!(stream_mode, 1 | 2 | 5 | 8).then_some(saved_speed),
        amp_split: u8::try_from(v.fx_idx_amp_split_point.clamp(0, 8)).unwrap_or(8),
        ..ir::Group::DEFAULT
    };
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.stream.v1"),
        location: format!("groups/{group_index}/stream"),
        input: format!("mode={stream_mode:?}, preload={:?}", base.preload),
        output: format!("{:?}", out.stream),
    });
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.group_gain_pan_tune.v1"),
        location: format!("groups/{group_index}"),
        input: format!(
            "volume={:?}, pan={:?}, tune_ratio={:?}, base_tune={:?}",
            v.volume, v.pan, v.tune, base.tune
        ),
        output: format!(
            "volume_db={:?}, pan={:?}, tune={:?}",
            out.volume_db, out.pan, out.tune
        ),
    });
    match group.wavetable_source() {
        Ok(Some(source)) => {
            out.wavetable = Some(crate::wavetable::wavetable(&source, &v.name, notes));
            // A voice reads anywhere in its table at once.
            out.stream = None;
        }
        Ok(None) => {}
        Err(e) => notes.add(
            ir::Impact::Broken,
            "unreadable wavetable source",
            format!("{}: {e}", v.name),
        ),
    }
    let slot = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
    let release_counter = laws::release_counter(v.release_trigger, v.rls_trig_counter);
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.release_counter.v1"),
        location: format!("groups/{group_index}/release_counter"),
        input: format!(
            "release_trigger={:?}, time_ms={:?}",
            v.release_trigger, v.rls_trig_counter
        ),
        output: format!("{release_counter:?}"),
    });
    // Each timed modulator's slot and the source it became.
    let mut timed_slots = Vec::new();
    // Slots routed to another modulator's knob, resolved once every slot is translated.
    let mut knobs = Vec::new();
    // Internal modulators targeting AHDSR stage times/levels.
    let mut ahdsr_knobs = Vec::new();
    if let Some(chunk) = group.0.find_first(INTERNAL_MODS) {
        for (n, m) in InternalModArray16::try_from(chunk)?.slots()? {
            let p = m.params()?;
            out.routes.push(ir::Routes {
                slot: slot(n),
                name: p.name.clone(),
                names: p.targets.iter().map(|t| t.name.clone()).collect(),
                depths: p.targets.iter().map(|t| t.signed_intensity()).collect(),
            });
            let volume = p
                .targets
                .iter()
                .any(|t| t.param == "volume" && t.slot.is_none());
            // [router open (editor state), bypass, retrigger, ?]; the timed
            // modulators read them (`timed`), the amplitude envelope and the
            // kinds not carried do not.
            let amp_env = volume
                && matches!(p.modulator, Modulator::Ahdsr(_))
                && !out.mods.iter().any(|m| {
                    matches!(
                        m.route,
                        ir::ModRoute {
                            target: ir::ParamAddr::AmpEnvelope,
                            ..
                        }
                    )
                });
            let reads_flags = matches!(
                p.modulator,
                Modulator::Flex(_) | Modulator::Lfo(_) | Modulator::StepMod(_) | Modulator::Dbd(_)
            ) || (matches!(p.modulator, Modulator::Ahdsr(_)) && !amp_env);
            if !reads_flags {
                let is_glide = matches!(p.modulator, Modulator::Glide(_));
                // Retrigger (`+0xab8`, flag 2) is only read by free-running modulators
                // with `(+0xa4) & 0x80 != 0` (LFO and StepMod, [ref]);
                // envelopes, glide, and followers ignore it.
                for (flag, what) in [(1, "bypass"), (3, "flag 3")] {
                    if (amp_env && matches!(flag, 1 | 3)) || (is_glide && flag == 1) {
                        continue;
                    }
                    if p.unknown_flags.get(flag).is_some_and(|&b| b != 0) {
                        notes.ignored(&format!("internal modulator {what}"), &p.name);
                    }
                }
            }
            // `p.unknown_id` (`+0x538`) is an editor group-linking modulator instance id
            // ([ref],11384`); unused by `BGroup::UpdateTemplates` and DSP.
            match &p.modulator {
                // The first volume AHDSR is the amplitude envelope; if it also
                // has secondary targets (e.g. filterCutoff, pitch), those route
                // as a breakpoint copy via `timed`.
                Modulator::Ahdsr(e)
                    if volume
                        && !out.mods.iter().any(|m| {
                            matches!(
                                m.route,
                                ir::ModRoute {
                                    target: ir::ParamAddr::AmpEnvelope,
                                    ..
                                }
                            )
                        }) =>
                {
                    out.envelope = laws::envelope(e);
                    if let Some(t) = p
                        .targets
                        .iter()
                        .find(|t| t.param == "volume" && t.slot.is_none())
                    {
                        let scaled = p.unknown_flags.get(3).is_some_and(|&b| b != 0);
                        laws::envelope_depth(&mut out.envelope, t.signed_intensity(), scaled);
                    }
                    kontra_law::record(|| kontra_law::Application {
                        id: kontra_law::LawId("kontakt.ahdsr_envelope.v1"),
                        location: format!("groups/{group_index}/envelope"),
                        input: format!("{e:?}"),
                        output: format!("{:?}", out.envelope),
                    });
                    let target = p
                        .targets
                        .iter()
                        .position(|t| t.param == "volume" && t.slot.is_none());
                    out.mods.push(ir::Mod {
                        name: p.name.clone(),
                        slot: slot(n),
                        target: target.map_or(0, slot),
                        bypass: p.unknown_flags.get(1).is_some_and(|&b| b != 0),
                        route: ir::ModRoute::AMP_ENVELOPE,
                    });
                    if p.targets.len() > 1
                        && let Some(src) = timed(&mut out, &p, group_index, slot(n), target, notes)
                    {
                        timed_slots.push((n, src));
                    }
                    if p.targets.iter().any(is_ahdsr_knob_route) {
                        ahdsr_knobs.push((n, p.clone()));
                    }
                }
                Modulator::Flex(_)
                | Modulator::Lfo(_)
                | Modulator::StepMod(_)
                | Modulator::Ahdsr(_)
                | Modulator::Dbd(_)
                | Modulator::Follower(_) => {
                    let has_ahdsr_targets = p.targets.iter().any(is_ahdsr_knob_route);
                    let env_before = out.envelopes.len();
                    let src = if let Modulator::StepMod(s) = &p.modulator
                        && s.single_trigger
                        && (p.unknown_flags.get(2).is_some_and(|&f| f == 0)
                            || laws::step_mod_oneshot(s, None).is_none())
                    {
                        translate_step_mod_oneshot(&mut out, &p, s, slot(n), notes)
                    } else {
                        timed(&mut out, &p, group_index, slot(n), None, notes)
                    };
                    if let Some(src) = src {
                        if let Modulator::Flex(e) = &p.modulator
                            && laws::flex_tempo_synced(e)
                        {
                            for idx in env_before..out.envelopes.len() {
                                out.set_envelope_tempo_sync(idx, true);
                            }
                        }
                        timed_slots.push((n, src));
                    }
                    if has_ahdsr_targets {
                        ahdsr_knobs.push((n, p.clone()));
                    }
                }
                Modulator::Glide(g)
                    if let Some(t) = p
                        .targets
                        .iter()
                        .find(|t| t.param == "pitch" && t.slot.is_none()) =>
                {
                    let bypassed = p.unknown_flags.get(1).is_some_and(|&b| b != 0);
                    if !bypassed {
                        let law = laws::glide(g, t.signed_intensity());
                        kontra_law::record(|| kontra_law::Application {
                            id: kontra_law::LawId("kontakt.glide.v1"),
                            location: format!("groups/{group_index}/glide"),
                            input: format!("{g:?}"),
                            output: format!("{law:?}"),
                        });
                        out.glide = Some(law);
                    }
                    for t in p
                        .targets
                        .iter()
                        .filter(|t| t.param != "pitch" || t.slot.is_some())
                    {
                        let feature = format!("internal modulator glide -> {}", t.param);
                        notes.add(ir::Impact::Audible, &feature, &p.name);
                    }
                }
                m => {
                    let kind = match m {
                        Modulator::Flex(_)
                        | Modulator::Lfo(_)
                        | Modulator::StepMod(_)
                        | Modulator::Ahdsr(_)
                        | Modulator::Dbd(_) => "timed",
                        Modulator::Glide(_) => "glide",
                        Modulator::Follower(_) => "envelope follower",
                        Modulator::Other { .. } => "other",
                    };
                    for t in &p.targets {
                        let to = if t.slot.is_some() { "module " } else { "" };
                        let feature = format!("internal modulator {kind} -> {to}{}", t.param);
                        notes.add(ir::Impact::Audible, &feature, &p.name);
                    }
                }
            }
            if p.targets.iter().any(knob_route) {
                knobs.push((n, p));
            }
        }
    }
    knob_routes(&mut out, &knobs, &timed_slots, notes);
    internal_ahdsr_routes(&mut out, &ahdsr_knobs, &timed_slots, notes);
    external(
        group,
        group_index,
        &timed_slots,
        release_counter,
        &mut out,
        notes,
    )?;
    split_aftertouch_sources(group, &mut out);
    out.held = held(&v.start_criteria, v.voice_group_index);
    if let Some(record) = &source_record {
        out.held.extend(crate::source_pars::held(record, &v));
    }
    if let Some(decoded) = &decoded_source {
        match decoded.speed_unit {
            Some(0) => {}
            Some(unit) => out
                .held
                .push((-1, ir::held_key("$ENGINE_PAR_SPEED_UNIT"), unit)),
            None => notes.add(
                ir::Impact::Audible,
                "Time Machine saved speed unit",
                format!("{}: using the saved ratio without tempo sync", v.name),
            ),
        }
        if matches!(decoded.raw_mode, 2 | 5 | 8) && saved_speed < 0.05 {
            notes.add(
                ir::Impact::Audible,
                "Time Machine saved speed ratio",
                format!(
                    "{}: saved {saved_speed}×, minimum playback speed is 0.05×",
                    v.name
                ),
            );
        }
        out.held
            .extend(crate::source_pars::encode_source_meta(decoded));
    }
    // A decoded source already carries the quality (including Standard)
    // and its interpolation law. Preserve explicit High/Perfect without a source record.
    if v.interp_quality > 0 {
        out.set_interpolation(ir::Interpolation::from_raw(v.interp_quality));
    }
    if v.midi_channel > 0
        && let Some(ch) = u8::try_from(v.midi_channel - 1).ok().filter(|&c| c < 64)
    {
        out.set_midi_channel(Some(ch));
    }
    Ok(Translated {
        group: out,
        criteria: v.start_criteria.items,
    })
}

pub(crate) fn is_ahdsr_knob_route(t: &ni_file::kontakt::objects::ModTarget) -> bool {
    t.slot.is_some()
        && matches!(
            t.param.as_str(),
            "ahdsr_attack" | "ahdsr_hold" | "ahdsr_decay" | "ahdsr_sustain" | "ahdsr_release"
        )
}

fn ahdsr_stage_of(param: &str) -> Option<ir::EnvStage> {
    Some(match param {
        "ahdsr_attack" => ir::EnvStage::Attack,
        "ahdsr_hold" => ir::EnvStage::Hold,
        "ahdsr_decay" => ir::EnvStage::Decay,
        "ahdsr_sustain" => ir::EnvStage::Sustain,
        "ahdsr_release" => ir::EnvStage::Release,
        _ => return None,
    })
}

/// Routes internal modulators (LFO, Envelope, StepMod, Follower) onto AHDSR stage
/// time/level targets (both amplitude envelope and secondary staged envelopes).
fn internal_ahdsr_routes(
    out: &mut ir::Group,
    knobs: &[(usize, ni_file::kontakt::objects::InternalModParams)],
    timed_slots: &[(usize, ir::Source)],
    notes: &mut Notes,
) {
    for (n, p) in knobs {
        let Some(&(_, raw_source)) = timed_slots.iter().find(|(s, _)| s == n) else {
            continue;
        };
        let bypassed = p.unknown_flags.get(1).is_some_and(|&f| f != 0);
        for (target, t) in p
            .targets
            .iter()
            .enumerate()
            .filter(|(_, t)| is_ahdsr_knob_route(t))
        {
            let Some(stage) = ahdsr_stage_of(&t.param) else {
                continue;
            };
            let Some(at) = t.slot else {
                continue;
            };
            let is_amp = out
                .mods
                .iter()
                .any(|m| m.route.target == ir::ParamAddr::AmpEnvelope && m.slot == u16::from(at));
            let timed_env = timed_slots.iter().find_map(|&(slot_idx, src)| {
                if slot_idx != usize::from(at) {
                    return None;
                }
                match src {
                    ir::Source::Envelope(idx)
                        if out
                            .envelopes
                            .get(usize::from(idx))
                            .is_some_and(|e| e.stages) =>
                    {
                        Some(idx)
                    }
                    _ => None,
                }
            });
            if !is_amp && timed_env.is_none() {
                notes.add(
                    ir::Impact::Audible,
                    "internal modulator -> module knob",
                    &p.name,
                );
                continue;
            }
            let intensity = t.signed_intensity();
            let scale = laws::time_scale(raw_source, false);
            let law = if stage == ir::EnvStage::Sustain {
                // Internal modulators have linear source power (1) into Kontakt's cubic sustain law (S = u^3).
                ir::RouteLaw::Gain(ir::Curve::Depth { power: 3 })
            } else {
                ir::RouteLaw::Time(scale)
            };
            for env in [is_amp.then_some(None), timed_env.map(Some)]
                .into_iter()
                .flatten()
            {
                let mut route = ir::ModRoute::new(
                    raw_source,
                    ir::ParamAddr::EnvelopeStage {
                        envelope: env,
                        stage,
                    },
                    intensity,
                )
                .law(law);
                if t.lag_ms > 0 {
                    route = route.smooth(laws::route_tau_ms(t.lag_ms));
                }
                out.mods.push(ir::Mod {
                    name: p.name.clone(),
                    slot: u16::try_from(*n).unwrap_or(u16::MAX),
                    target: u16::try_from(target).unwrap_or(u16::MAX),
                    bypass: bypassed,
                    route,
                });
            }
        }
    }
}

/// Translates synced or free-clock one-shot Step Modulators via a clamped Ramp LFO
/// (`Clock::VoiceOneShot` / `Clock::FreeOneShot`) + stepped `ir::Transfer` table.
fn translate_step_mod_oneshot(
    out: &mut ir::Group,
    p: &ni_file::kontakt::objects::InternalModParams,
    s: &ni_file::kontakt::objects::StepMod,
    slot: u16,
    notes: &mut Notes,
) -> Option<ir::Source> {
    let clock = if p.unknown_flags.get(2).is_some_and(|&f| f == 0) {
        ir::Clock::FreeOneShot
    } else {
        ir::Clock::VoiceOneShot
    };
    let lfo = laws::step_mod_lfo_oneshot(s, clock)?;
    let lfo_idx = u8::try_from(out.lfos.len()).ok()?;
    out.lfos.push(lfo);
    out.set_lfo_oneshot(usize::from(lfo_idx), true);
    let raw_source = ir::Source::Lfo(lfo_idx);
    let bypassed = p.unknown_flags.get(1).is_some_and(|&f| f != 0);
    for (target, t) in p.targets.iter().enumerate() {
        if knob_route(t) || is_ahdsr_knob_route(t) {
            continue;
        }
        let signed = crate::modulation::is_signed(&t.param);
        let Some(table) = laws::step_mod_table(s, None, signed) else {
            continue;
        };
        let Ok(shaper_idx) = u8::try_from(out.shapers.len()) else {
            continue;
        };
        out.shapers.push(ir::Transfer {
            source: raw_source,
            table,
            stepped: true,
            smooth_s: 0.0,
        });
        let src = ir::Source::Shaped(shaper_idx);
        let intensity = t.signed_intensity();
        let route = match (t.param.as_str(), t.slot) {
            ("volume", None) => Some(
                ir::ModRoute::new(src, ir::ParamAddr::Volume, intensity)
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
            ),
            ("pan", None) => Some(ir::ModRoute::new(src, ir::ParamAddr::Pan, intensity)),
            ("pitch", None) => Some(
                ir::ModRoute::new(src, ir::ParamAddr::Pitch, intensity).span(laws::PITCH_SEMITONES),
            ),
            (param, Some(at)) => crate::modulation::slot_route(src, at, param, intensity),
            (param, None) => crate::modulation::bus_route(src, param, intensity),
        };
        let Some(mut kind) = route else {
            notes.add(
                ir::Impact::Audible,
                &format!("internal modulator step modulator -> {}", t.param),
                &p.name,
            );
            continue;
        };
        if t.lag_ms > 0 {
            kind = kind.smooth(laws::route_tau_ms(t.lag_ms));
        }
        out.mods.push(ir::Mod {
            name: p.name.clone(),
            slot,
            target: u16::try_from(target).unwrap_or(u16::MAX),
            bypass: bypassed,
            route: kind,
        });
    }
    Some(raw_source)
}

/// Splits legacy collapsed `ir::Source::Pressure` routes produced for external
/// modulators into distinct `ir::Source::PolyPressure` (`ModSource::PolyAftertouch`)
/// and `ir::Source::ChannelPressure` (`ModSource::MonoAftertouch`) sources.
fn split_aftertouch_sources(group: &Group, out: &mut ir::Group) {
    use ni_file::kontakt::objects::{ExternalModArray32, ModSource};
    let Some(chunk) = group.0.find_first(0x3c) else {
        return;
    };
    let Ok(list) = ExternalModArray32::try_from(chunk) else {
        return;
    };
    let Ok(slots) = list.slots() else {
        return;
    };
    let mut slot_map: Vec<(u16, ir::Source)> = Vec::new();
    for (ext_idx, raw) in slots {
        let Ok(p) = raw.params() else {
            continue;
        };
        let replacement = match p.source {
            ModSource::PolyAftertouch => ir::Source::PolyPressure,
            ModSource::MonoAftertouch => ir::Source::ChannelPressure,
            _ => continue,
        };
        let n = ext_idx.saturating_add(usize::from(laws::EXTERNAL_MOD_BASE));
        if let Ok(slot) = u16::try_from(n) {
            slot_map.push((slot, replacement));
        }
    }
    if slot_map.is_empty() {
        return;
    }
    let rewrite = |src: &mut ir::Source, to: ir::Source| {
        if *src == ir::Source::Pressure {
            *src = to;
        }
    };
    for m in &mut out.mods {
        let Some(&(_, to)) = slot_map.iter().find(|&&(s, _)| s == m.slot) else {
            continue;
        };
        rewrite(&mut m.route.source, to);
        if let ir::Source::Shaped(idx) = m.route.source
            && let Some(sh) = out.shapers.get_mut(usize::from(idx))
        {
            rewrite(&mut sh.source, to);
            if let ir::Source::Blend(b_idx) = sh.source
                && let Some(b) = out.blends.get_mut(usize::from(b_idx))
            {
                for term in &mut b.terms {
                    rewrite(&mut term.input.source, to);
                    for f in &mut term.factors {
                        rewrite(&mut f.input.source, to);
                    }
                }
            }
        } else if let ir::Source::Blend(b_idx) = m.route.source
            && let Some(b) = out.blends.get_mut(usize::from(b_idx))
        {
            for term in &mut b.terms {
                rewrite(&mut term.input.source, to);
                for f in &mut term.factors {
                    rewrite(&mut f.input.source, to);
                }
            }
        }
    }
}

/// What a script reads of a group's start criteria and voice group
/// ([`crate::engine_pars::CRITERIA`]): each of the four criteria, the saved
/// one where its mask bit is set, else the reference 8.13's fresh one.
fn held(list: &StartCriteriaList, voice_group: i32) -> Vec<(i8, u32, i32)> {
    let fresh = StartCriteriaParams {
        mode: 0,
        next_criteria: 0,
        key_min: 24,
        key_max: 24,
        controller: 1,
        cc_min: 0,
        cc_max: 64,
        cycle_class: 0,
        slice_zone_idx: -1,
        slice_zone_slice_idx: -1,
        sequencer_only: false,
    };
    let mut saved = list.items.iter();
    let mut out = Vec::with_capacity(4 * 11 + 1);
    for n in 0..4i8 {
        let c = if list.mask & (1 << n) != 0 {
            saved.next()
        } else {
            None
        };
        let c = c.unwrap_or(&fresh);
        let fields = [
            c.mode,
            c.next_criteria,
            c.key_min.into(),
            c.key_max.into(),
            c.controller.into(),
            c.cc_min.into(),
            c.cc_max.into(),
            c.cycle_class,
            c.slice_zone_idx,
            c.slice_zone_slice_idx,
            c.sequencer_only.into(),
        ];
        for (name, v) in crate::engine_pars::CRITERIA.iter().zip(fields) {
            out.push((n, ir::held_key(name), v));
        }
    }
    out.push((-1, ir::held_key("$ENGINE_PAR_VOICE_GROUP"), voice_group));
    out
}

/// Start options: key switches, controller ranges and round robins. Cycles count
/// per instrument; their length is the largest stored position plus one.
fn start_rules(groups: &mut [ir::Group], criteria: &[Vec<StartCriteriaParams>], notes: &mut Notes) {
    const ON_KEY: i32 = 1;
    const ON_CONTROLLER: i32 = 2;
    const CYCLE: i32 = 3;
    const RANDOM: i32 = 4;
    let midi = |v: i16| u8::try_from(v).ok().filter(|v| *v < 128);
    let rows = || criteria.iter().flatten();
    let cycle = rows()
        .filter(|c| c.mode == CYCLE)
        .map(|c| c.cycle_class + 1)
        .max()
        .unwrap_or(0);
    // One draw over every random row of the instrument (binary [ref]).
    let randoms = rows().filter(|c| c.mode == RANDOM).count();
    let mut random_position: usize = 0;
    for (group, rows) in groups.iter_mut().zip(criteria) {
        // A row's next_criteria joins it to the next active row.
        // Native Kontakt compiles start criteria into an unparenthesized KSP `if(not ...)`
        // where `and` binds tighter than `or`, as `Behaviour::starts` evaluates it.
        let mut join = ir::Join::And;
        for c in rows {
            if c.sequencer_only {
                group.set_sequencer_only(true);
            }
            let rule = match c.mode {
                0 => continue,
                ON_KEY => match (midi(c.key_min), midi(c.key_max)) {
                    (Some(lo), Some(hi)) if lo <= hi => ir::StartRule::Keyswitch { range: lo..=hi },
                    _ => continue,
                },
                ON_CONTROLLER => match (midi(c.controller), midi(c.cc_min), midi(c.cc_max)) {
                    (Some(cc), Some(lo), Some(hi)) if lo <= hi => {
                        ir::StartRule::Controller { cc, range: lo..=hi }
                    }
                    _ => continue,
                },
                CYCLE => ir::StartRule::RoundRobin {
                    scope: ir::RrScope::Global,
                    position: u8::try_from(c.cycle_class).unwrap_or(0),
                    length: u8::try_from(cycle).unwrap_or(u8::MAX),
                    random: false,
                    no_repeat: false,
                    release_redraws: false,
                },
                RANDOM => {
                    let pos = random_position;
                    random_position += 1;
                    // Binary [ref] (KONTAKT_START_CONDITIONS.md:60):
                    // uniform draw with no no-repeat check and fresh draw on release.
                    ir::StartRule::RoundRobin {
                        scope: ir::RrScope::Global,
                        position: u8::try_from(pos).unwrap_or(u8::MAX),
                        length: u8::try_from(randoms).unwrap_or(u8::MAX),
                        random: true,
                        no_repeat: false,
                        release_redraws: true,
                    }
                }
                other => {
                    notes.add(ir::Impact::Audible, "start option", format!("mode {other}"));
                    continue;
                }
            };
            let this = if group.start.is_empty() {
                ir::Join::And
            } else {
                join
            };
            group.start.push((this, rule));
            join = match c.next_criteria {
                1 => ir::Join::AndNot,
                2 => ir::Join::Or,
                _ => ir::Join::And,
            };
        }
    }
}

/// Whether a script sets a group's start mode by the underscored
/// `_set_engine_par` of Kontakt 2 and 3, where the set took effect. Kontakt 8
/// drops it (`HeldSet::Drop`), and there the panel's "Round Robin" button
/// these instruments carry layers its takes instead of alternating them.
fn switches_cycles(source: &str) -> bool {
    source.lines().any(|l| {
        contains_ascii_ci(l, "_set_engine_par") && contains_ascii_ci(l, "START_CRITERIA_MODE")
    })
}

/// Gives every group with no start rule, in an instrument with a round robin,
/// the cycle's first place, off until a script switches it on.
fn switched_cycles(groups: &mut [ir::Group]) {
    let cycle = groups
        .iter()
        .flat_map(|g| &g.start)
        .find_map(|(_, r)| match r {
            ir::StartRule::RoundRobin {
                random: false,
                length,
                ..
            } => Some(*length),
            _ => None,
        });
    let Some(length) = cycle else {
        return;
    };
    for group in groups.iter_mut().filter(|g| g.start.is_empty()) {
        group.cycling = Some(false);
        group.start.push((
            ir::Join::And,
            ir::StartRule::RoundRobin {
                scope: ir::RrScope::Global,
                position: 0,
                length,
                random: false,
                no_repeat: false,
                release_redraws: false,
            },
        ));
    }
}

/// All 10 Kontakt `BParSrcMode` values (`0..=9`: Sampler, Tone Machine,
/// Time Machine 1, DFD, Beat Machine, Time Machine 2, S1200, MP60, Time
/// Machine Pro, Wavetable) are modeled end-to-end by `kontra-behaviour` / `kontra-voice`.
const fn is_supported_source_mode(mode: u32) -> bool {
    mode <= 9
}

/// Intersects every zone's key and velocity range with the program's own
/// playable range (`low_key..=high_key`, `low_velocity..=high_velocity`).
/// Zones completely outside the program range are removed.
fn apply_program_range(
    groups: &mut [ir::Group],
    low_key: u8,
    high_key: u8,
    low_velocity: u8,
    high_velocity: u8,
) {
    if low_key == 0 && high_key >= 127 && low_velocity <= 1 && high_velocity >= 127 {
        return;
    }
    let empty = low_key > 127
        || low_velocity > 127
        || high_velocity < 1
        || low_key > high_key
        || low_velocity > high_velocity;
    if empty {
        for group in groups {
            group.zones.clear();
        }
        return;
    }
    let p_lk = low_key.min(127);
    let p_hk = high_key.min(127);
    let p_lv = low_velocity.clamp(1, 127);
    let p_hv = high_velocity.min(127);
    for group in groups {
        group.zones.retain_mut(|zone| {
            let lk = (*zone.keys.start()).max(p_lk);
            let hk = (*zone.keys.end()).min(p_hk);
            let lv = (*zone.velocities.start()).max(p_lv);
            let hv = (*zone.velocities.end()).min(p_hv);
            if lk > hk || lv > hv {
                return false;
            }
            let key_span = hk - lk;
            let vel_span = hv - lv;
            zone.keys = lk..=hk;
            zone.velocities = lv..=hv;
            zone.key_fade = (zone.key_fade.0.min(key_span), zone.key_fade.1.min(key_span));
            zone.velocity_fade = (
                zone.velocity_fade.0.min(vel_span),
                zone.velocity_fade.1.min(vel_span),
            );
            true
        });
    }
}

fn translate_zone(
    z: &ni_file::kontakt::objects::ZoneParams,
    loops: Option<&LoopArray>,
    sample: usize,
    frames: u64,
    reverse: bool,
    streaming: bool,
    notes: &mut Notes,
) -> Option<ir::Zone> {
    let midi = |v: i16| u8::try_from(v.clamp(0, 127)).unwrap_or(0);
    let (lk, hk, lv, hv) = (z.low_key, z.high_key, z.low_velocity, z.high_velocity);
    if lk > 127 || hk < 0 || lv > 127 || hv < 1 || lk > hk || lv > hv {
        return None; // No note can reach it.
    }
    let start = u64::try_from(z.sample_start).unwrap_or(0);
    // Kontakt stores the end relative to the end of the sample.
    let end = frames.saturating_sub(u64::from(z.sample_end.unsigned_abs()));
    if end <= start {
        notes.add(
            ir::Impact::Cosmetic,
            "empty zone",
            format!("{start}..{end}"),
        );
        return None;
    }
    // Mode 0 is off, mode 1 is until end, mode 2 is until release, mode 3 is one-shot.
    let mut found = Vec::new();
    let mut one_shot = false;
    for l in loops.into_iter().flat_map(|l| &l.items) {
        match l.mode {
            0 => continue,
            3 => {
                one_shot = true;
                continue;
            }
            1 | 2 if l.loop_length > 0 && l.loop_start >= 0 => {}
            1 | 2 => {
                let span = format!("{}+{}", l.loop_start, l.loop_length);
                notes.add(ir::Impact::Audible, "empty loop", span);
                continue;
            }
            mode => {
                notes.add(ir::Impact::Audible, "loop mode", format!("mode {mode}"));
                continue;
            }
        }
        let from = l.loop_start as u64;
        // Kontakt stores `loop_tuning` directly as a linear pitch ratio
        // ([ref], multiplied into playback step at [ref]).
        let tune_ratio = if l.loop_tuning > 0.0 && l.loop_tuning.is_finite() {
            l.loop_tuning
        } else {
            1.0
        };
        found.push(ir::Loop {
            start: from,
            end: from + l.loop_length as u64,
            crossfade: l.x_fade_length.max(0) as u64,
            count: u32::try_from(l.loop_count.max(0)).unwrap_or(0),
            alternating: l.alternating_loop,
            until_release: l.mode == 2,
            tune_ratio,
        });
    }
    // Preserve LoopArray slot order, matching Kontakt's loop-slot walk.
    // Sentinel `sample_start_mod_range < 0`: full zone
    // span when non-streaming (Sampler), 0 when streaming (DFD).
    let start_mod = if z.sample_start_mod_range < 0 {
        if streaming { 0 } else { end - start }
    } else {
        z.sample_start_mod_range as u64
    };
    Some(ir::Zone {
        id: 0,
        mix: Vec::new(),
        sample,
        keys: midi(lk)..=midi(hk),
        velocities: midi(lv).max(1)..=midi(hv),
        velocity_fade: (midi(z.fade_low_velocity), midi(z.fade_high_velocity)),
        key_fade: (midi(z.fade_low_key), midi(z.fade_high_key)),
        crossfades: Vec::new(),
        root: midi(z.root_key),
        tune: laws::semitones(z.zone_tune),
        volume_db: db(z.zone_volume),
        pan: z.zone_pan.clamp(-1.0, 1.0),
        start,
        end,
        start_mod,
        loops: found,
        one_shot,
        reverse,
        slot: 0,
        envelopes: Vec::new(),
    })
}

/// Chooses the script source for a Kontakt script slot: prefers a readable,
/// multi-line linked script file over stale inline text saved in the preset,
/// falling back to inline text if the linked file is absent, unreadable, or a
/// single-line stub.
pub(crate) fn select_script_source(
    inline: Option<String>,
    linked: Option<String>,
) -> Option<String> {
    let inline = inline.filter(|t| !t.trim().is_empty());
    let linked = linked.filter(|t| {
        let trimmed = t.trim();
        !trimmed.is_empty() && (inline.is_none() || trimmed.lines().count() >= 2)
    });
    linked.or(inline)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LinkedScript {
    Loaded(String),
    Missing,
    Unreadable(String),
}

#[cfg(test)]
impl LinkedScript {
    pub(crate) fn into_source(self) -> Option<String> {
        match self {
            Self::Loaded(text) => Some(text),
            Self::Missing | Self::Unreadable(_) => None,
        }
    }
}

pub(crate) fn read_linked_script(file: &str, res: &mut Resources) -> LinkedScript {
    let clean = file.replace('\\', "/");
    let clean = clean.trim_start_matches('/');
    let candidates = [
        format!("scripts/{clean}"),
        format!("scripts/{clean}.txt"),
        clean.to_owned(),
    ];
    let mut first_error: Option<String> = None;
    let mut saw_empty = false;
    for candidate in &candidates {
        match res.read_checked(candidate) {
            Ok(Some(bytes)) => {
                let text = BParScript::decode_source(bytes);
                if text.trim().is_empty() {
                    saw_empty = true;
                    continue;
                }
                return LinkedScript::Loaded(text);
            }
            Ok(None) => {}
            Err(err) => {
                first_error.get_or_insert(err);
            }
        }
    }
    if let Some(err) = first_error {
        return LinkedScript::Unreadable(err);
    }
    if saw_empty {
        return LinkedScript::Unreadable("empty script file".into());
    }
    if !res.unreadable.is_empty() {
        return LinkedScript::Unreadable("resource archive unreadable".into());
    }
    LinkedScript::Missing
}

fn leaf_name(raw: &str) -> &str {
    raw.rsplit(['/', '\\', '|'])
        .find(|part| !part.is_empty())
        .unwrap_or(raw)
}

fn sanitize_linked_script_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let norm = trimmed.replace(['\\', '|'], "/");
    let has_drive = norm.as_bytes().get(1) == Some(&b':')
        && norm.as_bytes().first().is_some_and(u8::is_ascii_alphabetic);
    if norm.starts_with('/') || has_drive || norm.contains("..") {
        return leaf_name(&norm).to_owned();
    }
    norm.trim_start_matches('/').to_owned()
}

fn script_slot_detail(
    slot: usize,
    description: Option<&str>,
    file: &str,
    reason: Option<&str>,
) -> String {
    let name = description.map(str::trim).filter(|s| !s.is_empty());
    let file = sanitize_linked_script_name(file);
    match (name, reason) {
        (Some(name), Some(reason)) => format!("slot {slot} ({name}): {file} ({reason})"),
        (Some(name), None) => format!("slot {slot} ({name}): {file}"),
        (None, Some(reason)) => format!("slot {slot}: {file} ({reason})"),
        (None, None) => format!("slot {slot}: {file}"),
    }
}

/// Slots in exported messages are one-based, including empty and bypassed slots.
pub(crate) fn resolve_script_source(
    slot: usize,
    description: Option<&str>,
    inline: Option<String>,
    linked: Option<(&str, LinkedScript)>,
    notes: &mut Notes,
) -> Option<String> {
    let Some((file, outcome)) = linked else {
        return select_script_source(inline, None);
    };
    if let LinkedScript::Loaded(text) = outcome {
        return select_script_source(inline, Some(text));
    }
    if let Some(text) = select_script_source(inline, None) {
        return Some(text);
    }
    let slot = slot + 1;
    match outcome {
        LinkedScript::Missing => notes.add(
            ir::Impact::Broken,
            "script linked file missing",
            script_slot_detail(slot, description, file, None),
        ),
        LinkedScript::Unreadable(reason) => notes.add(
            ir::Impact::Broken,
            "script linked file unreadable",
            script_slot_detail(slot, description, file, Some(&reason)),
        ),
        LinkedScript::Loaded(_) => {}
    }
    None
}

fn zone_rejection_detail(
    group: u32,
    group_name: Option<&str>,
    group_count: Option<usize>,
    zone_id: u32,
    z: &ni_file::kontakt::objects::ZoneParams,
    file: Option<&str>,
) -> String {
    use std::fmt::Write;
    let mut out = match (group_name, group_count) {
        (Some(name), _) if !name.is_empty() => format!("group {group} ({name})"),
        (_, Some(count)) => format!("group {group} (of {count})"),
        _ => format!("group {group}"),
    };
    let _ = write!(out, " zone {zone_id} keys {}..={}", z.low_key, z.high_key);
    if let Some(name) = file.map(leaf_name).filter(|s| !s.is_empty()) {
        let _ = write!(out, " file {name}");
    } else {
        let _ = write!(out, " filename_id {}", z.filename_id);
    }
    out
}

#[cfg(test)]
mod tests {
    use kontra_ir as ir;

    #[test]
    fn malformed_muted_loops_are_diagnosed_and_active_loops_fail() {
        let chunk = ni_file::kontakt::Chunk {
            id: super::LOOPS,
            data: vec![1, 0, 0x61, 0],
        };
        let mut notes = kontra_format::Notes::default();
        assert!(
            super::zone_loops(Some(&chunk), true, &mut notes)
                .unwrap()
                .is_none()
        );
        assert!(
            notes
                .finish()
                .iter()
                .any(|d| d.feature == "muted zone loops")
        );
        assert!(
            super::zone_loops(Some(&chunk), false, &mut kontra_format::Notes::default()).is_err()
        );
    }

    #[test]
    fn empty_and_unknown_loop_modes_are_audible_notes() {
        let z = ni_file::kontakt::objects::ZoneParams {
            sample_start: 0,
            sample_end: 0,
            sample_start_mod_range: 0,
            low_velocity: 1,
            high_velocity: 127,
            low_key: 0,
            high_key: 127,
            fade_low_velocity: 0,
            fade_high_velocity: 0,
            fade_low_key: 0,
            fade_high_key: 0,
            root_key: 60,
            zone_volume: 1.0,
            zone_pan: 0.0,
            zone_tune: 1.0,
            sample_present: true,
            filename_id: 0,
            filename_prefix: None,
            sample_data_type: 0,
            sample_rate: 48_000,
            num_channels: 2,
            num_frames: 1000,
            reserved1: 0,
            reserved2: None,
            root_note: 60,
            tuning: 0.0,
            reserved3: 0,
            reserved4: 0,
            unknown_tail: Vec::new(),
        };
        let entry = |mode, loop_start, loop_length| ni_file::kontakt::objects::Loop {
            mode,
            loop_start,
            loop_length,
            loop_count: 0,
            alternating_loop: false,
            loop_tuning: 0.0,
            x_fade_length: 0,
        };
        let loops = ni_file::kontakt::objects::LoopArray {
            mask: 0b0011_1111,
            slots: vec![0, 1, 2, 3, 4, 5],
            items: vec![
                entry(0, 0, 0),    // disabled: ignored silently
                entry(1, 10, 50),  // valid until-end
                entry(2, 100, 40), // valid until-release
                entry(1, 10, 0),   // empty length -> Audible note
                entry(2, -5, 20),  // negative start -> Audible note
                entry(3, 10, 20),  // one-shot -> sets one_shot without error
                entry(4, 10, 20),  // unknown mode -> Audible note
            ],
        };
        let mut notes = kontra_format::Notes::default();
        let zone = super::translate_zone(&z, Some(&loops), 0, 1000, false, false, &mut notes)
            .expect("zone translated");
        assert!(zone.one_shot);
        assert_eq!(zone.loops.len(), 2);
        assert!(!zone.loops[0].until_release);
        assert!(zone.loops[1].until_release);
        let mut found: Vec<_> = notes
            .finish()
            .into_iter()
            .map(|d| (d.impact, d.feature, d.detail))
            .collect();
        found.sort_by(|a, b| a.1.cmp(&b.1));
        assert_eq!(
            found,
            [
                (
                    ir::Impact::Audible,
                    "empty loop".into(),
                    "2× (examples: 10+0; -5+20)".into()
                ),
                (
                    ir::Impact::Audible,
                    "loop mode".into(),
                    "1× (first: mode 4)".into()
                ),
            ]
        );
    }

    /// A script that only reads a saved module's control, with no
    /// `$ENGINE_PAR_EFFECT_` anywhere, still gets the saved value and the
    /// slot's type (Conflux reads `$ENGINE_PAR_BITE_BITS`).
    #[test]
    fn a_reading_script_gets_the_saved_controls_without_loading_types() {
        let mut out = ir::Instrument::DEFAULT;
        out.scripts.push(ir::Script {
            name: String::new(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: "on init message(get_engine_par($ENGINE_PAR_BITE_BITS, -1, 0, 1)) end on"
                .into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        });
        let bits = ir::held_key("$ENGINE_PAR_BITE_BITS");
        let slots = crate::effects::Slots {
            types: vec![(ir::RackAt::Inserts, 0, 52)],
            held: vec![(ir::RackAt::Inserts, 0, bits, 8)],
            ..Default::default()
        };
        super::slot_shapes(&mut out, slots, &mut []);
        assert_eq!(out.slot_shapes.held, [(ir::RackAt::Inserts, 0, bits, 8)]);
        assert_eq!(out.slot_shapes.saved_types, [(ir::RackAt::Inserts, 0, 52)]);
    }

    #[test]
    fn negative_start_mod_range_sentinel_and_loop_order_and_tuning() {
        let z = ni_file::kontakt::objects::ZoneParams {
            sample_start: 100,
            sample_end: -100,
            sample_start_mod_range: -1,
            low_velocity: 1,
            high_velocity: 127,
            low_key: 0,
            high_key: 127,
            fade_low_velocity: 0,
            fade_high_velocity: 0,
            fade_low_key: 0,
            fade_high_key: 0,
            root_key: 60,
            zone_volume: 1.0,
            zone_pan: 0.0,
            zone_tune: 1.0,
            sample_present: true,
            filename_id: 0,
            filename_prefix: None,
            sample_data_type: 0,
            sample_rate: 48_000,
            num_channels: 2,
            num_frames: 1000,
            reserved1: 0,
            reserved2: None,
            root_note: 60,
            tuning: 0.0,
            reserved3: 0,
            reserved4: 0,
            unknown_tail: Vec::new(),
        };
        let loops = ni_file::kontakt::objects::LoopArray {
            mask: 0b0000_0011,
            slots: vec![0, 1],
            items: vec![
                // Slot 0 ends LATER than slot 1; slot order must be preserved.
                ni_file::kontakt::objects::Loop {
                    mode: 1,
                    loop_start: 500,
                    loop_length: 200,
                    loop_count: 2,
                    alternating_loop: false,
                    loop_tuning: 2.0,
                    x_fade_length: 0,
                },
                ni_file::kontakt::objects::Loop {
                    mode: 1,
                    loop_start: 150,
                    loop_length: 50,
                    loop_count: 0,
                    alternating_loop: false,
                    loop_tuning: 0.5,
                    x_fade_length: 0,
                },
            ],
        };
        let mut notes = kontra_format::Notes::default();
        let sampler = super::translate_zone(&z, Some(&loops), 0, 1000, false, false, &mut notes)
            .expect("sampler zone");
        assert_eq!(
            sampler.start_mod, 800,
            "-1 sentinel -> end - start in Sampler"
        );
        assert_eq!(sampler.loops.len(), 2);
        assert_eq!((sampler.loops[0].start, sampler.loops[0].end), (500, 700));
        assert_eq!((sampler.loops[1].start, sampler.loops[1].end), (150, 200));
        assert_eq!(sampler.loops[0].tune_ratio, 2.0);
        assert_eq!(sampler.loops[1].tune_ratio, 0.5);

        let dfd = super::translate_zone(&z, Some(&loops), 0, 1000, false, true, &mut notes)
            .expect("dfd zone");
        assert_eq!(dfd.start_mod, 0, "-1 sentinel -> 0 in DFD streaming");
    }

    #[test]
    fn kontakt_any_uses_oldest_without_released_preference() {
        let vg = super::voice_group(&ni_file::kontakt::objects::VoiceLimit {
            name: String::new(),
            max_num_voices: 4,
            kill_mode: 0,
            prefer_released: false,
            ms_fade_time: 10,
            exclusion_group: -1,
        });
        assert_eq!(vg.steal, ir::Steal::Oldest);
        assert!(!vg.prefer_released);
    }

    #[test]
    fn program_ignored_fields_fast_path_matches_debug_reflection() {
        for group_solo in [false, true] {
            let p = ni_file::kontakt::objects::ProgramPublicParams {
                name: "p".into(),
                volume: 0.5,
                tune: 1.0,
                high_key: 127,
                high_velocity: 127,
                library_id: 7,
                group_solo,
                instrument_author: "a".into(),
                resource_container_filename: Some(2),
                unknown_tail: vec![1, 2],
                ..Default::default()
            };
            let mut fast = kontra_format::Notes::default();
            super::check_ignored_program_fields(&mut fast, &p);
            let mut slow = kontra_format::Notes::default();
            slow.ignored_fields("program", &p, super::USED_PROGRAM, super::COSMETIC_PROGRAM);
            assert_eq!(fast.finish(), slow.finish());
        }
    }

    #[test]
    fn zone_ignored_fields_fast_path_matches_debug_reflection() {
        for tail in [Vec::new(), vec![1, 2, 3]] {
            let z = ni_file::kontakt::objects::ZoneParams {
                sample_start: 10,
                sample_end: 500,
                sample_present: true,
                filename_id: 3,
                filename_prefix: Some([1; 6]),
                root_note: 60,
                unknown_tail: tail,
                ..Default::default()
            };
            let mut fast = kontra_format::Notes::default();
            super::check_ignored_zone_fields(&mut fast, &z);
            let mut slow = kontra_format::Notes::default();
            slow.ignored_fields("zone", &z, super::USED_ZONE, super::COSMETIC_ZONE);
            assert_eq!(fast.finish(), slow.finish());
        }
    }

    #[test]
    fn group_ignored_fields_fast_path_matches_debug_reflection() {
        for (midi_channel, interp_quality, tail) in [
            (0, 0, Vec::new()),
            (-1, -1, Vec::new()),
            (3, 2, vec![1, 2]),
            (-2, 7, Vec::new()),
        ] {
            let v = ni_file::kontakt::objects::GroupParams {
                name: "g".into(),
                volume: 0.5,
                pan: 0.1,
                tune: 1.0,
                key_tracking: true,
                reverse: false,
                release_trigger: true,
                release_trigger_note_monophonic: true,
                rls_trig_counter: 4,
                midi_channel,
                voice_group_index: -1,
                fx_idx_amp_split_point: 8,
                muted: false,
                soloed: false,
                interp_quality,
                start_criteria: ni_file::kontakt::objects::StartCriteriaList {
                    mask: 1,
                    ..Default::default()
                },
                unknown_tail: tail,
            };
            let mut fast = kontra_format::Notes::default();
            super::check_ignored_group_fields(&mut fast, &v);
            let mut slow = kontra_format::Notes::default();
            slow.ignored_fields("group", &v, super::USED_GROUP, super::COSMETIC_GROUP);
            assert_eq!(fast.finish(), slow.finish());
        }
    }

    #[test]
    fn a_script_switched_cycle_gives_the_ruleless_group_its_first_place() {
        assert!(super::switches_cycles(
            "\t_set_engine_par($ENGINE_PAR_START_CRITERIA_MODE,3,0,0,-1)"
        ));
        // The modern name's set is dropped, as Kontakt 8 drops it.
        assert!(!super::switches_cycles(
            "set_engine_par($ENGINE_PAR_START_CRITERIA_MODE,3,0,0,-1)"
        ));
        let cycle = |position, length| {
            (
                ir::Join::And,
                ir::StartRule::RoundRobin {
                    scope: ir::RrScope::Global,
                    position,
                    length,
                    random: false,
                    no_repeat: false,
                    release_redraws: false,
                },
            )
        };
        let mut groups = vec![ir::Group::DEFAULT; 3];
        groups[1].start = vec![cycle(1, 3)];
        groups[2].start = vec![cycle(2, 3)];
        super::switched_cycles(&mut groups);
        assert_eq!(groups[0].start, [cycle(0, 3)]);
        assert_eq!(groups[0].cycling, Some(false));
        assert_eq!((groups[1].cycling, groups[2].cycling), (None, None));

        // Without a cycle there is nothing to switch.
        let mut plain = vec![ir::Group::DEFAULT; 2];
        super::switched_cycles(&mut plain);
        assert!(
            plain
                .iter()
                .all(|g| g.start.is_empty() && g.cycling.is_none())
        );
    }

    #[test]
    fn finish_reports_invalid_references() {
        let out = ir::Instrument {
            groups: vec![ir::Group {
                voice_group: Some(2),
                ..ir::Group::DEFAULT
            }],
            ..ir::Instrument::DEFAULT
        };
        let mut notes = kontra_format::Notes::default();
        notes.ignored("kept", 1);
        let out = super::finish(out, notes);
        let features: Vec<_> = out.diagnostics.iter().map(|d| d.feature.as_str()).collect();
        assert!(features.contains(&"ignored kept"), "{features:?}");
        assert!(
            features.contains(&"ir.group.voice_group_out_of_bounds"),
            "{features:?}"
        );
    }

    #[test]
    fn start_rules_ignore_skipped_join_handle_many_randoms_and_note_sequencer_only() {
        let row = |mode, next_criteria, key_min, key_max, sequencer_only| {
            ni_file::kontakt::objects::StartCriteriaParams {
                mode,
                next_criteria,
                key_min,
                key_max,
                controller: 0,
                cc_min: 0,
                cc_max: 0,
                cycle_class: 0,
                sequencer_only,
                slice_zone_idx: 0,
                slice_zone_slice_idx: 0,
            }
        };
        let mut groups = vec![ir::Group::DEFAULT];
        let mut notes = kontra_format::Notes::default();
        // Leading disabled row (mode 0) with next_criteria = 2 (Or) must not leak Or
        // onto the first active row; sequencer_only must emit a diagnostic.
        let criteria = vec![vec![
            row(0, 2, 0, 0, false),
            row(1, 0, 36, 36, true),
            row(0, 2, 0, 0, false),
            row(1, 0, 38, 38, false),
        ]];
        super::start_rules(&mut groups, &criteria, &mut notes);
        assert_eq!(
            groups[0].start,
            vec![
                (ir::Join::And, ir::StartRule::Keyswitch { range: 36..=36 }),
                (ir::Join::And, ir::StartRule::Keyswitch { range: 38..=38 }),
            ]
        );
        assert!(groups[0].sequencer_only());
        assert!(
            !notes
                .finish()
                .iter()
                .any(|d| d.feature == "start option sequencer_only")
        );

        // > 255 RANDOM rows must not overflow u8.
        let mut many_groups = vec![ir::Group::DEFAULT; 260];
        let many_criteria = vec![vec![row(4, 0, 0, 0, false)]; 260];
        super::start_rules(
            &mut many_groups,
            &many_criteria,
            &mut kontra_format::Notes::default(),
        );
        assert_eq!(
            many_groups[259].start[0].1,
            ir::StartRule::RoundRobin {
                scope: ir::RrScope::Global,
                position: u8::MAX,
                length: u8::MAX,
                random: true,
                no_repeat: false,
                release_redraws: true,
            }
        );
    }

    #[test]
    fn kt11_all_ten_kontakt_source_modes_are_supported_without_stale_diagnostics() {
        // Binary BParSrcMode 0..=9: Sampler, Tone Machine, TM1, DFD, Beat Machine,
        // TM2, S1200, MP60, TMPro, Wavetable — all modeled end-to-end.
        for mode in 0..=9u32 {
            assert!(
                super::is_supported_source_mode(mode),
                "source mode {mode} should be supported"
            );
        }
        assert!(!super::is_supported_source_mode(10));
    }

    #[test]
    fn inverted_host_volume_automation_starts_at_unity_gain_not_silence() {
        // Real-world regression (Performance Samples Vista - 3 Violins FFF Overlay):
        // CC12 maps instrument volume inverted (`from = 1.0, to = 0.0`). Before CC12
        // arrives, the route must evaluate to unity gain (1.0), not silence (0.0).
        let mut groups = vec![ir::Group::DEFAULT];
        let mut notes = kontra_format::Notes::default();
        let links = vec![
            crate::links::HostLink {
                cc: 12,
                from: 1.0,
                to: 0.0,
                name: "volume".into(),
            },
            crate::links::HostLink {
                cc: 7,
                from: 0.0,
                to: 1.0,
                name: "volume".into(),
            },
        ];
        super::apply_host_links(&mut groups, &links, &mut notes);
        assert!(notes.finish().is_empty());
        assert_eq!(groups[0].mods.len(), 2);

        let inv = &groups[0].mods[0].route;
        assert_eq!(inv.source, ir::Source::ControllerFrom { cc: 12, start: 0 });
        assert_eq!(inv.depth, -1.0);
        let ir::RouteLaw::Gain(curve) = inv.law else {
            panic!("expected Gain law");
        };
        assert!((curve.gain(inv.depth, 0.0) - 1.0).abs() < 1e-6);
        assert!(curve.gain(inv.depth, 1.0).abs() < 1e-6);

        let norm = &groups[0].mods[1].route;
        assert_eq!(
            norm.source,
            ir::Source::ControllerFrom { cc: 7, start: 127 }
        );
        assert_eq!(norm.depth, 1.0);
        assert!((curve.gain(norm.depth, 1.0) - 1.0).abs() < 1e-6);
        assert!(curve.gain(norm.depth, 0.0).abs() < 1e-6);
    }

    #[test]
    fn ascii_ci_script_helpers_match_uppercase_ksp() {
        assert!(super::contains_ascii_ci(
            "LOAD_IR_SAMPLE(\"hall\")",
            "load_ir_sample"
        ));
        assert!(super::contains_ascii_ci(
            "set_engine_par($engine_par_effect_type, 1, -1, 0, 1)",
            "$ENGINE_PAR_EFFECT_"
        ));
        assert_eq!(
            super::split_ascii_ci("LOAD_ARRAY(%Tbl, 2)", "load_array("),
            vec!["%Tbl, 2)"]
        );
    }

    #[test]
    fn group_dynamics_zero_is_silent_and_nonzero_or_malformed_is_diagnosed() {
        let group_with_dynamics = |body: Vec<u8>| {
            let mut private = Vec::new();
            // Minimal valid v0x74 Group private payload (name "G", defaults).
            let name = "G";
            private.extend_from_slice(&(name.len() as u32).to_le_bytes());
            for ch in name.encode_utf16() {
                private.extend_from_slice(&ch.to_le_bytes());
            }
            private.extend_from_slice(&1.0f32.to_le_bytes()); // volume
            private.extend_from_slice(&0.0f32.to_le_bytes()); // pan
            private.extend_from_slice(&1.0f32.to_le_bytes()); // tune
            private.extend_from_slice(&[1, 0, 0, 0, 0]); // key_tracking..
            private.extend_from_slice(&[0u8; 64]); // pad for optional fields
            let mut dyn_data = vec![0];
            dyn_data.extend_from_slice(&0x10u16.to_le_bytes());
            dyn_data.extend_from_slice(&body);
            ni_file::kontakt::objects::Group(ni_file::kontakt::StructuredObject {
                version: 0x74,
                private_data: private,
                public_data: Vec::new(),
                children: vec![ni_file::kontakt::Chunk {
                    id: super::GROUP_DYNAMICS,
                    data: dyn_data,
                }],
            })
        };
        let zero = group_with_dynamics(vec![0u8; 64 * 4]);
        assert!(zero.dynamics().unwrap().is_some_and(|d| !d.has_nonzero()));

        let mut nz = vec![0u8; 64 * 4];
        nz[0..4].copy_from_slice(&0.5f32.to_le_bytes());
        let nonzero = group_with_dynamics(nz);
        assert!(nonzero.dynamics().unwrap().is_some_and(|d| d.has_nonzero()));

        let malformed = group_with_dynamics(vec![0u8; 16]);
        assert!(malformed.dynamics().is_err());
    }

    #[test]
    fn program_key_and_velocity_range_intersects_and_drops_out_of_range_zones() {
        let mut z_inside = kontra_format::builder::ZoneBuilder::new(0, 1).build();
        z_inside.keys = 36..=72;
        z_inside.velocities = 20..=120;
        z_inside.key_fade = (12, 12);
        z_inside.velocity_fade = (30, 30);

        let mut z_outside_key = kontra_format::builder::ZoneBuilder::new(0, 1).build();
        z_outside_key.keys = 0..=40;
        z_outside_key.velocities = 1..=127;

        let mut z_outside_vel = kontra_format::builder::ZoneBuilder::new(0, 1).build();
        z_outside_vel.keys = 48..=60;
        z_outside_vel.velocities = 1..=40;

        let mut groups = vec![ir::Group {
            zones: vec![z_inside, z_outside_key, z_outside_vel],
            ..ir::Group::DEFAULT
        }];

        // Program playable range: C3..=G3 (48..=55), velocity 50..=100.
        super::apply_program_range(&mut groups, 48, 55, 50, 100);
        assert_eq!(groups[0].zones.len(), 1);
        let kept = &groups[0].zones[0];
        assert_eq!(kept.keys, 48..=55);
        assert_eq!(kept.velocities, 50..=100);
        assert_eq!(kept.key_fade, (7, 7));
        assert_eq!(kept.velocity_fade, (30, 30));
    }

    #[test]
    fn host_midi_automation_routes_volume_pan_and_tune_without_diagnostics() {
        let mut groups = vec![ir::Group::DEFAULT];
        let mut notes = kontra_format::Notes::default();
        let links = vec![
            crate::links::HostLink {
                cc: 7,
                from: 0.0,
                to: 0.793_7,
                name: "volume".into(),
            },
            crate::links::HostLink {
                cc: 10,
                from: -1.0,
                to: 1.0,
                name: "pan".into(),
            },
            crate::links::HostLink {
                cc: 21,
                from: 0.0,
                to: 1.0,
                name: "unknownTarget".into(),
            },
        ];
        super::apply_host_links(&mut groups, &links, &mut notes);
        assert_eq!(groups.first().map(|g| g.mods.len()), Some(2));
        assert_eq!(
            groups
                .first()
                .and_then(|g| g.mods.first())
                .map(|m| m.route.target),
            Some(ir::ParamAddr::Volume)
        );
        let diags = notes.finish();
        assert_eq!(diags.len(), 1);
        assert_eq!(
            diags.first().map(|d| d.feature.as_str()),
            Some("MIDI automation of unknownTarget")
        );
    }

    #[test]
    fn program_controller_options_keep_safe_defaults_until_offsets_verified() {
        let mut inst = ir::Instrument {
            groups: vec![ir::Group::DEFAULT],
            ..ir::Instrument::DEFAULT
        };
        let mut priv_data = vec![0u8; 16];
        priv_data[4] = 1; // std CC7/CC10 on
        priv_data[5] = 0; // unverified byte: must NOT silently disable CC #120/#123
        priv_data[10] = 2; // unverified byte: must NOT silently flip Sustain mode
        super::apply_program_controller_options(&mut inst, 0xb5, &priv_data);
        assert!(inst.accept_all_notes_off());
        assert_eq!(inst.sustain_mode(), ir::SustainMode::Standard);
    }

    #[test]
    fn ksp_comment_stripping_and_relative_performance_view_subpaths() {
        let src = r#"
on init
    { load_native_ui("commented_out") }
    message("{ not a comment }")
    load_native_ui("real_entry")
    load_performance_view("nested/sub_view")
    load_performance_view("../escape")
end on
"#;
        let clean = super::strip_ksp_comments(src);
        assert!(!clean.contains("commented_out"));
        assert!(clean.contains("\"{ not a comment }\""));
        assert!(clean.contains("load_native_ui(\"real_entry\")"));

        assert_eq!(
            super::safe_relative_subpath("nested/sub_view").as_deref(),
            Some("nested/sub_view")
        );
        assert_eq!(
            super::safe_relative_subpath("nested\\sub_view").as_deref(),
            Some("nested/sub_view")
        );
        assert_eq!(super::safe_relative_subpath("../escape"), None);
        assert_eq!(super::safe_relative_subpath("a/../b"), None);
        assert_eq!(super::safe_relative_subpath(""), None);
    }

    #[test]
    fn data_files_loads_subpath_nckp_and_ignores_commented_native_ui() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-translate-data-files-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let pv_dir = dir.join("Resources/performance_view/sub");
        let nui_dir = dir.join("Resources/native_ui");
        std::fs::create_dir_all(&pv_dir).unwrap();
        std::fs::create_dir_all(&nui_dir).unwrap();
        std::fs::write(pv_dir.join("panel.nckp"), b"NCKP_SUB").unwrap();
        std::fs::write(nui_dir.join("main.nui"), b"NUI_MAIN").unwrap();
        let nki = dir.join("Test.nki");
        std::fs::write(&nki, b"").unwrap();

        let script = r#"
on init
    { load_native_ui("wrong_entry") }
    load_native_ui("right_entry")
    load_performance_view("sub/panel")
    load_performance_view("../escape")
end on
"#;
        let mut res = None;
        let files = super::data_files(script, &nki, None, &mut res);
        assert!(
            files
                .iter()
                .any(|(k, v)| k == "sub/panel.nckp" && v == b"NCKP_SUB")
        );
        assert!(!files.iter().any(|(k, _)| k.contains("escape")));
        assert!(
            files
                .iter()
                .any(|(k, v)| k == "native_ui.entry" && v == b"right_entry")
        );
        assert!(
            files
                .iter()
                .any(|(k, v)| k == "native_ui/main.nui" && v == b"NUI_MAIN")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn linked_script_file_takes_precedence_over_stale_inline_text() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-translate-linked-1645-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Resources/scripts")).unwrap();
        let linked_path = dir.join("Resources/scripts/main.txt");
        std::fs::write(&linked_path, "on init\n  message(\"new file\")\nend on\n").unwrap();
        let nki = dir.join("Empty.nki");
        std::fs::write(&nki, b"").unwrap();

        let inline = Some("on init\n  message(\"old inline\")\nend on\n".to_owned());
        let mut res = crate::Resources::open_preferring(&nki, None);
        let linked = super::read_linked_script("main", &mut res).into_source();
        let chosen = super::select_script_source(inline.clone(), linked).unwrap();
        assert!(chosen.contains("new file"));

        // Single-line linked file falls back to inline text.
        std::fs::write(&linked_path, "{ stub }").unwrap();
        let mut res = crate::Resources::open_preferring(&nki, None);
        let linked = super::read_linked_script("main", &mut res).into_source();
        let chosen = super::select_script_source(inline.clone(), linked).unwrap();
        assert!(chosen.contains("old inline"));

        // Missing linked file falls back to inline text.
        std::fs::remove_file(&linked_path).unwrap();
        let mut res = crate::Resources::open_preferring(&nki, None);
        let linked = super::read_linked_script("main", &mut res).into_source();
        let chosen = super::select_script_source(inline, linked).unwrap();
        assert!(chosen.contains("old inline"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    fn script_slot_chunk(
        text: Option<&str>,
        bypass: bool,
        description: Option<&str>,
        textfile_name: Option<&str>,
    ) -> ni_file::kontakt::Chunk {
        let mut pub_data = Vec::new();
        match text {
            Some(s) => {
                pub_data.extend_from_slice(&(s.len() as u32).to_le_bytes());
                pub_data.extend_from_slice(s.as_bytes());
            }
            None => pub_data.extend_from_slice(&(-1i32).to_le_bytes()),
        }
        pub_data.extend_from_slice(&[0, 0, u8::from(bypass)]);
        pub_data.extend_from_slice(&0u32.to_le_bytes()); // password_hash len
        match description {
            Some(s) => {
                pub_data.extend_from_slice(&(s.len() as u32).to_le_bytes());
                pub_data.extend_from_slice(s.as_bytes());
            }
            None => pub_data.extend_from_slice(&(-1i32).to_le_bytes()),
        }
        match textfile_name {
            Some(s) => {
                pub_data.extend_from_slice(&(s.len() as u32).to_le_bytes());
                pub_data.extend_from_slice(s.as_bytes());
            }
            None => pub_data.extend_from_slice(&(-1i32).to_le_bytes()),
        }
        pub_data.extend_from_slice(&0u32.to_le_bytes()); // persistent count

        let mut data = vec![0]; // unstructured StructuredObject
        data.extend_from_slice(&0x60u16.to_le_bytes());
        data.extend_from_slice(&pub_data);
        ni_file::kontakt::Chunk {
            id: super::SCRIPT,
            data,
        }
    }

    #[test]
    fn rejected_zones_count_per_mapping_for_unresolved_sample_and_bad_group() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-translate-zone-reject-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let nki = dir.join("Zones.nki");
        std::fs::write(&nki, b"").unwrap();

        // 1 group ("Strings"), 4 zones with the same missing sample (cached filename_id 0)
        // plus 2 zones targeting invalid group index 4 (out of 1 group).
        let xml = r#"<?xml version="1.0"?>
<K2_Container index="0" type="single_program" version="0.50"><Programs>
<K2_Program index="0" name="ZoneDiag" version="0.80">
<Parameters/><Scripts/><Polyphony/><ProgramInsertFX/><ProgramSendFX/>
<Groups>
<K2_Group index="0" name="Strings" version="0.90">
<Parameters/><GroupStart/><PlaybackMode version="1.0"><V name="type" value="sampler"/></PlaybackMode>
<GroupInsertFX/><IntModulators/><ExtModulators/>
</K2_Group>
</Groups>
<Zones>
<K2_Zone index="0" groupIdx="0" version="0.92"><Parameters><V name="lowKey" value="36"/><V name="highKey" value="47"/><V name="rootKey" value="36"/></Parameters><Loops/><Sample><V name="file_ex2" value="@bbd007SamplesF00000015000Str_C2_Long.wav"/><V name="numChannels" value="2"/><V name="numFrames" value="1000"/></Sample><ZLEs/></K2_Zone>
<K2_Zone index="1" groupIdx="0" version="0.92"><Parameters><V name="lowKey" value="48"/><V name="highKey" value="59"/><V name="rootKey" value="48"/></Parameters><Loops/><Sample><V name="file_ex2" value="@bbd007SamplesF00000015000Str_C2_Long.wav"/><V name="numChannels" value="2"/><V name="numFrames" value="1000"/></Sample><ZLEs/></K2_Zone>
<K2_Zone index="2" groupIdx="0" version="0.92"><Parameters><V name="lowKey" value="60"/><V name="highKey" value="71"/><V name="rootKey" value="60"/></Parameters><Loops/><Sample><V name="file_ex2" value="@bbd007SamplesF00000015000Str_C2_Long.wav"/><V name="numChannels" value="2"/><V name="numFrames" value="1000"/></Sample><ZLEs/></K2_Zone>
<K2_Zone index="3" groupIdx="0" version="0.92"><Parameters><V name="lowKey" value="72"/><V name="highKey" value="83"/><V name="rootKey" value="72"/></Parameters><Loops/><Sample><V name="file_ex2" value="@bbd007SamplesF00000015000Str_C2_Long.wav"/><V name="numChannels" value="2"/><V name="numFrames" value="1000"/></Sample><ZLEs/></K2_Zone>
<K2_Zone index="4" groupIdx="4" version="0.92"><Parameters><V name="lowKey" value="84"/><V name="highKey" value="95"/><V name="rootKey" value="84"/></Parameters><Loops/><Sample><V name="file_ex2" value="@bbd007SamplesF00000015000Str_C2_Long.wav"/><V name="numChannels" value="2"/><V name="numFrames" value="1000"/></Sample><ZLEs/></K2_Zone>
<K2_Zone index="5" groupIdx="4" version="0.92"><Parameters><V name="lowKey" value="96"/><V name="highKey" value="107"/><V name="rootKey" value="96"/></Parameters><Loops/><Sample><V name="file_ex2" value="@bbd007SamplesF00000015000Str_C2_Long.wav"/><V name="numChannels" value="2"/><V name="numFrames" value="1000"/></Sample><ZLEs/></K2_Zone>
</Zones>
</K2_Program></Programs></K2_Container>"#;
        let bytes = crate::legacy_xml::chunk_stream(xml).expect("xml chunks");
        let chunks =
            ni_file::kontakt::KontaktChunks::read(std::io::Cursor::new(bytes)).expect("chunks");
        let inst = super::instrument(&nki, &chunks, None, &[], None, None).expect("instrument");
        assert!(inst.groups[0].zones.is_empty());

        let unresolved = inst
            .diagnostics
            .iter()
            .find(|d| d.feature == "zone skipped (unresolved sample)")
            .expect("unresolved sample zone diagnostic");
        assert_eq!(unresolved.impact, ir::Impact::Broken);
        assert!(
            unresolved.detail.starts_with("4× (examples: "),
            "all 4 zones sharing cached filename_id must be counted: {}",
            unresolved.detail
        );
        assert!(
            unresolved
                .detail
                .contains("group 0 (Strings) zone 0 keys 36..=47 file Str_C2_Long.wav"),
            "{}",
            unresolved.detail
        );
        assert!(
            unresolved.detail.contains("+1 more)"),
            "bounded to 3 examples with omission count: {}",
            unresolved.detail
        );

        let bad_group = inst
            .diagnostics
            .iter()
            .find(|d| d.feature == "zone skipped (invalid group)")
            .expect("invalid group zone diagnostic");
        assert_eq!(bad_group.impact, ir::Impact::Broken);
        assert!(
            bad_group.detail.starts_with("2× (examples: "),
            "{}",
            bad_group.detail
        );
        assert!(
            bad_group
                .detail
                .contains("group 4 (of 1) zone 4 keys 84..=95 file Str_C2_Long.wav"),
            "{}",
            bad_group.detail
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn linked_script_diagnostics_distinguish_missing_unreadable_and_ignore_empty_bypassed() {
        let dir = std::env::temp_dir().join(format!(
            "kontra-translate-script-diag-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Resources/scripts")).unwrap();
        // Empty linked script file -> unreadable ("empty script file").
        std::fs::write(dir.join("Resources/scripts/blank.txt"), "   \n").unwrap();
        let nki = dir.join("Scripts.nki");
        std::fs::write(&nki, b"").unwrap();

        let base_xml = r#"<?xml version="1.0"?>
<K2_Container index="0" type="single_program" version="0.50"><Programs>
<K2_Program index="0" name="ScriptDiag" version="0.80">
<Parameters/><Scripts/><Polyphony/><ProgramInsertFX/><ProgramSendFX/>
<Groups>
<K2_Group index="0" name="Main" version="0.90">
<Parameters/><GroupStart/><PlaybackMode version="1.0"><V name="type" value="sampler"/></PlaybackMode>
<GroupInsertFX/><IntModulators/><ExtModulators/>
</K2_Group>
</Groups>
<Zones/>
</K2_Program></Programs></K2_Container>"#;
        let bytes = crate::legacy_xml::chunk_stream(base_xml).expect("xml chunks");
        let mut chunks =
            ni_file::kontakt::KontaktChunks::read(std::io::Cursor::new(bytes)).expect("chunks");

        // Replace program children to include 5 script slots:
        // slot 0: missing linked file, no inline source -> Broken `script linked file missing`
        // slot 1: unreadable (empty) linked file, no inline source -> Broken `script linked file unreadable`
        // slot 2: missing linked file WITH usable inline fallback -> loads inline, NO diagnostic
        // slot 3: bypassed slot with missing linked file -> NO diagnostic
        // slot 4: empty slot (no inline, whitespace linked name) -> NO diagnostic
        let prog_chunk = chunks
            .0
            .iter_mut()
            .find(|c| c.id == 0x28)
            .expect("program chunk");
        let mut prog = ni_file::kontakt::StructuredObject::try_from(&*prog_chunk).expect("prog");
        prog.children.retain(|c| c.id != super::SCRIPT);
        prog.children.extend([
            script_slot_chunk(
                None,
                false,
                Some("Engine"),
                Some("/secret/local/missing.ksp"),
            ),
            script_slot_chunk(None, false, Some("EmptyFile"), Some("blank")),
            script_slot_chunk(
                Some("on init\n  message(\"SECRET_INLINE_BODY\")\nend on"),
                false,
                Some("Fallback"),
                Some("absent_with_inline.ksp"),
            ),
            script_slot_chunk(None, true, Some("Bypassed"), Some("bypassed_missing.ksp")),
            script_slot_chunk(Some("   "), false, None, Some("   ")),
        ]);
        let mut encoded = Vec::new();
        encoded.push(1);
        encoded.extend_from_slice(&prog.version.to_le_bytes());
        encoded.extend_from_slice(&(prog.private_data.len() as u32).to_le_bytes());
        encoded.extend_from_slice(&prog.private_data);
        encoded.extend_from_slice(&(prog.public_data.len() as u32).to_le_bytes());
        encoded.extend_from_slice(&prog.public_data);
        let mut children_bytes = Vec::new();
        for child in &prog.children {
            child.write(&mut children_bytes).unwrap();
        }
        encoded.extend_from_slice(&(children_bytes.len() as u32).to_le_bytes());
        encoded.extend_from_slice(&children_bytes);
        prog_chunk.data = encoded;

        let inst = super::instrument(&nki, &chunks, None, &[], None, None).expect("instrument");
        assert_eq!(inst.scripts.len(), 1);
        assert_eq!(inst.scripts[0].slot, 2);

        let missing = inst
            .diagnostics
            .iter()
            .find(|d| d.feature == "script linked file missing")
            .expect("missing linked script diagnostic");
        assert_eq!(missing.impact, ir::Impact::Broken);
        assert_eq!(missing.detail, "1× (first: slot 1 (Engine): missing.ksp)");
        assert!(
            !missing.detail.contains("/secret/local/"),
            "raw local path must not leak: {}",
            missing.detail
        );

        let unreadable = inst
            .diagnostics
            .iter()
            .find(|d| d.feature == "script linked file unreadable")
            .expect("unreadable linked script diagnostic");
        assert_eq!(unreadable.impact, ir::Impact::Broken);
        assert_eq!(
            unreadable.detail,
            "1× (first: slot 2 (EmptyFile): blank (empty script file))"
        );

        // No raw script text and no false errors for slots 2, 3, 4.
        for d in &inst.diagnostics {
            assert!(!d.detail.contains("SECRET_INLINE_BODY"), "{d:?}");
            assert!(!d.detail.contains("absent_with_inline"), "{d:?}");
            assert!(!d.detail.contains("bypassed_missing"), "{d:?}");
        }

        // Corrupt `.nkr` archive also classifies an unfound linked script as unreadable.
        std::fs::remove_file(dir.join("Resources/scripts/blank.txt")).unwrap();
        std::fs::write(dir.join("Scripts.nkr"), b"not a valid nkr archive").unwrap();
        let mut res = crate::Resources::open_preferring(&nki, None);
        assert!(!res.unreadable.is_empty());
        assert_eq!(
            super::read_linked_script("from_corrupt_archive", &mut res),
            super::LinkedScript::Unreadable("resource archive unreadable".into())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
