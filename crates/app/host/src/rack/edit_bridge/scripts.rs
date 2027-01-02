//! Prepare a script edit on the control thread. A changed KSP condition can
//! affect several executables, so publish the entire change or none of it.
use std::sync::Arc;

use super::{
    Part, Plan, Rack, ScriptBindings, default_script_language, empty_inert_script_plan, ir,
};
use crate::instrument::ScriptContext;
use crate::persist::Vars;

type Channel = (Arc<kontra_lua::RuntimeChannel>, String);
type Failure = (u32, String);

impl ScriptBindings {
    pub(super) fn capture(p: &Part) -> Self {
        Self {
            saved: p.script.saved(),
            active_lua: p.editor_state.active_lua.clone(),
            alternate_values: p.editor_state.alternate_values.clone(),
            #[cfg(feature = "compat")]
            faces: p.faces.clone(),
            vars: p.script.vars.clone(),
            symbols: p.script.symbols.clone(),
            statuses: p.script.statuses.clone(),
            #[cfg(feature = "compat")]
            active_ksp: p.editor_state.active_ksp.clone(),
        }
    }

    pub(super) fn install(self, p: &mut Part, reinstall: bool) {
        // Snapshot captured values before changing cell indices. The old
        // capture cannot be interpreted with a new control layout.
        p.script.loaded = self.saved;
        p.editor_state.alternate_values = self.alternate_values;
        p.editor_state.active_lua = self.active_lua;
        if reinstall {
            // Reject queued replies even during the drain at reinstall entry.
            p.script.generation = p.script.generation.wrapping_add(1);
            // Controllers go by number: the new layout keeps them.
            p.script.controllers = p.script.controllers();
            p.script.latest = None;
            p.editor_state.rebuild_script_view = true;
        }
        p.script.vars = self.vars;
        p.script.symbols = self.symbols;
        p.script.statuses = self.statuses;
        #[cfg(feature = "compat")]
        {
            p.editor_state.active_ksp = self.active_ksp;
            p.faces = self.faces;
        }
    }

    #[cfg(feature = "compat")]
    pub(super) fn with_system_modes(&self, p: &Part, mut plan: Plan) -> Plan {
        let es = &p.editor_state;
        let current = self
            .active_ksp
            .iter()
            .enumerate()
            .filter(|(i, _)| es.script_contexts.get(*i).is_none_or(|c| c.system))
            .filter_map(|(i, prog)| Some((source_index(p, i), prog.as_ref()?)))
            .max_by_key(|(index, _)| *index);
        let Some((_, prog)) = current else {
            if es.active_ksp.iter().any(Option::is_some) {
                crate::instrument::apply_system_conditions(&mut plan, es.base_pedal, &[]);
            }
            return plan;
        };
        crate::instrument::apply_system_conditions(&mut plan, es.base_pedal, &prog.conditions);
        plan
    }
}

#[cfg(feature = "compat")]
fn source_index(p: &Part, i: usize) -> usize {
    p.editor_state.script_contexts.get(i).map_or(i, |c| c.index)
}

fn status_index(next: &ScriptBindings, imported: usize, origin: usize) -> Option<usize> {
    if origin < imported {
        return Some(origin);
    }
    let slot = crate::rack::authored_slot(&next.statuses, imported, origin);
    next.statuses.iter().position(|s| s.slot == slot)
}

fn missing_slot() -> Failure {
    (
        1,
        "Script and capture slots disagree. Reload the instrument.".into(),
    )
}

fn prepare(
    p: &mut Part,
    idx: usize,
    rate: u32,
    restore: Option<&[Vec<String>]>,
) -> Result<(Plan, Option<Channel>, ScriptBindings), Failure> {
    let mut plan = p
        .plan
        .as_deref()
        .ok_or_else(|| (1, "No instrument loaded".into()))?
        .clone();
    let mut next = ScriptBindings::capture(p);
    let es = &mut p.editor_state;
    let lang = es
        .script_languages
        .get(idx)
        .map_or(default_script_language(), String::as_str);
    let lua = lang.eq_ignore_ascii_case("luau") || lang.eq_ignore_ascii_case("lua");
    let dialect = if lua {
        ir::Dialect::Lua
    } else {
        ir::Dialect::Ksp
    };
    let source = es.script_sources.get(idx).map_or("", String::as_str);
    let old_channel = plan.scripts.get(idx).and_then(|s| s.midi_channel);
    let origin = es.script_contexts.get(idx).map_or(idx, |c| c.index);
    let scratch = ScriptContext::empty(origin, dialect, old_channel);
    let context = es
        .script_contexts
        .get(idx)
        .filter(|c| c.dialect == dialect)
        .unwrap_or(&scratch);
    let imported = es.script_contexts.len();
    let status = if let Some(at) = status_index(&next, imported, origin) {
        at
    } else {
        let slot = crate::rack::authored_slot(&next.statuses, imported, origin);
        next.statuses.push(crate::ScriptSlotStatus {
            slot,
            name: format!("Slot {}", slot + 1),
            dialect: lang.into(),
            compiled: false,
            error: None,
            has_ui: false,
        });
        next.statuses.len() - 1
    };
    // Each language has a different serialization. Keep the inactive side
    // available for switching back without interpreting its entries here.
    if next
        .statuses
        .get(status)
        .is_some_and(|s| (s.dialect == "KSP") == lua)
        && let Some(values) = next.saved.get_mut(origin)
    {
        std::mem::swap(values, next.alternate_values.entry(origin).or_default());
    }
    // A project's rows describe the final programs. Intermediate dialect
    // changes may have swapped these values into the inactive bank.
    if let Some(row) = restore.and_then(|rows| rows.get(origin)) {
        next.saved
            .resize_with(next.saved.len().max(origin + 1), Vec::new);
        next.saved
            .get_mut(origin)
            .ok_or_else(missing_slot)?
            .clone_from(row);
    }
    let values = next.saved.get(origin).map_or(&[][..], Vec::as_slice);
    while plan.scripts.len() <= idx {
        plan.scripts.push(empty_inert_script_plan());
    }
    while next.vars.len() <= idx {
        let i = next.vars.len();
        next.vars.push(Vars {
            script: es.script_contexts.get(i).map_or(i, |c| c.index),
            ..Vars::default()
        });
        next.symbols.push(Box::default());
    }
    #[cfg(feature = "compat")]
    next.faces.resize(plan.scripts.len(), None);
    next.active_lua.resize(plan.scripts.len(), None);
    *next.active_lua.get_mut(idx).ok_or_else(missing_slot)? = lua.then(|| crate::edit::ActiveLua {
        source: source.into(),
        inputs: values.into(),
    });
    let mut channel = None;
    if lua {
        let prepared = context.lua(source, values, rate).map_err(|e| (1, e))?;
        #[cfg(feature = "compat")]
        if let Some(face) = next.faces.get_mut(idx) {
            *face = None;
        }
        *next.vars.get_mut(idx).ok_or_else(missing_slot)? = Vars::lua(origin, &prepared.ui);
        *next.symbols.get_mut(idx).ok_or_else(missing_slot)? = Box::default();
        *plan.scripts.get_mut(idx).ok_or_else(missing_slot)? = prepared.plan;
        channel = Some((prepared.channel, prepared.dir));
        if let Some(status) = next.statuses.get_mut(status) {
            status.has_ui = !prepared.ui.widgets.is_empty()
                || prepared.ui.performance
                || prepared.ui.background.is_some()
                || prepared.ui.colour.is_some();
        }
    }
    #[cfg(not(feature = "compat"))]
    if !lua {
        return Err((1, "KSP scripts require the `compat` feature".into()));
    }
    #[cfg(feature = "compat")]
    if !lua || next.active_ksp.get(idx).is_some_and(Option::is_some) {
        use crate::instrument::ActiveKsp;
        // Iterate in source order even when a formerly broken script lives
        // after the dense VM slots in the editor.
        let system_scope = es
            .script_contexts
            .iter()
            .filter(|c| c.dialect == ir::Dialect::Ksp && c.system)
            .max_by_key(|c| c.index)
            .map_or(usize::MAX, |c| c.scope);
        let scope_of = |i: usize| {
            es.script_contexts
                .get(i)
                .filter(|c| c.dialect == ir::Dialect::Ksp)
                .map_or(system_scope, |c| c.scope)
        };
        let scope = scope_of(idx);
        let mut order: Vec<_> = (0..plan.scripts.len())
            .filter(|&i| scope_of(i) == scope)
            .collect();
        order.sort_by_key(|&i| es.script_contexts.get(i).map_or(i, |c| c.index));
        next.active_ksp.resize(plan.scripts.len(), None);
        let mut inherited: Arc<[String]> = Arc::default();
        let mut changed = false;
        for i in order {
            let origin = es.script_contexts.get(i).map_or(i, |c| c.index);
            let row = status_index(&next, imported, origin);
            let current = next.active_ksp.get_mut(i).ok_or_else(missing_slot)?;
            let prev = current.take();
            let old_out = prev
                .as_ref()
                .map_or_else(|| inherited.clone(), |k| k.conditions.clone());
            if i == idx && lua {
                changed = old_out != inherited;
                continue;
            }
            let text: Arc<str> = if i == idx {
                crate::instrument::script_source_fixup(source)
                    .as_ref()
                    .into()
            } else if let Some(active) = prev {
                if !changed {
                    inherited = old_out;
                    *current = Some(active);
                    continue;
                }
                active.source
            } else {
                continue;
            };
            let script = plan.scripts.get_mut(i).ok_or_else(missing_slot)?;
            let scratch = ScriptContext::empty(i, ir::Dialect::Ksp, script.midi_channel);
            let ctx = es
                .script_contexts
                .get(i)
                .filter(|c| c.dialect == ir::Dialect::Ksp)
                .unwrap_or(&scratch);
            let vars = next.vars.get_mut(i).ok_or_else(missing_slot)?;
            let index = vars.script;
            let values = next.saved.get(index).map_or(&[][..], Vec::as_slice);
            let (compiled, planned) = ctx.ksp(&text, values, &inherited).map_err(|e| {
                let line = super::line_of_offset(&text, e.span.start as usize);
                if i == idx {
                    (line, e.message)
                } else {
                    (
                        1,
                        format!(
                            "Dependent slot {} (editor {}), line {line}: {}",
                            row.and_then(|r| next.statuses.get(r)).map_or(i, |s| s.slot) + 1,
                            i + 1,
                            e.message
                        ),
                    )
                }
            })?;
            inherited = Arc::from(compiled.conditions.as_slice());
            changed = old_out != inherited;
            *current = Some(ActiveKsp {
                source: text,
                conditions: inherited.clone(),
            });
            *vars = Vars::of(index, &compiled);
            *next.symbols.get_mut(i).ok_or_else(missing_slot)? =
                compiled.symbols.clone().into_boxed_slice();
            *script = planned;
            let face = ctx.face(&compiled);
            let previous = next.faces.get_mut(i).ok_or_else(missing_slot)?;
            if let Some(status) = row.and_then(|r| next.statuses.get_mut(r)) {
                status.has_ui =
                    !compiled.controls.is_empty() || face.has_native() || face.has_view();
            }
            *previous = Some(face);
        }
        // Repaired slots can be non-contiguous. Preserve the engine indices
        // while hiding declarations belonging to other player scopes.
        let container = es
            .script_contexts
            .iter()
            .find(|c| c.dialect == ir::Dialect::Ksp && c.scope == scope)
            .and_then(|c| c.container.as_deref());
        let mut pages: Vec<_> = next
            .faces
            .iter_mut()
            .enumerate()
            .map(|(i, face)| {
                if scope_of(i) == scope {
                    face.take()
                } else {
                    None
                }
            })
            .collect();
        crate::ui::Face::bind_native_pages(&mut pages, 0, container);
        for (face, page) in next.faces.iter_mut().zip(pages) {
            if page.is_some() {
                *face = page;
            }
        }
    }
    if let Some(status) = next.statuses.get_mut(status) {
        status.dialect = if lua { "Luau" } else { "KSP" }.to_owned();
        status.compiled = true;
        status.error = None;
    }
    Ok((plan, channel, next))
}

impl Rack {
    /// Rebuilding a Lua VM replays its immutable inputs, including onLoad's
    /// arbitrary table. Rebind only changed inputs, never run a sibling draft.
    pub(super) fn refresh_lua_inputs(&mut self, part: usize, plan: &mut Arc<Plan>) {
        let (Some(Some(p)), Some(rt), Some(flags)) = (
            self.parts.get_mut(part),
            self.lua_runtime.get_mut(part),
            self.channels.lua_midi_flags.get(part),
        ) else {
            return;
        };
        let es = &mut p.editor_state;
        for (i, (active, vars)) in es.active_lua.iter_mut().zip(&mut p.script.vars).enumerate() {
            let (Some(active), Some(values), Some(script)) = (
                active,
                p.script.loaded.get(vars.script),
                plan.scripts.get(i),
            ) else {
                continue;
            };
            if active.inputs.as_ref() == values || !script.is_foreign() {
                continue;
            }
            let scratch = ScriptContext::empty(vars.script, ir::Dialect::Lua, script.midi_channel);
            let context = es
                .script_contexts
                .get(i)
                .filter(|c| c.dialect == ir::Dialect::Lua)
                .unwrap_or(&scratch);
            let prepared = match context.lua(&active.source, values, self.rate) {
                Ok(prepared) => prepared,
                Err(error) => {
                    p.diagnostics.push(ir::Diagnostic {
                        impact: ir::Impact::Audible,
                        feature: "Lua state".into(),
                        detail: format!("Slot {} could not restore its saved state. Using previous inputs. {error}", i+1),
                    });
                    continue;
                }
            };
            rt.update_slot_channel(
                plan,
                i,
                Some((prepared.channel, prepared.dir)),
                Arc::clone(flags),
            );
            if let Some(script) = Arc::make_mut(plan).scripts.get_mut(i) {
                *script = prepared.plan;
            }
            *vars = Vars::lua(vars.script, &prepared.ui);
            active.inputs = values.as_slice().into();
            es.rebuild_script_view = true;
        }
        p.rebind_knob_mods(plan);
    }

    pub(super) fn recompile_script_slot(
        &mut self,
        part: usize,
        generation: u64,
        slot: u8,
        restore: Option<&[Vec<String>]>,
    ) {
        let idx = usize::from(slot);
        self.drain_captures();
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return;
        };
        let result = prepare(p, idx, self.rate, restore);
        let es = &mut p.editor_state;
        if es.script_diagnostics.len() <= idx {
            es.script_diagnostics.resize_with(idx + 1, Vec::new);
        }
        es.revision = es.revision.wrapping_add(1);
        let Some(diagnostics) = es.script_diagnostics.get_mut(idx) else {
            return;
        };
        match result {
            Ok((plan, runtime, bindings)) => {
                diagnostics.clear();
                self.publish_script(part, generation, slot, plan, runtime, bindings);
            }
            Err(diag) => {
                *diagnostics = vec![diag];
                // A project may end in a rejected draft. Its saved row still
                // belongs to the last successful executable, not the draft.
                let Some(origin) = p.script.vars.get(idx).map(|v| v.script) else {
                    return;
                };
                let Some(row) = restore.and_then(|rows| rows.get(origin)) else {
                    return;
                };
                let Some(plan) = p.plan.clone() else { return };
                let mut live = ScriptBindings::capture(p);
                if let Some(values) = live.saved.get_mut(origin)
                    && values != row
                {
                    values.clone_from(row);
                    live.install(p, true);
                    self.reinstall_part_plan(part, plan);
                }
            }
        }
    }
}

impl Part {
    pub(super) fn rebind_knob_mods(&mut self, plan: &mut Arc<Plan>) {
        // An edit, undo or saved-state reload may change control order.
        // Resolve against the final machines before the engine caches targets.
        let routes = crate::instrument::bind_knob_mods(
            &self.editor_state.script_contexts,
            &self.script.statuses,
            &plan.scripts,
            &mut self.diagnostics,
        );
        if routes != plan.knob_mods {
            Arc::make_mut(plan).knob_mods = routes;
        }
    }

    /// Regenerate the widget tree against the replacement VM. Old control IDs
    /// cannot be sent to the new slot, even when both pages have the same size.
    pub(super) fn refresh_script_view(&mut self, engine: &kontra_engine::Engine) {
        use crate::view::View;
        if !std::mem::take(&mut self.editor_state.rebuild_script_view) {
            return;
        }
        let previous = self.view.as_ref();
        if let Some(view) = previous.filter(|v| v.is_direct()) {
            self.editor_state.direct_fallback = Some(Box::new(view.tree().clone()));
        }
        let near = self.source.as_deref().or(self.path.as_deref());
        // View resolves Luau pages directly from the initialized VM.
        let pages = vec![None; engine.plan().scripts.len()];
        #[cfg(feature = "compat")]
        let (next, diagnostics) = View::of_with_diagnostics_preferring(
            &self.faces,
            &pages,
            engine,
            near,
            self.preferred_container.as_deref(),
        );
        #[cfg(not(feature = "compat"))]
        let (next, diagnostics) = View::of_with_diagnostics(&pages, engine, near);
        self.diagnostics.extend(diagnostics);
        let mut next = next.or_else(|| {
            self.editor_state
                .direct_fallback
                .as_deref()
                .cloned()
                .map(View::direct)
        });
        if let Some(view) = next.as_mut()
            && let Some(old) = previous
        {
            let _ = view.set_perf_slot(old.active_perf_slot());
            view.revision = old.revision.wrapping_add(1);
        }
        #[cfg(feature = "compat")]
        {
            let waves = &mut self.editor_state.detached_waves;
            if let Some(old) = self.view.as_mut() {
                *waves = std::mem::take(&mut old.waves);
            }
            next = next.map(|v| v.with_waves(std::mem::take(waves)));
        }
        if let Some(summary) = &mut self.script.load_summary {
            summary.perfview_slots = next
                .as_ref()
                .map_or_else(Vec::new, |v| v.perf_slots().to_vec());
        }
        self.view = next;
    }
}
