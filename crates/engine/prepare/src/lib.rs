//! Prepare: an IR instrument becomes an engine [`Plan`] off the audio thread,
//! loading every resident sample's preload into the store (05-STREAM.md §1).

use std::collections::HashMap;
use std::io;
use std::ops::{Range, RangeInclusive};
use std::path::Path;
use std::sync::Arc;

mod levels;

use kontra_ir as ir;
use kontra_stream::{
    BlobKey, Encoding, LoadRequest, MAX_CHANNELS, MemSource, Mix, Sample, SampleFmt, Source, Store,
    StreamClient,
};
use kontra_voice::{
    Ahdsr, GranularSpec, Loop, OSC_PERIOD, Oscillator, PERIOD, Read, Region, Shape, Shaper, Side,
    Warp,
};

use kontra_engine::{
    Atom, Bus, Control, Crossfade, Dormant, Group, Level, Plan, RoundRobin, RrCounter, Trigger,
    Zone, ZoneRules, compute_mod_mask, response,
};

/// Opens a sample's audio as the store reads it: decoded to packed PCM.
pub type Open<'a> = dyn Fn(&ir::Sample) -> io::Result<(Arc<dyn Source>, SampleFmt)> + Sync + 'a;

macro_rules! map_enum {
    ($val:expr, $src:path => $dst:path { $($variant:ident),+ $(,)? }) => {{
        use $src as __S;
        use $dst as __D;
        match $val { $(__S::$variant => __D::$variant,)+ }
    }};
}

fn saved_zone_desc<'a>(
    z: &'a ir::Zone,
    group: u32,
    sample_rate: u32,
    tune_semitones: f32,
    sample_idx: Option<u32>,
    custom_name: Option<&'a str>,
) -> kontra_engine::SavedZoneDesc<'a> {
    kontra_engine::SavedZoneDesc {
        id: z.id,
        group,
        keys: z.keys.clone(),
        velocities: z.velocities.clone(),
        root: z.root,
        start: z.start,
        end: z.end,
        start_mod: z.start_mod,
        sample_rate,
        volume_db: z.volume_db,
        pan: z.pan,
        tune_semitones,
        key_fade: z.key_fade,
        velocity_fade: z.velocity_fade,
        sample_idx,
        custom_name,
        loops: &z.loops,
    }
}

/// Builds the plan for `instrument` at the engine `rate`.
pub fn prepare(
    instrument: &ir::Instrument,
    rate: u32,
    store: &mut Store,
    open: &Open<'_>,
) -> (Plan, Vec<ir::Diagnostic>) {
    let mut diagnostics = ir::validate(instrument);
    let loaded = load_samples(instrument, store, open, &mut diagnostics);
    keep_heads(instrument, &loaded);
    let has_osc = instrument.groups.iter().any(|g| {
        !g.purged
            && g.generator
                .as_ref()
                .is_some_and(ir::Generator::is_synth_without_sample)
    });
    let osc_sentinel: Option<Arc<Sample>> = has_osc.then(|| load_osc_sentinel(store)).flatten();
    let shared: Arc<[Arc<ir::Sample>]> = instrument
        .samples
        .iter()
        .cloned()
        .map(Arc::new)
        .collect::<Vec<_>>()
        .into();
    let total_zones: usize = instrument.groups.iter().map(|g| g.zones.len()).sum();
    let client = store.client();
    let (mut zones, mut switches, mut polyphony, mut dormant) = (
        Vec::new(),
        Vec::<RangeInclusive<u8>>::new(),
        Vec::new(),
        Vec::new(),
    );
    let mut zone_table = kontra_engine::ZoneTable::with_capacity(total_zones, Arc::clone(&shared));
    let n_groups = instrument.groups.len();
    let (mut group_rules, mut group_oscs, mut group_granulars) = (
        Vec::with_capacity(n_groups),
        Vec::with_capacity(n_groups),
        Vec::with_capacity(n_groups),
    );
    for (index, group) in instrument.groups.iter().enumerate() {
        let group_id = u32::try_from(index).unwrap_or(u32::MAX);
        let osc_info = oscillator_of(group, &mut diagnostics);
        let granular_info = granular_of(group);
        group_oscs.push(osc_info.map(|(osc, _)| osc));
        group_granulars.push(granular_info.map(|(_, spec)| spec));
        if let Some(voices) = group.polyphony {
            polyphony.push((group_id, voices));
        }
        for (_, rule) in &group.start {
            if let ir::StartRule::Keyswitch { range } = rule
                && !switches.contains(range)
            {
                switches.push(range.clone());
            }
        }
        let rules = rules(group, &switches);
        for (member, z) in group.zones.iter().enumerate() {
            let member = u16::try_from(member).unwrap_or(u16::MAX);
            if let Some((_, tune_semitones)) = osc_info {
                let name = if group.name.is_empty() {
                    "<oscillator>"
                } else {
                    group.name.as_str()
                };
                zone_table.push_saved(saved_zone_desc(
                    z,
                    group_id,
                    rate,
                    (z.tune + tune_semitones) as f32,
                    None,
                    Some(name),
                ));
                if !group.purged
                    && let Some(sentinel) = &osc_sentinel
                {
                    let mut out = osc_zone((group, group_id, &rules), z, sentinel, tune_semitones);
                    out.member = member;
                    zones.push(out);
                }
                continue;
            }
            if let Some((None, _)) = granular_info {
                let name = if group.name.is_empty() {
                    "<texture>"
                } else {
                    group.name.as_str()
                };
                zone_table.push_saved(saved_zone_desc(
                    z,
                    group_id,
                    rate,
                    z.tune as f32,
                    None,
                    Some(name),
                ));
                if !group.purged
                    && let Some(sentinel) = &osc_sentinel
                {
                    let mut out = osc_zone((group, group_id, &rules), z, sentinel, 0.0);
                    out.root = z.root;
                    out.sample_rate = rate;
                    out.member = member;
                    zones.push(out);
                }
                continue;
            }
            let sample_idx = granular_info.and_then(|(s, _)| s).unwrap_or(z.sample);
            let Some(source) = instrument.samples.get(sample_idx) else {
                continue;
            };
            zone_table.push_saved(saved_zone_desc(
                z,
                group_id,
                source.rate,
                z.tune as f32,
                u32::try_from(sample_idx).ok(),
                None,
            ));
            if group.purged {
                continue;
            }
            let Some(Some(sample)) = loaded.get(sample_idx) else {
                continue;
            };
            let mut z_eff = z.clone();
            if granular_info.is_some() && z_eff.end == 0 {
                z_eff.end = source.frames;
            }
            let mut out = zone((group, group_id, &rules), &z_eff, source, sample, &client);
            out.member = member;
            zones.push(out);
        }
        if group.purged && !group.zones.is_empty() {
            dormant.push(dormant_of(instrument, group, group_id));
        }
        group_rules.push(rules);
    }
    let mut plan = Plan::new(zones, usize::from(instrument.voices));
    plan.dormant = Arc::new(dormant);
    plan.zone_table = Arc::new(zone_table);
    plan.groups = build_groups(
        &instrument.groups,
        group_rules,
        group_oscs,
        group_granulars,
        rate,
    );
    if !instrument.buses.is_empty() {
        plan.buses = build_buses(&instrument.buses);
    }
    plan.relays = build_relays(&instrument.groups);
    plan.output = instrument.output;
    plan.sustain_pedal = match instrument.sustain_mode() {
        ir::SustainMode::Standard => kontra_engine::SustainPedal::Holds,
        ir::SustainMode::NoRetrigger => kontra_engine::SustainPedal::SustainNoRetrigger,
        ir::SustainMode::Hold => kontra_engine::SustainPedal::Hold,
        ir::SustainMode::CcOnly => kontra_engine::SustainPedal::CcOnly,
    };
    plan.accept_all_notes_off = instrument.accept_all_notes_off();
    plan.route_pitch = instrument.route_pitch;
    plan.steal_whole_groups = instrument.steal_whole_groups;
    plan.recalled = instrument.recalled;
    plan.steal = ir::VoiceGroup {
        steal: instrument.steal,
        prefer_released: instrument.steal_released_first,
        fade_ms: instrument.steal_fade_ms,
        ..ir::VoiceGroup::DEFAULT
    };
    effects(&mut plan, instrument, rate, &mut diagnostics);
    plan.polyphony = polyphony;
    plan.voice_groups.clone_from(&instrument.voice_groups);
    plan.default_keyswitch = instrument
        .default_keyswitch
        .or_else(|| switches.iter().map(|r| *r.start()).min());
    plan.switches = switches;
    if let Some(graph) = &instrument.graph
        && graph.validate().is_empty()
    {
        plan.graph = Some(graph.clone());
    }
    plan.hat_control = instrument.hat_control;
    (plan, diagnostics)
}

fn build_groups(
    groups: &[ir::Group],
    group_rules: Vec<ZoneRules>,
    group_oscs: Vec<Option<Oscillator>>,
    group_granulars: Vec<Option<GranularSpec>>,
    rate: u32,
) -> Vec<Group> {
    groups
        .iter()
        .zip(group_rules)
        .zip(group_oscs)
        .zip(group_granulars)
        .map(|(((g, zones), oscillator), granular)| {
            let mut mod_sync = kontra_engine::ModSync::default();
            for m in &g.mods {
                if let Some(slot) = mod_sync.slot_mut(i32::from(m.slot))
                    && let Some(ir::Source::Envelope(idx)) = m.route.driver()
                    && let Some(e) = g.envelopes.get(usize::from(idx))
                {
                    if let Some(s) = e.sustain {
                        slot.flex_sustain = u8::try_from(s).unwrap_or(1);
                    }
                    if let Some(l) = e.loop_from {
                        slot.flex_loop_start = u8::try_from(l).unwrap_or(0);
                        slot.flex_loop = true;
                    }
                    if !e.stages && e.points.is_empty() && e.start == 0.0 {
                        slot.dbd_easy = true;
                    }
                }
            }
            Group {
                name: g.name.clone(),
                level: Level {
                    gain: gain(g.volume_db),
                    pan: g.pan,
                    tune: g.tune,
                },
                purged: g.purged,
                muted: g.muted,
                inserts: Vec::new(),
                amp_split: g.amp_split,
                mod_mask: compute_mod_mask(&g.mods),
                mods: g.mods.clone(),
                envelope: envelope(g.envelope, rate),
                envelopes: g.envelopes.clone(),
                lfos: g.lfos.clone(),
                shapers: g.shapers.clone(),
                blends: g.blends.clone(),
                followers: g.followers.clone(),
                routes: g.routes.clone(),
                release_trigger: g.trigger == ir::Trigger::Release,
                held: g.held.clone(),
                cycling: g.cycling,
                bus: g.bus,
                wavetable: g.effective_wavetable().copied().map(read),
                oscillator,
                granular,
                speed: g.speed,
                glide: g.glide,
                mod_sync,
                keytrack: g.keytrack,
                midi_channel: g.midi_channel(),
                phase_invert: g.phase_invert(),
                swap_lr: g.swap_lr(),
                direct_out: g.direct_out(),
                env_tempo_sync_mask: g.envelope_tempo_sync_mask(),
                lfo_oneshot_mask: g.lfo_oneshot_mask(),
                zones,
            }
        })
        .collect()
}

fn build_buses(buses: &[ir::Bus]) -> Vec<Bus> {
    buses
        .iter()
        .map(|b| Bus {
            name: b.name.clone(),
            gain: gain(b.volume_db),
            pan: b.pan,
            inserts: Vec::new(),
            sends: b.sends.clone(),
            to_main: b.to_main
                && !matches!(b.output, ir::Bus::BYPASS_INSERTS | ir::Bus::DIRECT_MAIN),
            output: b.output,
            muted: b.muted,
            solo: b.solo,
            solo_safe: b.solo_safe,
            enabled: true,
            mods: b.mods.clone(),
            blends: b.blends.clone(),
            lfos: b.lfos.clone(),
        })
        .collect()
}

fn build_relays(groups: &[ir::Group]) -> Vec<kontra_engine::NoteRelay> {
    let mut relays: Vec<kontra_engine::NoteRelay> = Vec::new();
    for g in groups {
        if g.relays.is_empty() {
            continue;
        }
        for z in &g.zones {
            for source_key in z.keys.clone() {
                for &r in &g.relays {
                    relays.push(kontra_engine::NoteRelay {
                        source_key,
                        on: r.on,
                        target_key: r.key,
                        velocity: r.velocity,
                        velocity_scale: r.velocity_scale,
                    });
                }
            }
        }
    }
    relays.sort_unstable();
    relays.dedup();
    relays
}

/// Applies a snapshot `instrument`'s group, zone, bus, modulation, routing, and
/// effect state onto an unmutated base `plan` without re-reading resident samples.
pub fn apply_snapshot(
    plan: &mut Plan,
    instrument: &ir::Instrument,
    rate: u32,
    client: &StreamClient,
    diagnostics: &mut Vec<ir::Diagnostic>,
) {
    if !instrument.buses.is_empty() {
        plan.buses = build_buses(&instrument.buses);
    }
    if instrument.groups.len() == plan.groups.len() {
        let mut resident: HashMap<(u32, u16), Arc<Sample>> =
            HashMap::with_capacity(plan.zones.len());
        let mut osc_sentinel: Option<Arc<Sample>> = None;
        for z in &plan.zones {
            let is_osc = plan
                .groups
                .get(z.group as usize)
                .is_some_and(|g| g.oscillator.is_some() || g.granular.is_some());
            if is_osc && osc_sentinel.is_none() {
                osc_sentinel = Some(Arc::clone(&z.region.sample));
            }
            resident.insert((z.group, z.member), Arc::clone(&z.region.sample));
        }
        // A snapshot may select another kit's groups: samples resident in
        // the previous snapshot can only be reused for groups whose zones
        // were all resident, and purged groups must not keep sounding zones.
        let group_loaded = |group: &ir::Group, group_id: u32| {
            !group.zones.is_empty()
                && group.zones.iter().enumerate().all(|(member, _)| {
                    u16::try_from(member)
                        .ok()
                        .is_some_and(|m| resident.contains_key(&(group_id, m)))
                })
        };
        let mut dormant = Vec::new();
        for (index, group) in instrument.groups.iter().enumerate() {
            let group_id = u32::try_from(index).unwrap_or(u32::MAX);
            let ready = !group.purged && group_loaded(group, group_id);
            if !ready && !group.zones.is_empty() {
                dormant.push(dormant_of(instrument, group, group_id));
            }
        }
        plan.dormant = dormant.into();
        let shared: Arc<[Arc<ir::Sample>]> = instrument
            .samples
            .iter()
            .cloned()
            .map(Arc::new)
            .collect::<Vec<_>>()
            .into();
        let total_zones: usize = instrument.groups.iter().map(|g| g.zones.len()).sum();
        let mut zone_table = kontra_engine::ZoneTable::with_capacity(total_zones, shared);
        let (mut zones, mut switches, mut polyphony) = (
            Vec::with_capacity(plan.zones.len()),
            Vec::<RangeInclusive<u8>>::new(),
            Vec::new(),
        );
        let n_groups = instrument.groups.len();
        let (mut group_rules, mut group_oscs, mut group_granulars) = (
            Vec::with_capacity(n_groups),
            Vec::with_capacity(n_groups),
            Vec::with_capacity(n_groups),
        );
        for (index, group) in instrument.groups.iter().enumerate() {
            let group_id = u32::try_from(index).unwrap_or(u32::MAX);
            let ready = !group.purged && group_loaded(group, group_id);
            let osc_info = oscillator_of(group, diagnostics);
            let granular_info = granular_of(group);
            group_oscs.push(osc_info.map(|(osc, _)| osc));
            group_granulars.push(granular_info.map(|(_, spec)| spec));
            if let Some(voices) = group.polyphony {
                polyphony.push((group_id, voices));
            }
            for (_, rule) in &group.start {
                if let ir::StartRule::Keyswitch { range } = rule
                    && !switches.contains(range)
                {
                    switches.push(range.clone());
                }
            }
            let rules = rules(group, &switches);
            for (member_idx, z) in group.zones.iter().enumerate() {
                let member = u16::try_from(member_idx).unwrap_or(u16::MAX);
                if let Some((_, tune_semitones)) = osc_info {
                    let name = if group.name.is_empty() {
                        "<oscillator>"
                    } else {
                        group.name.as_str()
                    };
                    zone_table.push_saved(saved_zone_desc(
                        z,
                        group_id,
                        rate,
                        (z.tune + tune_semitones) as f32,
                        None,
                        Some(name),
                    ));
                    if ready
                        && let Some(sentinel) =
                            resident.get(&(group_id, member)).or(osc_sentinel.as_ref())
                    {
                        let mut out =
                            osc_zone((group, group_id, &rules), z, sentinel, tune_semitones);
                        out.member = member;
                        zones.push(out);
                    }
                    continue;
                }
                if let Some((None, _)) = granular_info {
                    let name = if group.name.is_empty() {
                        "<texture>"
                    } else {
                        group.name.as_str()
                    };
                    zone_table.push_saved(saved_zone_desc(
                        z,
                        group_id,
                        rate,
                        z.tune as f32,
                        None,
                        Some(name),
                    ));
                    if ready
                        && let Some(sentinel) =
                            resident.get(&(group_id, member)).or(osc_sentinel.as_ref())
                    {
                        let mut out = osc_zone((group, group_id, &rules), z, sentinel, 0.0);
                        out.root = z.root;
                        out.sample_rate = rate;
                        out.member = member;
                        zones.push(out);
                    }
                    continue;
                }
                let sample_idx = granular_info.and_then(|(s, _)| s).unwrap_or(z.sample);
                let Some(source) = instrument.samples.get(sample_idx) else {
                    continue;
                };
                zone_table.push_saved(saved_zone_desc(
                    z,
                    group_id,
                    source.rate,
                    z.tune as f32,
                    u32::try_from(sample_idx).ok(),
                    None,
                ));
                if !ready {
                    continue;
                }
                let Some(sample) = resident.get(&(group_id, member)) else {
                    continue;
                };
                let mut z_eff = z.clone();
                if granular_info.is_some() && z_eff.end == 0 {
                    z_eff.end = source.frames;
                }
                let mut out = zone((group, group_id, &rules), &z_eff, source, sample, client);
                out.member = member;
                zones.push(out);
            }
            group_rules.push(rules);
        }
        plan.zones = zones;
        plan.zone_table = Arc::new(zone_table);
        plan.groups = build_groups(
            &instrument.groups,
            group_rules,
            group_oscs,
            group_granulars,
            rate,
        );
        plan.relays = build_relays(&instrument.groups);
        plan.output = instrument.output;
        if plan.sustain_pedal != kontra_engine::SustainPedal::ToScripts {
            plan.sustain_pedal = match instrument.sustain_mode() {
                ir::SustainMode::Standard => kontra_engine::SustainPedal::Holds,
                ir::SustainMode::NoRetrigger => kontra_engine::SustainPedal::SustainNoRetrigger,
                ir::SustainMode::Hold => kontra_engine::SustainPedal::Hold,
                ir::SustainMode::CcOnly => kontra_engine::SustainPedal::CcOnly,
            };
        }
        plan.accept_all_notes_off = instrument.accept_all_notes_off();
        plan.route_pitch = instrument.route_pitch;
        plan.steal_whole_groups = instrument.steal_whole_groups;
        plan.recalled = instrument.recalled;
        plan.steal = ir::VoiceGroup {
            steal: instrument.steal,
            prefer_released: instrument.steal_released_first,
            fade_ms: instrument.steal_fade_ms,
            ..ir::VoiceGroup::DEFAULT
        };
        plan.polyphony = polyphony;
        plan.voice_groups.clone_from(&instrument.voice_groups);
        plan.default_keyswitch = instrument
            .default_keyswitch
            .or_else(|| switches.iter().map(|r| *r.start()).min());
        plan.switches = switches;
        plan.graph = instrument
            .graph
            .as_ref()
            .filter(|g| g.validate().is_empty())
            .cloned();
        plan.hat_control = instrument.hat_control;
    }
    effects(plan, instrument, rate, diagnostics);
}

/// Puts `instrument`'s effects into `plan`.
pub fn effects(
    plan: &mut Plan,
    instrument: &ir::Instrument,
    rate: u32,
    diagnostics: &mut Vec<ir::Diagnostic>,
) {
    for (g, from) in plan.groups.iter_mut().zip(&instrument.groups) {
        g.inserts.clone_from(&from.inserts);
        g.amp_split = from.amp_split;
    }
    for (b, from) in plan.buses.iter_mut().zip(&instrument.buses) {
        b.inserts.clone_from(&from.inserts);
        (b.gain, b.pan) = (gain(from.volume_db), from.pan);
    }
    plan.inserts.clone_from(&instrument.inserts);
    plan.sends.clone_from(&instrument.sends);
    plan.main.clone_from(&instrument.main);
    plan.slot_laws.clone_from(&instrument.slot_laws);
    plan.slot_models.clone_from(&instrument.slot_models);
    plan.slot_shapes.clone_from(&instrument.slot_shapes);
    plan.impulses = instrument
        .impulses
        .iter()
        .map(|i| {
            match instrument
                .samples
                .get(i.sample)
                .ok_or_else(|| "no response sample".to_string())
                .and_then(|s| response(s, i, rate))
            {
                Ok(r) => Some(r),
                Err(e) => {
                    diagnostics.push(broken("impulse-open", e));
                    None
                }
            }
        })
        .collect();
    plan.impulse_laws = instrument
        .impulses
        .iter()
        .map(|i| {
            let name = instrument
                .samples
                .get(i.sample)
                .map_or("", |s| s.name.as_str());
            (kontra_engine::stem(name).to_lowercase(), *i)
        })
        .collect();
    plan.responses = instrument
        .responses
        .iter()
        .filter_map(|(name, i)| Some((name.clone(), instrument.samples.get(*i)?.clone())))
        .collect();
    for ((name, _), i) in plan.impulse_laws.iter().zip(&instrument.impulses) {
        if !plan.responses.iter().any(|(n, _)| n == name)
            && let Some(s) = instrument.samples.get(i.sample)
        {
            plan.responses.push((name.clone(), s.clone()));
        }
    }
}

fn dormant_of(instrument: &ir::Instrument, group: &ir::Group, id: u32) -> Dormant {
    let mut source = group.clone();
    let (mut samples, mut local) = (Vec::new(), HashMap::new());
    for z in &mut source.zones {
        let Some(s) = instrument.samples.get(z.sample) else {
            continue;
        };
        z.sample = *local.entry(z.sample).or_insert_with(|| {
            samples.push(s.clone());
            samples.len() - 1
        });
    }
    Dormant {
        group: id,
        source,
        samples,
    }
}

/// `plan` with purged group `group` loaded and its zones appended.
pub fn wake(
    plan: &Plan,
    group: u32,
    store: &mut Store,
    open: &Open<'_>,
) -> Option<(Plan, Vec<ir::Diagnostic>, usize)> {
    let d = plan.dormant.iter().find(|d| d.group == group)?;
    let mut out = plan.clone();
    let group_rules = wake_rules(plan, d);
    let (diagnostics, count) = wake_group_into(&mut out, d, &group_rules, store, open);
    out.dormant = Arc::new(
        plan.dormant
            .iter()
            .filter(|d| d.group != group)
            .cloned()
            .collect(),
    );
    Some((out, diagnostics, count))
}

/// Wakes every dormant group its plan now plays, loading all its samples in
/// one pass over the plan instead of cloning the plan per group (a snapshot
/// that switches among many groups wakes over a hundred at once).
pub fn wake_unpurged(
    plan: &Plan,
    store: &mut Store,
    open: &Open<'_>,
) -> Option<(Plan, Vec<ir::Diagnostic>, usize)> {
    let active: Vec<&Dormant> = plan
        .dormant
        .iter()
        .filter(|d| plan.groups.get(d.group as usize).is_some_and(|g| !g.purged))
        .collect();
    if active.is_empty() {
        return None;
    }
    let mut out = plan.clone();
    let mut diagnostics = Vec::new();

    // Long-lived groups are shared with the sample loading pass below; keep
    // their location in the combined instrument so their loaded samples can
    // be found again without opening each group separately.
    struct Slot<'a> {
        dormant: &'a Dormant,
        rules: ZoneRules,
        /// For sample groups, source sample index -> index in the combined
        /// instrument's samples.
        map: Vec<usize>,
    }
    let mut slots: Vec<Slot<'_>> = Vec::with_capacity(active.len());
    let mut combined_groups: Vec<ir::Group> = Vec::new();
    let mut combined_samples: Vec<ir::Sample> = Vec::new();
    let mut seen: HashMap<(std::path::PathBuf, u64, Option<u64>), usize> = HashMap::new();
    for d in active {
        let rules = wake_rules(plan, d);
        let mut source = d.source.clone();
        source.purged = false;
        let mut map = vec![usize::MAX; d.samples.len()];
        let mut intern = |local_idx: usize, map: &mut Vec<usize>| -> usize {
            if let Some(&idx) = map.get(local_idx)
                && idx != usize::MAX
            {
                return idx;
            }
            let Some(local) = d.samples.get(local_idx) else {
                return usize::MAX;
            };
            let key = (local.file.clone(), local.offset, local.len);
            let idx = *seen.entry(key).or_insert_with(|| {
                let index = combined_samples.len();
                combined_samples.push(local.clone());
                index
            });
            if let Some(slot) = map.get_mut(local_idx) {
                *slot = idx;
            }
            idx
        };
        // Oscillator and granular groups carry a sentinel sample rather than
        // samples of their own; they are woken after the batch load.
        let osc = {
            let mut probe = Vec::new();
            oscillator_of(&source, &mut probe).is_some()
                || matches!(granular_of(&source), Some((None, _)))
        };
        if !osc {
            let granular_info = granular_of(&source);
            let generator_sample = source
                .generator
                .as_ref()
                .and_then(ir::Generator::sample_index);
            let override_idx = granular_info.and_then(|(s, _)| s).or(generator_sample);
            let combined_override = override_idx.map(|local| intern(local, &mut map));
            for z in &mut source.zones {
                z.sample = combined_override.unwrap_or_else(|| intern(z.sample, &mut map));
            }
            if let (Some(idx), Some(generator_ref)) = (
                combined_override,
                source
                    .generator
                    .as_mut()
                    .and_then(ir::Generator::sample_index_mut),
            ) {
                *generator_ref = idx;
            }
            combined_groups.push(source.clone());
        }
        slots.push(Slot {
            dormant: d,
            rules,
            map,
        });
    }
    let loaded = if combined_groups.is_empty() {
        Vec::new()
    } else {
        let instrument = ir::Instrument {
            groups: combined_groups,
            samples: combined_samples,
            ..ir::Instrument::DEFAULT
        };
        load_samples(&instrument, store, open, &mut diagnostics)
    };
    let client = store.client();
    let mut woke = Vec::with_capacity(slots.len());
    for slot in &slots {
        let d = slot.dormant;
        let group = d.group;
        let mut source = d.source.clone();
        source.purged = false;
        let mut probe = Vec::new();
        if let Some((osc, tune_semitones)) = oscillator_of(&source, &mut probe) {
            let Some(sentinel) = load_osc_sentinel(store) else {
                diagnostics.extend(probe);
                continue;
            };
            if let Some(g) = out.groups.get_mut(group as usize) {
                g.oscillator = Some(osc);
            }
            for (member, z) in source.zones.iter().enumerate() {
                let mut built =
                    osc_zone((&source, group, &slot.rules), z, &sentinel, tune_semitones);
                built.member = u16::try_from(member).unwrap_or(u16::MAX);
                out.zones.push(built);
            }
            diagnostics.extend(probe);
            woke.push(group);
            continue;
        }
        let granular_info = granular_of(&source);
        if let Some((None, spec)) = granular_info {
            let Some(sentinel) = load_osc_sentinel(store) else {
                diagnostics.extend(probe);
                continue;
            };
            if let Some(g) = out.groups.get_mut(group as usize) {
                g.granular = Some(spec);
            }
            for (member, z) in source.zones.iter().enumerate() {
                let mut built = osc_zone((&source, group, &slot.rules), z, &sentinel, 0.0);
                built.root = z.root;
                built.sample_rate = 48_000;
                built.member = u16::try_from(member).unwrap_or(u16::MAX);
                out.zones.push(built);
            }
            diagnostics.extend(probe);
            woke.push(group);
            continue;
        }
        diagnostics.extend(probe);
        let zones_before = out.zones.len();
        let mut complete = true;
        let generator_sample = source
            .generator
            .as_ref()
            .and_then(ir::Generator::sample_index);
        for (member, z) in source.zones.iter().enumerate() {
            let local = granular_info
                .and_then(|(s, _)| s)
                .or(generator_sample)
                .unwrap_or(z.sample);
            let Some(from) = d.samples.get(local) else {
                complete = false;
                break;
            };
            let combined = slot.map.get(local).copied().unwrap_or(usize::MAX);
            let Some(Some(sample)) = loaded.get(combined) else {
                complete = false;
                break;
            };
            let mut z_eff = z.clone();
            if granular_info.is_some() && z_eff.end == 0 {
                z_eff.end = from.frames;
            }
            let mut built = zone((&source, group, &slot.rules), &z_eff, from, sample, &client);
            built.member = u16::try_from(member).unwrap_or(u16::MAX);
            out.zones.push(built);
        }
        if complete {
            woke.push(group);
        } else {
            out.zones.truncate(zones_before);
        }
    }
    let count = loaded.iter().flatten().count();
    out.dormant = Arc::new(
        plan.dormant
            .iter()
            .filter(|d| !woke.contains(&d.group))
            .cloned()
            .collect(),
    );
    Some((out, diagnostics, count))
}

fn wake_rules(plan: &Plan, d: &Dormant) -> ZoneRules {
    let mut source = d.source.clone();
    source.purged = false;
    rules(&source, &plan.switches)
}

fn wake_group_into(
    out: &mut Plan,
    d: &Dormant,
    group_rules: &ZoneRules,
    store: &mut Store,
    open: &Open<'_>,
) -> (Vec<ir::Diagnostic>, usize) {
    let group = d.group;
    let mut source = d.source.clone();
    source.purged = false;
    let instrument = ir::Instrument {
        groups: vec![source],
        samples: d.samples.clone(),
        ..ir::Instrument::DEFAULT
    };
    let [source] = instrument.groups.as_slice() else {
        return (Vec::new(), 0);
    };
    let mut diagnostics = Vec::new();
    let count = if let Some((osc, tune_semitones)) = oscillator_of(source, &mut diagnostics) {
        let Some(sentinel) = load_osc_sentinel(store) else {
            return (diagnostics, 0);
        };
        if let Some(g) = out.groups.get_mut(group as usize) {
            g.oscillator = Some(osc);
        }
        for (member, z) in source.zones.iter().enumerate() {
            let mut built = osc_zone((source, group, group_rules), z, &sentinel, tune_semitones);
            built.member = u16::try_from(member).unwrap_or(u16::MAX);
            out.zones.push(built);
        }
        0
    } else {
        let granular_info = granular_of(source);
        if let Some((None, spec)) = granular_info {
            let Some(sentinel) = load_osc_sentinel(store) else {
                return (diagnostics, 0);
            };
            if let Some(g) = out.groups.get_mut(group as usize) {
                g.granular = Some(spec);
            }
            for (member, z) in source.zones.iter().enumerate() {
                let mut built = osc_zone((source, group, group_rules), z, &sentinel, 0.0);
                built.root = z.root;
                built.sample_rate = 48_000;
                built.member = u16::try_from(member).unwrap_or(u16::MAX);
                out.zones.push(built);
            }
            0
        } else {
            let loaded = load_samples(&instrument, store, open, &mut diagnostics);
            let client = store.client();
            for (member, z) in source.zones.iter().enumerate() {
                let sample_idx = granular_info.and_then(|(s, _)| s).unwrap_or(z.sample);
                let (Some(from), Some(Some(sample))) =
                    (instrument.samples.get(sample_idx), loaded.get(sample_idx))
                else {
                    continue;
                };
                let mut z_eff = z.clone();
                if granular_info.is_some() && z_eff.end == 0 {
                    z_eff.end = from.frames;
                }
                let mut built = zone((source, group, group_rules), &z_eff, from, sample, &client);
                built.member = u16::try_from(member).unwrap_or(u16::MAX);
                out.zones.push(built);
            }
            loaded.iter().flatten().count()
        }
    };
    (diagnostics, count)
}

/// The plan with every user zone whose sample changed built as a playing zone.
pub fn user_zones(
    plan: &Plan,
    store: &mut Store,
    open: &Open<'_>,
) -> Option<(Plan, Vec<ir::Diagnostic>)> {
    let due: Vec<&kontra_engine::UserZone> = plan
        .user_zones
        .iter()
        .filter(|f| {
            f.source.as_ref().is_some_and(|s| {
                !plan
                    .user_loaded
                    .iter()
                    .any(|(id, l)| *id == f.id && Arc::ptr_eq(l, s))
            })
        })
        .collect();
    if due.is_empty() {
        return None;
    }
    let byte = |v: i32| u8::try_from(v).unwrap_or(u8::MAX);
    let zones: Vec<ir::Zone> = due
        .iter()
        .enumerate()
        .map(|(sample, f)| ir::Zone {
            id: f.id,
            sample,
            keys: f.keys.clone(),
            velocities: f.velocities.clone(),
            velocity_fade: (byte(f.fades[2]), byte(f.fades[3])),
            key_fade: (byte(f.fades[0]), byte(f.fades[1])),
            crossfades: Vec::new(),
            root: f.root,
            tune: f64::from(f.tune) / 100.0,
            volume_db: f.volume as f32 / 100.0,
            pan: f.pan as f32 / 1000.0,
            start: f.start,
            end: f.end,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        })
        .collect();
    let instrument = ir::Instrument {
        groups: vec![ir::Group {
            zones,
            ..ir::Group::DEFAULT
        }],
        samples: due
            .iter()
            .filter_map(|f| f.source.as_deref().cloned())
            .collect(),
        ..ir::Instrument::DEFAULT
    };
    let mut diagnostics = Vec::new();
    let loaded = load_samples(&instrument, store, open, &mut diagnostics);
    let (client, mut out) = (store.client(), plan.clone());
    let [group] = instrument.groups.as_slice() else {
        return None;
    };
    for (i, (f, z)) in due.iter().zip(&group.zones).enumerate() {
        let (Some(from), Some(Some(sample))) = (instrument.samples.get(i), loaded.get(i)) else {
            continue;
        };
        let rules = out
            .groups
            .get(f.group as usize)
            .map_or(ZoneRules::PLAIN, |g| g.zones.clone());
        let mut built = zone(
            (&ir::Group::DEFAULT, f.group, &rules),
            z,
            from,
            sample,
            &client,
        );
        built.region.loops = out
            .user_loop_pars_for(f.id)
            .and_then(kontra_engine::user_loops);
        match out.zones.iter_mut().find(|p| p.id == f.id) {
            Some(slot) => *slot = built,
            None => out.zones.push(built),
        }
        out.user_loaded.retain(|(id, _)| *id != f.id);
        if let Some(s) = &f.source {
            out.user_loaded.push((f.id, Arc::clone(s)));
        }
    }
    Some((out, diagnostics))
}

/// Instruments whose heads are kept after their part lets go of them.
const HEADS_KEPT: usize = 2;
/// Most pinned bytes kept for instruments no part may be playing. The newest
/// load is always kept (its part holds it anyway, so it costs nothing extra);
/// older ones go first once the total passes this.
const KEPT_BUDGET: u64 = 256 << 20;

/// The heads of the last instruments loaded, kept so switching back to one
/// re-reads nothing (the store's pinned table only holds weak references).
/// Bounded by count and by bytes: two large libraries used to stay pinned
/// for the whole session (6+ GB for two 3 GB instruments).
struct KeptHeads<T> {
    entries: std::collections::VecDeque<(std::path::PathBuf, u64, Vec<T>)>,
    budget: u64,
}

impl<T> KeptHeads<T> {
    const fn new(budget: u64) -> Self {
        Self {
            entries: std::collections::VecDeque::new(),
            budget,
        }
    }

    /// Keeps `heads` (`bytes` pinned) as the newest, dropping older entries
    /// past the count or byte budget.
    fn keep(&mut self, path: &Path, bytes: u64, heads: Vec<T>) {
        self.entries.retain(|(p, ..)| p != path);
        self.entries.push_back((path.to_path_buf(), bytes, heads));
        while self.entries.len() > HEADS_KEPT
            || (self.entries.len() > 1 && self.bytes() > self.budget)
        {
            self.entries.pop_front();
        }
    }

    fn bytes(&self) -> u64 {
        self.entries.iter().map(|(_, b, _)| b).sum()
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

static KEPT: std::sync::Mutex<KeptHeads<Arc<Sample>>> =
    std::sync::Mutex::new(KeptHeads::new(KEPT_BUDGET));

fn kept() -> std::sync::MutexGuard<'static, KeptHeads<Arc<Sample>>> {
    KEPT.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn keep_heads(instrument: &ir::Instrument, loaded: &[Option<Arc<Sample>>]) {
    let Some(path) = &instrument.source_path else {
        return;
    };
    let heads: Vec<_> = loaded.iter().flatten().cloned().collect();
    let bytes = heads.iter().map(|s| s.pinned_bytes()).sum();
    kept().keep(path, bytes, heads);
}

/// Lets go of every instrument's kept heads: on purge, and when the plugin
/// unloads. Pages a playing part still uses stay pinned through that part.
pub fn release_kept_heads() {
    kept().clear();
}

/// Pinned bytes held only for switching back to a recent instrument.
#[must_use]
pub fn kept_heads_bytes() -> u64 {
    kept().bytes()
}

#[allow(
    clippy::single_range_in_vec_init,
    reason = "each zone lists the sample ranges to preload; one range is a list of one"
)]
fn load_samples(
    instrument: &ir::Instrument,
    store: &mut Store,
    open: &Open<'_>,
    diagnostics: &mut Vec<ir::Diagnostic>,
) -> Vec<Option<Arc<Sample>>> {
    let mut used: HashMap<usize, Vec<(&ir::Zone, Option<ir::Stream>)>> = HashMap::new();
    for group in instrument.groups.iter().filter(|g| {
        !g.purged
            && !g
                .generator
                .as_ref()
                .is_some_and(ir::Generator::is_synth_without_sample)
    }) {
        if let Some(sample) = group
            .generator
            .as_ref()
            .and_then(ir::Generator::sample_index)
        {
            group
                .zones
                .iter()
                .for_each(|z| used.entry(sample).or_default().push((z, None)));
            continue;
        }
        group
            .zones
            .iter()
            .for_each(|z| used.entry(z.sample).or_default().push((z, group.stream)));
    }
    let mut used: Vec<_> = used.into_iter().collect();
    used.sort_by_key(|(_, zones)| {
        zones
            .iter()
            .map(|(z, _)| {
                z.keys
                    .start()
                    .saturating_sub(72)
                    .max(48u8.saturating_sub(*z.keys.end()))
            })
            .min()
            .unwrap_or(u8::MAX)
    });
    let mut speeds: HashMap<std::path::PathBuf, bool> = HashMap::new();
    let mut fast = |s: &ir::Sample| {
        *speeds
            .entry(s.file.clone())
            .or_insert_with(|| kontra_stream::fast_storage(&s.file))
    };
    let opened = parallel(&used, |(index, _)| match instrument.samples.get(*index) {
        Some(sample) => open(sample),
        None => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("no sample {index}"),
        )),
    });
    let wavetable = |g: &ir::Group| !g.purged && g.effective_wavetable().is_some();
    let any_table = instrument.groups.iter().any(wavetable);
    let tabled: Vec<usize> = instrument
        .groups
        .iter()
        .filter(|g| wavetable(g) || (any_table && !g.purged && g.stream.is_none()))
        .flat_map(|g| g.zones.iter().map(|z| z.sample))
        .collect();
    let (mut requests, mut slots) = (Vec::new(), Vec::new());
    let mut missing: std::collections::BTreeMap<&Path, (usize, &Path)> = Default::default();
    let mut told: std::collections::HashSet<(&Path, String)> = Default::default();
    for ((index, zones), result) in used.iter().zip(opened) {
        let name = instrument
            .samples
            .get(*index)
            .map_or("?", |s| s.name.as_str());
        let (source, fmt) = match result {
            Ok(opened) => opened,
            Err(e) => {
                match instrument.samples.get(*index) {
                    Some(s) if e.kind() == io::ErrorKind::NotFound => {
                        missing
                            .entry(s.file.parent().unwrap_or(Path::new("")))
                            .or_insert((0, &s.file))
                            .0 += 1;
                    }
                    Some(s) if told.insert((&s.file, e.to_string())) => {
                        diagnostics.push(broken(
                            "sample-open",
                            format!("{} cannot be read: {e}", s.file.display()),
                        ));
                    }
                    Some(_) => {}
                    None => diagnostics.push(broken("sample-open", format!("{name}: {e}"))),
                }
                continue;
            }
        };
        let Some(sample) = instrument.samples.get(*index) else {
            continue;
        };
        let fast = fast(sample);
        requests.push(LoadRequest {
            key: BlobKey {
                file: format!("{}#{}", sample.file.display(), sample.offset).into(),
                offset: sample.offset,
                fmt,
            },
            source,
            frames: sample.frames,
            pin: if tabled.contains(index) {
                std::iter::once(0..sample.frames).collect()
            } else {
                zones
                    .iter()
                    .flat_map(|&(z, stream)| match stream {
                        Some(stream) => {
                            let win = window(z, sample.frames, fmt, head(stream, fast));
                            let head_frames = (win.end.saturating_sub(win.start)).max(1);
                            let mut ranges = vec![win];
                            for l in &z.loops {
                                if z.reverse && l.end > z.end && l.end <= sample.frames {
                                    ranges.push(l.end.saturating_sub(head_frames)..l.end);
                                } else if !z.reverse && l.start < z.start && l.start < sample.frames
                                {
                                    ranges.push(
                                        l.start
                                            ..l.start
                                                .saturating_add(head_frames)
                                                .min(sample.frames),
                                    );
                                }
                            }
                            ranges
                        }
                        None => vec![0..sample.frames],
                    })
                    .collect()
            },
        });
        slots.push(*index);
    }
    let mut loaded = vec![None; instrument.samples.len()];
    let (now, later): (Vec<_>, Vec<_>) = slots
        .into_iter()
        .zip(requests)
        .partition(|(index, _)| tabled.contains(index));
    for (batch, whole) in [(now, true), (later, false)] {
        let (indices, batch): (Vec<_>, Vec<_>) = batch.into_iter().unzip();
        let results = if whole {
            store.load_many_now(batch)
        } else {
            store.load_many(batch)
        };
        for (index, result) in indices.into_iter().zip(results) {
            match result {
                Ok(s) => {
                    if let Some(slot) = loaded.get_mut(index) {
                        *slot = Some(s);
                    }
                }
                Err(e) => {
                    let (name, file) = instrument
                        .samples
                        .get(index)
                        .map_or((String::new(), Path::new("")), |s| {
                            (s.name.clone(), s.file.as_path())
                        });
                    if told.insert((file, e.to_string())) {
                        diagnostics.push(broken(
                            "sample-load",
                            format!("{} ({name}) is damaged: {e}", file.display()),
                        ));
                    }
                }
            }
        }
    }
    for (dir, (count, first)) in missing {
        diagnostics.push(broken(
            "samples not found",
            format!(
                "{count} sample{} not found in {}\nfirst: {}",
                if count == 1 { "" } else { "s" },
                dir.display(),
                first.display()
            ),
        ));
    }
    loaded
}

fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = items.len().div_ceil(workers).max(1);
    std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .chunks(chunk)
            .map(|part| scope.spawn(|| part.iter().map(&f).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

const FAST_HEAD: u32 = 12 << 10;

fn head(stream: ir::Stream, fast: bool) -> ir::Stream {
    if !fast {
        return stream;
    }
    ir::Stream {
        bytes_per_channel: stream.bytes_per_channel.min(FAST_HEAD),
        ..stream
    }
}

fn window(z: &ir::Zone, frames: u64, fmt: SampleFmt, stream: ir::Stream) -> Range<u64> {
    let grain = u64::from(stream.grain.max(1));
    let frame = fmt.bytes_per_frame().max(1) as i64;
    let off = i64::try_from(z.start_mod).unwrap_or(i64::MAX / 4);
    let pos = i64::try_from(if z.reverse {
        frames.saturating_sub(z.end)
    } else {
        z.start
    })
    .unwrap_or(0);
    let d = pos - off;
    let mut base = i64::from(stream.bytes_per_channel) * i64::from(fmt.channels);
    if d < 0 {
        base += frame * d;
    }
    let total = u64::try_from(base + off * frame * 2).unwrap_or(0);
    let head = total.div_ceil(grain) * grain / frame.unsigned_abs();
    let (lo, hi) = (
        u64::try_from(d).unwrap_or(0),
        u64::try_from(d).unwrap_or(0) + head,
    );
    if z.reverse {
        frames.saturating_sub(hi.min(frames))..frames.saturating_sub(lo.min(frames))
    } else {
        lo.min(frames)..hi.min(frames)
    }
}

fn mix(rows: &[[f32; 2]]) -> Option<Mix> {
    (!rows.is_empty()).then(|| {
        let mut mix = [[0.0; 2]; MAX_CHANNELS];
        mix.iter_mut().zip(rows).for_each(|(m, r)| *m = *r);
        mix
    })
}

/// A wavetable form as voices read it.
#[must_use]
pub fn warp(w: ir::Warp) -> Warp {
    let side = |s| map_enum!(s, ir::Side => Side { Minus, Plus, Both });
    let shape = match w.shape {
        ir::WarpShape::Skew { reach, side: s } => Shape::Skew {
            reach,
            side: side(s),
        },
        ir::WarpShape::Bend { side: s } => Shape::Bend { side: side(s) },
        ir::WarpShape::Off => Shape::Off,
        ir::WarpShape::Sync => Shape::Sync,
        ir::WarpShape::Cosine => Shape::Cosine,
        ir::WarpShape::Arcsine => Shape::Arcsine,
        ir::WarpShape::CosineArcsine => Shape::CosineArcsine,
        ir::WarpShape::Pulse => Shape::Pulse,
        ir::WarpShape::Flip => Shape::Flip,
        ir::WarpShape::Mirror => Shape::Mirror,
        ir::WarpShape::Quantize => Shape::Quantize,
        ir::WarpShape::Seesaw => Shape::Seesaw,
        ir::WarpShape::Exp => Shape::Exp,
        ir::WarpShape::Log => Shape::Log,
        ir::WarpShape::LogExp => Shape::LogExp,
    };
    let shaper = match w.shaper {
        ir::FormShaper::Blinds(n) => Shaper::Blinds(n),
        ir::FormShaper::Off => Shaper::Off,
        ir::FormShaper::Edges => Shaper::Edges,
        ir::FormShaper::Window => Shaper::Window,
        ir::FormShaper::Saturate => Shaper::Saturate,
        ir::FormShaper::Fold => Shaper::Fold,
        ir::FormShaper::Arch => Shaper::Arch,
        ir::FormShaper::Peak => Shaper::Peak,
        ir::FormShaper::Fall => Shaper::Fall,
        ir::FormShaper::Wrap => Shaper::Wrap,
    };
    Warp {
        shape,
        shaper,
        amount: w.amount,
    }
}

/// The voice's kind of mod oscillator.
#[must_use]
pub fn mod_kind(k: ir::ModOscKind) -> kontra_voice::ModOscKind {
    map_enum!(k, ir::ModOscKind => kontra_voice::ModOscKind {
        Off, Fm, FmBy, FmFeedback, Pm, PmPost, PmFeedback, Ring, Mix, Blend
    })
}

/// A group's wavetable as its voices read it.
#[must_use]
pub fn read(w: ir::Wavetable) -> Read {
    Read {
        position: w.position,
        phase: w.phase,
        phase_random: w.phase_random,
        gain: w.gain,
        inharmonic: kontra_voice::Inharmonic {
            on: w.inharmonic.on,
            amount: w.inharmonic.amount,
            range: w.inharmonic.range,
        },
        modosc: kontra_voice::ModOsc {
            kind: mod_kind(w.modosc.kind),
            amount: w.modosc.amount,
            tune: w.modosc.tune,
            tune_range: w.modosc.tune_range,
            fm_hz: w.modosc.fm_hz,
            wave: w.modosc.wave,
            unit: map_enum!(w.modosc.unit, ir::TuneUnit => kontra_voice::Unit { Semitones, Ratio, Hz }),
        },
        rate: 48_000.0,
        quality: map_enum!(w.quality, ir::Quality => kontra_voice::Quality { Lofi, Medium, High, Best }),
        warps: w.warps.map(warp),
    }
}

const TABLE_PITCH: (u8, u32) = (69, (440.0 * PERIOD) as u32);
const OSC_PITCH: (u8, u32) = (69, (440.0 * OSC_PERIOD) as u32);

fn oscillator_of(
    group: &ir::Group,
    diagnostics: &mut Vec<ir::Diagnostic>,
) -> Option<(Oscillator, f64)> {
    let g_spec = group.generator.as_ref()?;
    if let ir::Generator::Oscillator { wave, .. } = g_spec
        && matches!(wave, ir::Wave::Multi { .. } | ir::Wave::Chaos { .. })
    {
        diagnostics.push(ir::Diagnostic {
            impact: ir::Impact::Audible,
            feature: "generator.oscillator.wave".into(),
            detail: format!("unsupported oscillator waveform {:?}; using sine", wave),
        });
    }
    Group::voice_from_ir(g_spec).0
}

fn granular_of(group: &ir::Group) -> Option<(Option<usize>, GranularSpec)> {
    Group::voice_from_ir(group.generator.as_ref()?).1
}

fn load_osc_sentinel(store: &mut Store) -> Option<Arc<Sample>> {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let source: Arc<dyn Source> = Arc::new(MemSource::new(fmt, vec![0u8; 4]));
    store
        .load_many_now(vec![LoadRequest {
            key: BlobKey {
                file: "<oscillator>".into(),
                offset: 0,
                fmt,
            },
            source,
            frames: 1,
            pin: std::iter::once(0..1).collect(),
        }])
        .into_iter()
        .next()
        .and_then(Result::ok)
}

fn build_zone(
    region: Region,
    (root, rate): (u8, u32),
    group_id: u32,
    rules: &ZoneRules,
    z: &ir::Zone,
    tune_offset: f64,
    start_mod: u64,
) -> Zone {
    let mut out = Zone::new(region, root, rate);
    out.start_mod = start_mod;
    out.slot = z.slot;
    out.id = z.id;
    out.keys = z.keys.clone();
    out.velocities = z.velocities.clone();
    let has = |c| z.crossfades.iter().any(|x| x.control == c);
    out.fades = [
        if has(ir::CrossfadeControl::Velocity) {
            (0, 0)
        } else {
            z.velocity_fade
        },
        if has(ir::CrossfadeControl::Key) {
            (0, 0)
        } else {
            z.key_fade
        },
    ];
    out.range_crossfades();
    out.crossfades
        .extend(z.crossfades.iter().map(|xf| Crossfade {
            control: match xf.control {
                ir::CrossfadeControl::Velocity => Control::Velocity,
                ir::CrossfadeControl::Key => Control::Key,
                ir::CrossfadeControl::Cc(cc) => Control::Cc(cc),
            },
            fade_in: xf.fade_in,
            fade_out: xf.fade_out,
            law: xf.law,
        }));
    out.group = group_id;
    rules.apply(&mut out);
    out.one_shot |= z.one_shot;
    out.tune = z.tune + tune_offset;
    out.gain = gain(z.volume_db);
    out.pan = z.pan;
    out.envelopes.clone_from(&z.envelopes);
    out
}

fn osc_zone(
    (_group, group_id, rules): (&ir::Group, u32, &ZoneRules),
    z: &ir::Zone,
    sentinel: &Arc<Sample>,
    tune_semitones: f64,
) -> Zone {
    let region = Region {
        sample: Arc::clone(sentinel),
        start: 0,
        end: 1,
        loops: None,
        reverse: false,
        mix: None,
        table: None,
    };
    build_zone(region, OSC_PITCH, group_id, rules, z, tune_semitones, 0)
}

#[must_use]
pub fn tables(plan: &Plan, client: &StreamClient) -> Option<Plan> {
    let read = |z: &Zone| {
        plan.groups
            .get(z.group as usize)?
            .wavetable
            .filter(|_| z.region.table.is_none())
    };
    plan.zones.iter().any(|z| read(z).is_some()).then(|| {
        let mut out = plan.clone();
        for (z, read) in out.zones.iter_mut().zip(plan.zones.iter().map(read)) {
            let r = &z.region;
            let Some(table) =
                read.and_then(|w| levels::table(&r.sample, client, (r.start, r.end), w))
            else {
                continue;
            };
            z.region.table = Some(Arc::new(table));
            (z.root, z.sample_rate) = TABLE_PITCH;
        }
        out
    })
}

fn zone(
    (group, group_id, rules): (&ir::Group, u32, &ZoneRules),
    z: &ir::Zone,
    source: &ir::Sample,
    sample: &Arc<Sample>,
    client: &StreamClient,
) -> Zone {
    let end = z.end.min(source.frames);
    let region = Region {
        sample: Arc::clone(sample),
        start: z.start,
        end,
        loops: Region::pack_loops(z.loops.iter().map(|l| Loop {
            start: l.start,
            end: l.end,
            crossfade: l.crossfade,
            count: l.count,
            alternating: l.alternating,
            until_release: l.until_release,
            tune_ratio: l.tune_ratio,
        })),
        reverse: z.reverse,
        mix: mix(&z.mix).map(Arc::new),
        table: group
            .effective_wavetable()
            .copied()
            .and_then(|w| levels::table(sample, client, (z.start, end), read(w)))
            .map(Arc::new),
    };
    let pitch = if region.table.is_some() {
        TABLE_PITCH
    } else {
        (z.root, source.rate)
    };
    build_zone(region, pitch, group_id, rules, z, 0.0, z.start_mod)
}

fn rules(group: &ir::Group, switches: &[RangeInclusive<u8>]) -> ZoneRules {
    let mut slots: Vec<u16> = group.zones.iter().map(|z| z.slot).collect();
    slots.sort_unstable();
    slots.dedup();
    let trigger =
        map_enum!(group.trigger, ir::Trigger => Trigger { Attack, Release, First, Legato });
    let mut start: Vec<_> = group
        .start
        .iter()
        .filter_map(|(join, rule)| {
            let atom = match rule {
                ir::StartRule::Keyswitch { range } => {
                    Atom::Switch(u16::try_from(switches.iter().position(|r| r == range)?).ok()?)
                }
                ir::StartRule::Controller { cc, range } => Atom::Cc(*cc, range.clone()),
                ir::StartRule::RoundRobin {
                    scope,
                    position,
                    length,
                    random,
                    no_repeat,
                    release_redraws,
                } => Atom::RoundRobin(RoundRobin {
                    counter: map_enum!(*scope, ir::RrScope => RrCounter { Global, Key, Group }),
                    position: *position,
                    length: *length,
                    random: *random,
                    no_repeat: *no_repeat,
                    release_redraws: *release_redraws,
                }),
                ir::StartRule::Cycle { random } => Atom::RoundRobin(RoundRobin {
                    counter: RrCounter::Group,
                    position: 0,
                    length: u8::try_from(slots.len()).unwrap_or(u8::MAX),
                    random: *random,
                    no_repeat: *random,
                    release_redraws: false,
                }),
                ir::StartRule::Random { lo, hi } => Atom::Random { lo: *lo, hi: *hi },
                ir::StartRule::Recent { group, ms } => Atom::Recent {
                    group: u32::try_from(*group).ok()?,
                    ms: *ms,
                },
            };
            Some((*join, atom))
        })
        .collect();
    if group.sequencer_only() {
        start.push((ir::Join::And, Atom::SequencerOnly));
    }
    ZoneRules {
        start,
        slots,
        trigger,
        off_by: (group.off_by.iter())
            .filter_map(|&g| u32::try_from(g).ok())
            .collect(),
        voice_group: group.voice_group.and_then(|g| u32::try_from(g).ok()),
        keytrack: group.keytrack,
        release_decay_db: group.release_decay_db,
        one_shot: group.one_shot,
        pressure_stop: group.pressure_stop,
        release_group: group.release_group,
        repeat_cuts: group.repeat_cuts,
        offset_limited: group.offset_limited,
    }
}

/// A group envelope in frames at `rate`.
pub fn envelope(e: ir::Envelope, rate: u32) -> Ahdsr {
    let frames = |seconds: f32| (f64::from(seconds.max(0.0)) * f64::from(rate)).round() as u32;
    Ahdsr {
        attack: frames(e.attack),
        hold: frames(e.hold),
        decay: frames(e.decay),
        sustain: e.sustain.clamp(0.0, 1.0),
        release: frames(e.release).max(1),
        attack_shape: e.attack_shape,
        decay_shape: e.decay_shape,
        release_shape: e.release_shape,
        lag: frames(e.lag),
        delay: frames(e.delay),
        release_delay: frames(e.release_delay),
        floor: e.floor,
        depth: e.depth,
        one_shot: e.one_shot,
    }
}

fn gain(db: f32) -> f32 {
    ir::common::DB_GAIN.eval_unclamped(db)
}

fn broken(feature: &str, detail: String) -> ir::Diagnostic {
    ir::Diagnostic {
        impact: ir::Impact::Broken,
        feature: feature.into(),
        detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_stream::Encoding;

    /// Kept heads stay within the byte budget whatever is loaded: two 3 GiB
    /// libraries must not stay pinned together. The newest is always kept
    /// (its part is playing it), and small instruments still share the slots.
    #[test]
    fn kept_heads_stay_within_their_byte_budget() {
        const GIB: u64 = 1 << 30;
        let budget = 256 << 20;
        let mut kept = KeptHeads::<u32>::new(budget);
        for (i, name) in ["goliath", "david", "strings"].into_iter().enumerate() {
            kept.keep(Path::new(name), 3 * GIB, vec![i as u32]);
            let newest = kept.entries.back().map(|(p, ..)| p.clone());
            assert_eq!(newest.as_deref(), Some(Path::new(name)));
            assert!(
                kept.bytes() <= budget.max(3 * GIB),
                "{} bytes kept after loading {name}",
                kept.bytes()
            );
        }
        // Two small instruments fit together: switching back reloads nothing.
        kept.keep(Path::new("piano"), 10 << 20, vec![7]);
        kept.keep(Path::new("organ"), 10 << 20, vec![8]);
        assert_eq!(kept.entries.len(), 2);
        assert_eq!(kept.bytes(), 20 << 20);
        // Reloading one moves it to the front without duplicating it.
        kept.keep(Path::new("piano"), 10 << 20, vec![7]);
        assert_eq!(kept.entries.len(), 2);
        kept.clear();
        assert_eq!(kept.bytes(), 0);
    }

    #[test]
    fn released_heads_free_the_process_wide_table() {
        kept().keep(Path::new("released-test"), 1, Vec::new());
        release_kept_heads();
        assert_eq!(kept_heads_bytes(), 0);
    }

    const STEREO_24: SampleFmt = SampleFmt {
        encoding: Encoding::I24,
        channels: 2,
    };

    fn at(start: u64, start_mod: u64) -> ir::Zone {
        ir::Zone {
            id: 0,
            mix: Vec::new(),
            sample: 0,
            keys: 0..=127,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root: 60,
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            start,
            end: 1_000_000,
            start_mod,
            loops: Default::default(),
            one_shot: false,
            reverse: false,
            slot: 0,
            envelopes: Vec::new(),
        }
    }

    const DFD: ir::Stream = ir::Stream {
        bytes_per_channel: 61_440,
        grain: 6144,
    };

    #[test]
    fn the_window_follows_kontakts_preload_law() {
        // 60 KB per channel, stereo 24-bit: 122,880 bytes = 20 grains → 20,480 frames.
        assert_eq!(window(&at(0, 0), 1_000_000, STEREO_24, DFD), 0..20_480);
        // S.Mod 1000 from 5000: starts 1000 earlier, 2 × 1000 frames longer, rounded up to a grain.
        let w = window(&at(5_000, 1_000), 1_000_000, STEREO_24, DFD);
        assert_eq!(w.start, 4_000);
        assert_eq!(
            w.end - w.start,
            (122_880u64 + 12_000).div_ceil(6144) * 6144 / 6
        );
        // A start inside S.Mod of the head has less room behind it.
        let near = window(&at(100, 1_000), 1_000_000, STEREO_24, DFD);
        assert_eq!(near.start, 0);
        // A short sample clamps the window.
        assert_eq!(window(&at(0, 0), 500, STEREO_24, DFD), 0..500);
        // Fast storage: 12 KiB per channel, stereo 24-bit = 4 grains → 4096 frames.
        assert_eq!(
            window(&at(0, 0), 1_000_000, STEREO_24, head(DFD, true)),
            0..4096
        );
        assert_eq!(head(DFD, false), DFD);
    }

    #[test]
    fn generator_wavetable_prepares_table_and_read_without_legacy_field() {
        let wt = ir::Wavetable {
            position: 0.25,
            phase: 0.0,
            phase_random: 0.0,
            gain: 1.0,
            inharmonic: ir::Inharmonic::OFF,
            modosc: ir::ModOsc::OFF,
            quality: ir::Quality::High,
            warps: [ir::Warp::OFF; 2],
        };
        let frames = 2048u64;
        let pcm: Vec<u8> = (0..frames)
            .flat_map(|i| {
                let s = (i as f32 / frames as f32 * std::f32::consts::TAU).sin();
                s.to_le_bytes()
            })
            .collect();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let mut z = at(0, 0);
        z.end = frames;
        let inst = ir::Instrument {
            samples: vec![ir::Sample {
                name: "wt.wav".into(),
                file: "wt.wav".into(),
                offset: 0,
                len: Some(pcm.len() as u64),
                frames,
                rate: 48_000,
                channels: 1,
                keystream: None,
                raw: None,
            }],
            groups: vec![ir::Group {
                wavetable: None,
                generator: Some(ir::Generator::Wavetable(wt)),
                zones: vec![z],
                ..ir::Group::DEFAULT
            }],
            ..ir::Instrument::DEFAULT
        };
        let mut store = Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let (plan, diags) = prepare(&inst, 48_000, &mut store, &|_| {
            Ok((Arc::new(MemSource::new(fmt, pcm.clone())), fmt))
        });
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        assert!(plan.groups[0].wavetable.is_some());
        assert!((plan.groups[0].wavetable.unwrap().position - 0.25).abs() < 1e-6);
        assert!(plan.zones[0].region.table.is_some());
    }

    /// A zone `on init` moves from an in-memory bank group into a wavetable
    /// group gets its table right after init, though the store leaves heads
    /// for later: with a wavetable group live, the bank's samples load now.
    #[test]
    fn a_bank_zone_moved_into_a_wavetable_group_at_init_gets_its_table() {
        let frames = 8 * 2048u64;
        let pcm: Vec<u8> = (0..frames)
            .flat_map(|i| {
                ((i % 2048) as f32 / 2048.0 * std::f32::consts::TAU)
                    .sin()
                    .to_le_bytes()
            })
            .collect();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let sample = |name: &str| ir::Sample {
            name: name.into(),
            file: name.into(),
            offset: 0,
            len: Some(pcm.len() as u64),
            frames,
            rate: 48_000,
            channels: 1,
            keystream: None,
            raw: None,
        };
        let wt = ir::Wavetable {
            position: 0.0,
            phase: 0.0,
            phase_random: 0.0,
            gain: 1.0,
            inharmonic: ir::Inharmonic::OFF,
            modosc: ir::ModOsc::OFF,
            quality: ir::Quality::High,
            warps: [ir::Warp::OFF; 2],
        };
        let mut table_zone = at(0, 0);
        table_zone.end = frames;
        let mut bank_zone = at(0, 0);
        (bank_zone.id, bank_zone.sample, bank_zone.end) = (1, 1, frames);
        let inst = ir::Instrument {
            samples: vec![sample("table.wav"), sample("bank.wav")],
            groups: vec![
                ir::Group {
                    generator: Some(ir::Generator::Wavetable(wt)),
                    zones: vec![table_zone],
                    ..ir::Group::DEFAULT
                },
                ir::Group {
                    zones: vec![bank_zone],
                    ..ir::Group::DEFAULT
                },
            ],
            ..ir::Instrument::DEFAULT
        };
        let mut store = Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        store.defer_heads(true);
        let (mut plan, _) = prepare(&inst, 48_000, &mut store, &|_| {
            Ok((Arc::new(MemSource::new(fmt, pcm.clone())), fmt))
        });
        let bank = plan.zones.iter().position(|z| z.id == 1).unwrap();
        assert!(plan.zones[bank].region.table.is_none());
        plan.zones[bank].group = 0; // `set_zone_par($ZONE_PAR_GROUP)` in `on init`
        let tabled = tables(&plan, &store.client()).unwrap();
        assert!(tabled.zones[bank].region.table.is_some());
    }

    /// A streamed wavetable zone longer than its preload window still builds
    /// its table: every frame is pinned before `levels::table` reads it.
    #[test]
    fn streamed_wavetable_zone_longer_than_its_head_keeps_its_table() {
        let wt = ir::Wavetable {
            position: 0.0,
            phase: 0.0,
            phase_random: 0.0,
            gain: 1.0,
            inharmonic: ir::Inharmonic::OFF,
            modosc: ir::ModOsc::OFF,
            quality: ir::Quality::High,
            warps: [ir::Warp::OFF; 2],
        };
        // Mono f32 head = 61,440 bytes = 15,360 frames; the sample is 8× that.
        let frames = 8 * 15_360u64;
        let pcm: Vec<u8> = (0..frames)
            .flat_map(|i| {
                ((i % 2048) as f32 / 2048.0 * std::f32::consts::TAU)
                    .sin()
                    .to_le_bytes()
            })
            .collect();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let mut z = at(0, 0);
        z.end = frames;
        let inst = ir::Instrument {
            samples: vec![ir::Sample {
                name: "wt.wav".into(),
                file: "wt.wav".into(),
                offset: 0,
                len: Some(pcm.len() as u64),
                frames,
                rate: 48_000,
                channels: 1,
                keystream: None,
                raw: None,
            }],
            groups: vec![ir::Group {
                stream: Some(DFD),
                generator: Some(ir::Generator::Wavetable(wt)),
                zones: vec![z],
                ..ir::Group::DEFAULT
            }],
            ..ir::Instrument::DEFAULT
        };
        let mut store = Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        store.defer_heads(true);
        let (plan, diags) = prepare(&inst, 48_000, &mut store, &|_| {
            Ok((Arc::new(MemSource::new(fmt, pcm.clone())), fmt))
        });
        assert!(diags.is_empty(), "unexpected diagnostics: {diags:?}");
        assert!(plan.zones[0].region.table.is_some());
    }

    /// A purged wavetable group sharing a sample with a playing streamed
    /// group leaves that sample to its stream window: nothing is pinned
    /// whole until the wavetable group wakes.
    #[test]
    fn a_purged_wavetable_group_does_not_pin_a_shared_streamed_sample_whole() {
        let frames = 8 * 15_360u64;
        let pcm: Vec<u8> = (0..frames)
            .flat_map(|i| (i as f32).sin().to_le_bytes())
            .collect();
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let mut z = at(0, 0);
        z.end = frames;
        let wt = ir::Wavetable {
            position: 0.0,
            phase: 0.0,
            phase_random: 0.0,
            gain: 1.0,
            inharmonic: ir::Inharmonic::OFF,
            modosc: ir::ModOsc::OFF,
            quality: ir::Quality::High,
            warps: [ir::Warp::OFF; 2],
        };
        let pinned = |groups: Vec<ir::Group>| {
            let inst = ir::Instrument {
                samples: vec![ir::Sample {
                    name: "s.wav".into(),
                    file: "s.wav".into(),
                    offset: 0,
                    len: Some(pcm.len() as u64),
                    frames,
                    rate: 48_000,
                    channels: 1,
                    keystream: None,
                    raw: None,
                }],
                groups,
                ..ir::Instrument::DEFAULT
            };
            let mut store = Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
            let (_plan, _) = prepare(&inst, 48_000, &mut store, &|_| {
                Ok((Arc::new(MemSource::new(fmt, pcm.clone())), fmt))
            });
            store.pinned_bytes()
        };
        let streamed = ir::Group {
            stream: Some(DFD),
            zones: vec![z.clone()],
            ..ir::Group::DEFAULT
        };
        let purged_table = ir::Group {
            purged: true,
            generator: Some(ir::Generator::Wavetable(wt)),
            zones: vec![z],
            ..ir::Group::DEFAULT
        };
        assert_eq!(
            pinned(vec![streamed.clone(), purged_table]),
            pinned(vec![streamed])
        );
    }

    /// The saved default key switch is held at load, not the lowest range.
    #[test]
    fn the_saved_default_keyswitch_wins_over_the_lowest_range() {
        let group = |lo: u8| ir::Group {
            start: vec![(ir::Join::And, ir::StartRule::Keyswitch { range: lo..=lo })],
            ..ir::Group::DEFAULT
        };
        let default_of = |saved| {
            let inst = ir::Instrument {
                groups: vec![group(24), group(26)],
                default_keyswitch: saved,
                ..ir::Instrument::DEFAULT
            };
            let mut store = Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
            prepare(&inst, 48_000, &mut store, &|_| {
                Err(io::Error::new(io::ErrorKind::NotFound, "unused"))
            })
            .0
            .default_keyswitch
        };
        assert_eq!(default_of(Some(26)), Some(26));
        assert_eq!(default_of(None), Some(24));
    }

    #[test]
    fn prepare_surfaces_ir_validation_diagnostics_for_dangling_references() {
        let mut store = Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let inst = ir::Instrument {
            buses: vec![ir::Bus::new("Main")],
            groups: vec![ir::Group {
                bus: 9,
                zones: vec![ir::Zone {
                    sample: 42,
                    ..at(0, 0)
                }],
                ..ir::Group::DEFAULT
            }],
            ..ir::Instrument::DEFAULT
        };
        let (_plan, diags) = prepare(&inst, 48_000, &mut store, &|_| {
            Err(io::Error::new(io::ErrorKind::NotFound, "unused"))
        });
        assert!(
            diags
                .iter()
                .any(|d| d.feature == "ir.zone.sample_out_of_bounds"),
            "expected sample_out_of_bounds diagnostic, got {diags:?}"
        );
        assert!(
            diags
                .iter()
                .any(|d| d.feature == "ir.group.bus_out_of_bounds"),
            "expected bus_out_of_bounds diagnostic, got {diags:?}"
        );
    }
}
