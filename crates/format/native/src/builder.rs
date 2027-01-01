//! Lower a native Luau declaration to plain zones before sample resolution.
//! No builder state or script source is needed by the audio engine.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, Ordering};

use mlua::{Function, Lua, LuaOptions, StdLib, Table, VmState, chunk::ChunkMode};

use crate::{
    BuilderSpec, CrossfadeControlSpec, CrossfadeLawSpec, CrossfadeSpec, Error, InstrumentSpec,
};

pub(crate) const MAX_SOURCE_BYTES: usize = 256 * 1024;
const MAX_HEAP_BYTES: usize = 64 * 1024 * 1024;
const MAX_CHECKPOINTS: u32 = 4_000_000;

pub(crate) fn resolve(spec: &InstrumentSpec) -> Result<Cow<'_, InstrumentSpec>, Error> {
    crate::validate_version(spec)?;
    let Some(builder) = &spec.builder else {
        return Ok(Cow::Borrowed(spec));
    };
    let BuilderSpec::Source(source) = builder else {
        return Err(Error::Builder(
            "external entry requires an unpacked project folder".into(),
        ));
    };
    if source.len() > MAX_SOURCE_BYTES {
        return Err(Error::Builder("source exceeds 256 KiB".into()));
    }
    if spec
        .scripts
        .iter()
        .any(|s| s.dialect != crate::schema::DialectSpec::Lua)
    {
        return Err(Error::Builder(
            "native builders support only Luau performance slots".into(),
        ));
    }
    // The declaration only sees zone tags. Explicit performance slots travel
    // unchanged with the resolved map and run in their own machines.
    compile(spec, source)
        .map(Cow::Owned)
        .map_err(|e| Error::Builder(e.to_string()))
}

fn compile(spec: &InstrumentSpec, source: &str) -> mlua::Result<InstrumentSpec> {
    let lua = Lua::new_with(StdLib::TABLE | StdLib::MATH, LuaOptions::new())?;
    lua.enable_jit(false);
    lua.set_memory_limit(MAX_HEAP_BYTES)?;
    lua.sandbox(true)?;
    let checkpoints = AtomicU32::new(0);
    lua.set_interrupt(move |_| {
        if checkpoints.fetch_add(1, Ordering::Relaxed) >= MAX_CHECKPOINTS {
            return Err(mlua::Error::runtime(
                "native builder exceeded its execution budget",
            ));
        }
        Ok(VmState::Continue)
    });

    let tags = lua.create_table()?;
    for zone in spec.groups.iter().flat_map(|g| &g.zones) {
        tags.raw_push(
            lua.create_table_from(zone.tags.iter().map(|(k, v)| (k.as_str(), v.as_str())))?,
        )?;
    }
    let (env, finish): (Table, Function) = lua
        .load(include_str!("builder.luau"))
        .set_name("@kontra/v1")
        .call(tags)?;
    let result = lua
        .load(source)
        .set_mode(ChunkMode::Text)
        .set_name("@instrument.luau")
        .set_environment(env)
        .call::<mlua::Value>(())?;
    let edits: Table = finish.call(result)?;

    let mut output = spec.clone();
    if output.name.is_empty() && output.metadata.as_ref().is_none_or(|m| m.name.is_empty()) {
        output.name = edits.raw_get("id")?;
    }
    output.builder = None;
    output.version = crate::schema::DATA_VERSION;
    let mut index = 0usize;
    let mut next_id = 0u32;
    // Zones with the same map and non-axis tags must cover the full grid.
    // Recording identity (mic, take, role, etc.) stays in the key.
    let required: usize = edits.raw_get("corners")?;
    for group in &mut output.groups {
        let mut coverage = BTreeMap::new();
        let mut selected = Vec::new();
        for mut zone in std::mem::take(&mut group.zones) {
            index += 1;
            // Filtering must not renumber later script-addressable zones.
            let id = *zone.id.get_or_insert(next_id);
            next_id = id.max(next_id).saturating_add(1);
            let Some(edit) = edits.raw_get::<Option<Table>>(index)? else {
                continue;
            };
            let mut tags = std::mem::take(&mut zone.tags);
            zone.volume_db += edit.raw_get::<Option<f32>>("gainDb")?.unwrap_or_default();
            zone.tune += edit.raw_get::<Option<f64>>("tune")?.unwrap_or_default();
            if !zone.volume_db.is_finite() || !zone.tune.is_finite() {
                return Err(mlua::Error::runtime(format!(
                    "non-finite trim on zone {index}"
                )));
            }
            let mut corner = 0;
            for stop in edit.sequence_values::<Table>() {
                let stop = stop?;
                let cc: u8 = stop.raw_get("cc")?;
                let control = CrossfadeControlSpec::Cc { cc };
                if zone.crossfades.iter().any(|x| x.control == control) {
                    return Err(mlua::Error::runtime(format!(
                        "duplicate CC{cc} fade on zone {index}"
                    )));
                }
                let layer: i16 = stop.raw_get("index")?;
                let count: i16 = stop.raw_get("count")?;
                tags.remove(&stop.raw_get::<String>("tag")?);
                corner = corner * i32::from(count) + i32::from(layer - 1);
                let steps = count - 1;
                let at = |n: i16| (127 * (n - 1) + steps / 2) / steps;
                zone.crossfades.push(CrossfadeSpec {
                    control,
                    law: if stop.raw_get::<bool>("linear")? {
                        CrossfadeLawSpec::Linear
                    } else {
                        CrossfadeLawSpec::EqualPower
                    },
                    fade_in: (layer > 1).then(|| [at(layer - 1), at(layer)]),
                    fade_out: (layer < count).then(|| [at(layer), at(layer + 1)]),
                });
            }
            if required > 1 {
                let unique = coverage
                    .entry((zone.root, zone.keys, zone.velocities, tags))
                    .or_insert_with(BTreeSet::new)
                    .insert(corner);
                if !unique {
                    return Err(mlua::Error::runtime(format!(
                        "duplicate blend corner on zone {index}, tag independent takes separately"
                    )));
                }
            }
            selected.push(zone);
        }
        group.zones = selected;
        for ((root, keys, velocities, tags), cells) in coverage {
            if cells.len() != required {
                return Err(mlua::Error::runtime(format!(
                    "incomplete blend in group {:?} at root {root}, keys {keys:?}, velocities {velocities:?}, {tags:?}: {} of {required} corners",
                    group.name,
                    cells.len()
                )));
            }
        }
    }
    Ok(output)
}
