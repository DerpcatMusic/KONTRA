//! Kontakt 8 `native_ui`: its modules rewritten to Luau ([`transform`]), run
//! in a sandboxed state with the same limits as a UVI script's, and rendered
//! to a tree of primitive [`Node`]s for the host to lay out. Runs on the
//! control thread, never the audio thread.

pub mod transform;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use kontra_ui_model::{Paint, Rgba, Seg};
use mlua::{Function, Lua, Table, Value};

const PRELUDE: &str = include_str!("nui/prelude.lua");

/// Why a page shows nothing: the module, its line when known, the reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub module: String,
    pub line: Option<u32>,
    pub message: String,
}

impl Diagnostic {
    fn lua(module: &str, e: mlua::Error) -> Self {
        Self {
            module: module.to_owned(),
            line: None,
            message: e.to_string(),
        }
    }
}

/// A primitive the page draws, with its properties, its modifiers in order
/// (`frame`, `padding`, ...) and its children.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub kind: String,
    pub props: Vec<(String, Prop)>,
    pub mods: Vec<(String, Vec<Prop>)>,
    pub children: Vec<Node>,
    /// The path of the component instance this is the root of: where
    /// [`Page::update`] puts that instance back when it renders again.
    pub instance: Option<String>,
    /// The parameters that instance read, by id.
    pub reads: Vec<String>,
}

impl Node {
    /// Property `name`.
    #[must_use]
    pub fn prop(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }
}

/// A property or modifier argument.
#[derive(Clone, Debug, PartialEq)]
pub enum Prop {
    Number(f64),
    Text(String),
    Bool(bool),
    /// 0..255 channels, alpha 0..1.
    Color([f64; 4]),
    Node(Box<Node>),
    /// Named arguments (`.frame(width = 1)`) or a plain table.
    Table(Vec<(String, Prop)>),
    /// A function the page holds (a gesture), by number for [`Page::call`].
    Callback(u32),
}

impl Prop {
    #[must_use]
    pub fn number(&self) -> Option<f64> {
        match self {
            Self::Number(n) => Some(*n),
            _ => None,
        }
    }

    /// Field `name` of a table.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&Prop> {
        match self {
            Self::Table(t) => t.iter().find(|(k, _)| k == name).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// A control the page connects to by name, as the host drives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Control {
    pub name: String,
    /// Its text (KSP `$CONTROL_PAR_TEXT`, the page's property 0).
    pub label: String,
    /// Its value as shown (`$CONTROL_PAR_LABEL`, the page's property 14).
    pub value_text: String,
    pub min: f64,
    pub max: f64,
    /// Explicit KSP `$CONTROL_PAR_DEFAULT_VALUE` (the page's property 16), if set.
    pub default: Option<f64>,
    /// Whether the page reads and writes it 0..1 across `min..max` (a knob
    /// or a slider, with an index or without), not raw (a value edit, a
    /// table, a menu, a button).
    pub normalized: bool,
    /// A menu's entries: text and value.
    pub entries: Vec<(String, f64)>,
    /// A text control's text: what the page's parameter reads as its value.
    pub text: Option<String>,
    /// A `ui_table`'s integer cells (0-based), read via `Parameter:value(index)`.
    pub table: Option<Vec<f64>>,
}

/// Phase of a native_ui Lua `on_drag_gesture` interaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragPhase {
    Start,
    Update,
    Complete,
}

/// Modifier keys held during a gesture event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
}

/// Pointer/gesture event delivered to a NUI Lua callback (`on_tap_gesture`, `on_drag_gesture`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Event {
    pub position: [f64; 2],
    pub start_position: [f64; 2],
    pub delta: [f64; 2],
    pub frame: [f64; 2],
    pub modifiers: Modifiers,
}

/// One parameter write emitted by a NUI callback (`Parameter:set_value(v, index)`).
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub id: String,
    /// 0-based table cell index for `ui_table` writes (`None` for scalar controls).
    pub index: Option<u32>,
    pub value: f64,
}

/// Minimum live meter delta required to re-render a `native_ui` page.
/// Values below this floor snap to `0.0` so decaying silence stops waking Lua.
const METER_DELTA_THRESHOLD: f64 = 5e-3;

/// A loaded page: its state, the count its interrupt stops at, its arena.
pub struct Page {
    lua: Lua,
    checkpoints: Arc<AtomicU32>,
    root: Function,
    last_controls: HashMap<String, Control>,
    last_meters: HashMap<String, f64>,
    reported_warnings: usize,
    // Declared last: dropped after the state.
    _arena: crate::alloc::Claim,
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("nui::Page")
    }
}

/// Loads the page `entry` (`"main"`) from `modules`: each `.nui` path under
/// the library's `native_ui` folder, and its source.
///
/// # Errors
/// The first module the rewrite does not cover, or the entry's load error.
pub fn load(modules: &[(String, String)], entry: &str) -> Result<Page, Diagnostic> {
    let mut sources = HashMap::new();
    for (path, src) in modules {
        let normalized = path.replace('\\', "/");
        let name = strip_module_ext(&normalized).to_owned();
        let lua = transform::transform(src).map_err(|e| Diagnostic {
            module: path.clone(),
            line: Some(e.line),
            message: e.message,
        })?;
        sources.insert(name, lua);
    }
    let arena = crate::alloc::Claim::arena();
    let load = arena.load();
    let (lua, checkpoints, limit) =
        crate::sandbox().map_err(|e| Diagnostic::lua("native_ui", e))?;
    // `PRELUDE` wraps `math.ceil` / `math.floor` to drop `-0.0` (Kontakt
    // integer rounding); disable their compile-time builtin folding so
    // `-O2` always calls the wrappers.
    lua.set_compiler(
        mlua::chunk::Compiler::new()
            .set_optimization_level(2)
            .set_disabled_builtins(["math.ceil", "math.floor"]),
    );
    let require = (|| -> mlua::Result<Function> {
        lua.load(PRELUDE).set_name("native_ui").exec()?;
        let req = require(&lua, sources)?;
        lua.globals().set("require", req.clone())?;
        Ok(req)
    })()
    .map_err(|e| Diagnostic::lua("native_ui", e))?;
    let root = require
        .call::<Function>(entry)
        .map_err(|e| Diagnostic::lua(entry, e))?;
    limit.store(crate::CHECKPOINTS, Ordering::Relaxed);
    drop(load);
    Ok(Page {
        lua,
        checkpoints,
        root,
        last_controls: HashMap::new(),
        last_meters: HashMap::new(),
        reported_warnings: 0,
        _arena: arena,
    })
}

/// Strips a `.nui` or `.lua` module extension case-insensitively.
fn strip_module_ext(path: &str) -> &str {
    for ext in [".nui", ".lua"] {
        if let Some(stem) = path.len().checked_sub(ext.len()).and_then(|n| {
            path.get(n..)?
                .eq_ignore_ascii_case(ext)
                .then(|| path.get(..n))
                .flatten()
        }) {
            return stem;
        }
    }
    path
}

/// `require` over the page's modules: `a.b` is `a/b.nui`, else
/// `a/b/init.nui`; `native_ui`, `native_ui_util` and `kontakt` are built in.
/// Module lookup matches exact case first and falls back to ASCII case-folding
/// (matching Kontakt's case-insensitive `.nkr` virtual filesystem, where e.g.
/// `cat-commons/init.nui` requires `cat-commons.Browser` for `browser.nui`).
fn require(lua: &Lua, sources: HashMap<String, String>) -> mlua::Result<Function> {
    let loaded = lua.create_table()?;
    let builtins: Table = lua.globals().get("__builtins")?;
    let folded: HashMap<String, String> = sources
        .keys()
        .map(|k| (k.to_ascii_lowercase(), k.clone()))
        .collect();
    lua.create_function(move |lua, name: String| {
        if let Ok(v) = builtins.get::<Value>(name.as_str())
            && !v.is_nil()
        {
            return Ok(v);
        }
        let path = name.replace('.', "/");
        let init = format!("{path}/init");
        let (key, text) = [&path, &init]
            .into_iter()
            .find_map(|k| sources.get(k.as_str()).map(|t| (k.clone(), t)))
            .or_else(|| {
                [path.to_ascii_lowercase(), init.to_ascii_lowercase()]
                    .into_iter()
                    .find_map(|low| {
                        let canonical = folded.get(&low)?;
                        sources.get(canonical).map(|t| (canonical.clone(), t))
                    })
            })
            .ok_or_else(|| mlua::Error::runtime(format!("module {name} not found")))?;
        if let Ok(v) = loaded.get::<Value>(key.as_str())
            && !v.is_nil()
        {
            return Ok(v);
        }
        let value: Value = lua.load(text.as_str()).set_name(&key).call(())?;
        let value = if value.is_nil() {
            Value::Boolean(true)
        } else {
            value
        };
        loaded.set(key, value.clone())?;
        Ok(value)
    })
}

impl Page {
    fn run_lua<T>(
        &self,
        reset: bool,
        f: impl FnOnce(&Lua) -> mlua::Result<T>,
    ) -> Result<T, Diagnostic> {
        if reset {
            self.checkpoints.store(0, Ordering::Relaxed);
        }
        f(&self.lua).map_err(|e| Diagnostic::lua("native_ui", e))
    }

    fn write_controls<'a>(
        lua: &Lua,
        controls: impl IntoIterator<Item = &'a Control>,
    ) -> mlua::Result<()> {
        let globals = lua.globals();
        let all: Table = globals.get("__controls")?;
        let tables: Table = globals.get("__tables")?;
        for c in controls {
            let t = lua.create_table()?;
            t.set("label", c.label.as_str())?;
            t.set("value_text", c.value_text.as_str())?;
            t.set("min", c.min)?;
            t.set("max", c.max)?;
            t.set("default", c.default)?;
            t.set("normalized", c.normalized)?;
            t.set("text", c.text.as_deref())?;
            let entries = lua.create_table()?;
            for (n, (text, value)) in (1..).zip(&c.entries) {
                let e = lua.create_table()?;
                e.set("text", text.as_str())?;
                e.set("value", *value)?;
                e.set("shown", true)?;
                entries.set(n, e)?;
            }
            t.set("entries", entries)?;
            all.set(c.name.as_str(), t)?;
            if let Some(cells) = &c.table {
                let arr = lua.create_table_with_capacity(cells.len(), 0)?;
                for (n, &value) in (1..).zip(cells) {
                    arr.set(n, value)?;
                }
                tables.set(c.name.as_str(), arr)?;
            }
        }
        Ok(())
    }

    /// The controls the page's parameters read their properties from, over
    /// those it had.
    ///
    /// # Errors
    /// Only when the state is out of memory.
    pub fn set_controls(&mut self, controls: &[Control]) -> Result<(), Diagnostic> {
        self.run_lua(false, |lua| Self::write_controls(lua, controls))?;
        for c in controls {
            self.last_controls.insert(c.name.clone(), c.clone());
        }
        Ok(())
    }

    /// The tree as it stands, with `params` (control name and value) read
    /// by the page's parameters.
    ///
    /// # Errors
    /// The page's runtime error, as Luau reports it.
    pub fn render(&mut self, params: &[(String, f64)]) -> Result<Option<Node>, Diagnostic> {
        self.last_meters.clear();
        let root = self.root.clone();
        self.run_lua(true, |lua| {
            let globals = lua.globals();
            let table: Table = globals.get("__params")?;
            for (name, value) in params {
                table.set(name.as_str(), *value)?;
            }
            let render: Function = globals.get("__render")?;
            let tree: Value = render.call(root)?;
            Ok(node(&tree))
        })
    }

    /// Whether a state changed since the page last rendered: an
    /// [`Page::update`] has instances to render again.
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.lua.globals().get("__dirty").unwrap_or(false)
    }

    /// Non-fatal warnings recorded by the `native_ui` runtime (for example,
    /// unknown `native_ui.*` or `native_ui_util.*` fallbacks).
    #[must_use]
    pub fn warnings(&self) -> Vec<Diagnostic> {
        let Ok(table) = self.lua.globals().get::<Table>("__warnings") else {
            return Vec::new();
        };
        table
            .sequence_values::<String>()
            .flatten()
            .map(|message| Diagnostic {
                module: "native_ui".to_owned(),
                line: None,
                message,
            })
            .collect()
    }

    /// Transfer each newly encountered fallback once, including ones that first
    /// appear on a later gesture. Leave the page's own warning list intact.
    pub fn take_new_warnings(&mut self) -> Vec<Diagnostic> {
        let Ok(table) = self.lua.globals().get::<Table>("__warnings") else {
            return Vec::new();
        };
        let count = table.raw_len();
        if count <= self.reported_warnings {
            return Vec::new();
        }
        let items = self
            .warnings()
            .into_iter()
            .skip(self.reported_warnings)
            .collect();
        self.reported_warnings = count;
        items
    }

    /// Runs the page's callback `n` (a gesture's) with `event`; returns every
    /// parameter write emitted by `Parameter:set_value(v, index)`.
    ///
    /// # Errors
    /// The page's runtime error, as Luau reports it.
    pub fn call_event(&mut self, n: u32, event: Event) -> Result<Vec<Write>, Diagnostic> {
        self.run_lua(true, |lua| {
            let pair = |a: &str, b: &str, [x, y]: [f64; 2]| -> mlua::Result<Table> {
                let t = lua.create_table()?;
                t.set(a, x)?;
                t.set(b, y)?;
                Ok(t)
            };
            let mods = lua.create_table()?;
            mods.set("shift", event.modifiers.shift)?;
            mods.set("control", event.modifiers.control)?;
            mods.set("ctrl", event.modifiers.control)?;
            mods.set("alt", event.modifiers.alt)?;
            mods.set("meta", event.modifiers.meta)?;
            let ev = lua.create_table()?;
            ev.set("position", pair("x", "y", event.position)?)?;
            ev.set("start_position", pair("x", "y", event.start_position)?)?;
            ev.set("delta", pair("x", "y", event.delta)?)?;
            ev.set("frame", pair("width", "height", event.frame)?)?;
            ev.set("modifiers", mods)?;
            let writes: Table = lua.globals().get::<Function>("__call")?.call((n, ev))?;
            Ok(writes
                .sequence_values::<Table>()
                .flatten()
                .filter_map(|w| {
                    let id = w.get::<String>(1).ok()?;
                    let value = w.get::<f64>(2).ok()?;
                    let index = w
                        .get::<Option<i64>>(3)
                        .ok()
                        .flatten()
                        .and_then(|i| u32::try_from(i).ok());
                    Some(Write { id, index, value })
                })
                .collect())
        })
        .inspect(|writes: &Vec<Write>| {
            for w in writes {
                if w.index.is_some() {
                    self.last_controls.remove(&w.id);
                }
            }
        })
    }

    /// Runs the page's callback `n` (a gesture's) with an event at
    /// `position` in a `frame` (width, height) large, still; what it
    /// wrote, as (parameter id, value).
    ///
    /// # Errors
    /// The page's runtime error, as Luau reports it.
    pub fn call(
        &mut self,
        n: u32,
        position: [f64; 2],
        frame: [f64; 2],
    ) -> Result<Vec<(String, f64)>, Diagnostic> {
        let writes = self.call_event(
            n,
            Event {
                position,
                start_position: position,
                delta: [0.; 2],
                frame,
                modifiers: Modifiers::default(),
            },
        )?;
        Ok(writes.into_iter().map(|w| (w.id, w.value)).collect())
    }

    /// Feeds live audio level meter values into `__meters` and re-renders only
    /// the component instances that read a meter whose level moved.
    ///
    /// # Errors
    /// The page's runtime error, as Luau reports it.
    pub fn update_meters(
        &mut self,
        meters: &[(String, f64)],
    ) -> Result<Vec<(String, Option<Node>)>, Diagnostic> {
        let mut changed_meters: Vec<(&str, f64)> = Vec::new();
        for (name, value) in meters {
            let snapped = if !value.is_finite() || value.abs() < METER_DELTA_THRESHOLD {
                0.0
            } else {
                *value
            };
            let prev = self.last_meters.get(name.as_str()).copied();
            let moved = match prev {
                None => snapped != 0.0,
                Some(p) => {
                    (p - snapped).abs() >= METER_DELTA_THRESHOLD || (snapped == 0.0 && p != 0.0)
                }
            };
            if moved {
                changed_meters.push((name.as_str(), snapped));
            }
        }
        if changed_meters.is_empty() && !self.dirty() {
            return Ok(Vec::new());
        }
        let updates = self.run_lua(false, |lua| {
            let globals = lua.globals();
            let table: Table = globals.get("__meters")?;
            let changed = lua.create_table()?;
            for &(name, value) in &changed_meters {
                table.set(name, value)?;
                changed.set(name, true)?;
            }
            if changed.is_empty() && !globals.get::<bool>("__dirty")? {
                return Ok(Vec::new());
            }
            self.checkpoints.store(0, Ordering::Relaxed);
            let out: Table = globals.get::<Function>("__update")?.call(changed)?;
            Ok(out
                .sequence_values::<Table>()
                .flatten()
                .filter_map(|r| {
                    let path = r.get::<String>("path").ok()?;
                    Some((path, node(&r.get::<Value>("tree").ok()?)))
                })
                .collect())
        })?;
        for (name, value) in changed_meters {
            self.last_meters.insert(name.to_owned(), value);
        }
        Ok(updates)
    }

    /// Paints canvas `n` (its `paint` callback) in a `frame` (width,
    /// height) large: what it drew, in its own points.
    ///
    /// # Errors
    /// The page's runtime error, as Luau reports it.
    pub fn paint(&mut self, n: u32, [w, h]: [f64; 2]) -> Result<Vec<Paint>, Diagnostic> {
        self.run_lua(true, |lua| {
            let out: Table = lua.globals().get::<Function>("__paint")?.call((n, w, h))?;
            let rgba = |t: &Table, k: &str| -> Option<Rgba> {
                let c = t.get::<Table>(k).ok()?;
                let ch =
                    |k: &str, max: f64| (c.get::<f64>(k).unwrap_or(0.) * max).clamp(0., 255.) as u8;
                Some(Rgba {
                    r: ch("r", 1.),
                    g: ch("g", 1.),
                    b: ch("b", 1.),
                    a: ch("a", 255.),
                })
            };
            Ok(out
                .sequence_values::<Table>()
                .flatten()
                .map(|t| Paint {
                    path: t
                        .get::<Table>("path")
                        .map(|p| {
                            p.sequence_values::<Table>()
                                .flatten()
                                .filter_map(seg)
                                .collect()
                        })
                        .unwrap_or_default(),
                    fill: rgba(&t, "fill"),
                    stroke: rgba(&t, "stroke").map(|c| (c, t.get::<f64>("width").unwrap_or(1.))),
                })
                .collect())
        })
    }

    /// Takes `params` (control name and value) and `controls` (their
    /// properties, which count as changed) and renders again only the
    /// component instances that read one that changed, or whose state
    /// changed: each instance's path and its new tree, outermost only.
    /// Nothing changed is nothing to do. The root's path is `""`.
    ///
    /// # Errors
    /// The page's runtime error, as Luau reports it.
    pub fn update(
        &mut self,
        params: &[(String, f64)],
        controls: &[Control],
    ) -> Result<Vec<(String, Option<Node>)>, Diagnostic> {
        let diff_controls: Vec<&Control> = controls
            .iter()
            .filter(|c| self.last_controls.get(&c.name) != Some(*c))
            .collect();
        let updates = self.run_lua(false, |lua| {
            let globals = lua.globals();
            let table: Table = globals.get("__params")?;
            let changed = lua.create_table()?;
            for (name, value) in params {
                if table.get::<Option<f64>>(name.as_str())? != Some(*value) {
                    table.set(name.as_str(), *value)?;
                    changed.set(name.as_str(), true)?;
                }
            }
            if !diff_controls.is_empty() {
                Self::write_controls(lua, diff_controls.iter().copied())?;
                for c in &diff_controls {
                    changed.set(c.name.as_str(), true)?;
                }
            }
            if changed.is_empty() && !globals.get::<bool>("__dirty")? {
                return Ok(Vec::new());
            }
            self.checkpoints.store(0, Ordering::Relaxed);
            let out: Table = globals.get::<Function>("__update")?.call(changed)?;
            Ok(out
                .sequence_values::<Table>()
                .flatten()
                .filter_map(|r| {
                    let path = r.get::<String>("path").ok()?;
                    Some((path, node(&r.get::<Value>("tree").ok()?)))
                })
                .collect())
        })?;
        for c in diff_controls {
            self.last_controls.insert(c.name.clone(), c.clone());
        }
        Ok(updates)
    }
}

/// A path step the painter recorded: its op (M, L, C or Z), then its
/// coordinates.
fn seg(s: Table) -> Option<Seg> {
    let v = |i: usize| s.get::<f64>(i + 2).unwrap_or(0.);
    Some(match s.get::<String>(1).ok()?.as_str() {
        "M" => Seg::Move([v(0), v(1)]),
        "L" => Seg::Line([v(0), v(1)]),
        "C" => Seg::Cubic([v(0), v(1), v(2), v(3), v(4), v(5)]),
        "Z" => Seg::Close,
        _ => return None,
    })
}

fn node(v: &Value) -> Option<Node> {
    let Value::Table(t) = v else { return None };
    let kind = t.get::<String>("kind").ok()?;
    let props = t
        .get::<Table>("props")
        .map(|p| fields(&p))
        .unwrap_or_default();
    let mods = t
        .get::<Table>("mods")
        .map(|m| {
            m.sequence_values::<Table>()
                .flatten()
                .filter_map(|m| {
                    let name = m.get::<String>(1).ok()?;
                    let args = m
                        .sequence_values::<Value>()
                        .flatten()
                        .skip(1)
                        .filter_map(|a| prop(&a))
                        .collect();
                    Some((name, args))
                })
                .collect()
        })
        .unwrap_or_default();
    let children = t
        .get::<Table>("children")
        .map(|c| {
            c.sequence_values::<Value>()
                .flatten()
                .filter_map(|c| node(&c))
                .collect()
        })
        .unwrap_or_default();
    Some(Node {
        kind,
        props,
        mods,
        children,
        instance: t.get::<Option<String>>("instance").ok().flatten(),
        reads: t
            .get::<Table>("reads")
            .map(|r| r.sequence_values::<String>().flatten().collect())
            .unwrap_or_default(),
    })
}

fn fields(t: &Table) -> Vec<(String, Prop)> {
    let mut out: Vec<(String, Prop)> = t
        .pairs::<Value, Value>()
        .flatten()
        .filter_map(|(k, v)| {
            let k = match k {
                Value::String(s) => s.to_str().ok()?.to_owned(),
                Value::Integer(i) => i.to_string(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            Some((k, prop(&v)?))
        })
        .collect();
    // Table order is not the source's: sorted, so renders compare.
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn prop(v: &Value) -> Option<Prop> {
    Some(match v {
        Value::Integer(i) => Prop::Number(*i as f64),
        Value::Number(n) => Prop::Number(*n),
        Value::Boolean(b) => Prop::Bool(*b),
        Value::String(s) => Prop::Text(s.to_str().ok()?.to_owned()),
        Value::Table(t) => {
            if t.get::<bool>("__color").unwrap_or(false) {
                let c = |k: &str| t.get::<f64>(k).unwrap_or(0.);
                Prop::Color([c("r"), c("g"), c("b"), c("a")])
            } else if let Ok(n) = t.get::<u32>("__callback") {
                Prop::Callback(n)
            } else if t.contains_key("kind").unwrap_or(false) {
                Prop::Node(Box::new(node(v)?))
            } else {
                Prop::Table(fields(t))
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(modules: &[(&str, &str)]) -> Page {
        let modules: Vec<(String, String)> = modules
            .iter()
            .map(|(p, s)| ((*p).to_owned(), (*s).to_owned()))
            .collect();
        load(&modules, "main").unwrap()
    }

    #[test]
    fn a_page_renders_primitives_through_components_and_contexts() {
        let mut page = page(&[
            (
                "lib/init.nui",
                r#"local ui = require "native_ui"
                local Theme = ui.create_context("light")
                return {
                    Theme = Theme,
                    Label = function(props)
                        local theme = ui.use_context(Theme)().get()
                        return @ui.Text { text = props.text .. "/" .. theme }
                        .frame(width = ui.create_computed(function() return 40 end))
                        .on_tap_gesture(function() end)
                    end,
                }"#,
            ),
            (
                "main.nui",
                r#"local ui = require "native_ui"
                local lib = require "lib"
                local kontakt = require "kontakt"
                return function()
                    local page = kontakt.connect_parameter("Header__Page")
                    local theme, set_theme = ui.create_state("dark")
                    return @ui.VStack {
                        spacing = 2
                        @lib.Label { text = "a" }
                        @{ page:value() == 1 and @ui.Spacer{} }
                        @ui.ForEach {
                            data = { "x" }
                            content = function(item, index) return @ui.Text { text = index } end
                        }
                    }
                    .context(key = lib.Theme, value = { get = theme, set = set_theme })
                end"#,
            ),
        ]);
        let tree = page
            .render(&[("Header__Page".into(), 1.)])
            .unwrap()
            .unwrap();
        assert_eq!(tree.kind, "VStack");
        assert_eq!(tree.prop("spacing"), Some(&Prop::Number(2.)));
        let label = &tree.children[0];
        assert_eq!(label.prop("text"), Some(&Prop::Text("a/dark".into())));
        assert_eq!(label.mods[0].0, "frame");
        // A computed named argument is read; a gesture's stays a callback.
        assert_eq!(label.mods[0].1[0].field("width"), Some(&Prop::Number(40.)));
        assert!(matches!(label.mods[1].1[0], Prop::Callback(_)));
        assert_eq!(tree.children[1].kind, "Spacer");
        // A ForEach's index getter is read, not numbered as a callback.
        let each = &tree.children[2];
        assert_eq!(each.children[0].prop("text"), Some(&Prop::Number(1.)));
        // The parameter moved: the spacer goes.
        let tree = page
            .render(&[("Header__Page".into(), 0.)])
            .unwrap()
            .unwrap();
        assert_eq!(tree.children.len(), 2);
        // The binding's setter was passed, never called: the state holds.
        let text = tree.children[0].prop("text");
        assert_eq!(text, Some(&Prop::Text("a/dark".into())));
    }

    /// A knob reads 0..1 across its range with an index or without (a
    /// stepper passes `idx or 0`); a value edit reads raw. Writes reach
    /// the host raw.
    #[test]
    fn a_knob_reads_0_to_1_by_index_too_and_a_value_edit_raw() {
        let mut page = page(&[(
            "main.nui",
            r#"local ui = require "native_ui"
            local kontakt = require "kontakt"
            return function()
                local pb = kontakt.connect_parameter("PB")
                return @ui.VStack {
                    @ui.Text { text = pb:value() }
                    @ui.Text { text = pb:value(0) }
                    @ui.Text { text = kontakt.connect_parameter("Bend"):value(0) }
                }
                .on_tap_gesture(
                    start = function() pb:set_value(0.5) end,
                    complete = function() pb:set_value(0, 0) end)
            end"#,
        )]);
        let pb = Control {
            name: "PB".into(),
            label: String::new(),
            value_text: String::new(),
            min: -100.,
            max: 100.,
            default: Some(0.),
            normalized: true,
            entries: Vec::new(),
            text: None,
            table: None,
        };
        let bend = Control {
            name: "Bend".into(),
            normalized: false,
            ..pb.clone()
        };
        page.set_controls(&[pb, bend]).unwrap();
        let values = [("PB".into(), 100.), ("Bend".into(), 100.)];
        let tree = page.render(&values).unwrap().unwrap();
        let text = |i: usize| tree.children[i].prop("text").cloned();
        assert_eq!(text(0), Some(Prop::Number(1.)));
        assert_eq!(text(1), Some(Prop::Number(1.)));
        assert_eq!(text(2), Some(Prop::Number(100.)));
        let callback = |k: &str| match tree.mods[0].1[0].field(k) {
            Some(Prop::Callback(n)) => *n,
            _ => 0,
        };
        let (start, complete) = (callback("start"), callback("complete"));
        let writes = page.call(start, [0.; 2], [1.; 2]).unwrap();
        assert_eq!(writes, [("PB".to_owned(), 0.)]);
        let writes = page.call(complete, [0.; 2], [1.; 2]).unwrap();
        assert_eq!(writes, [("PB".to_owned(), -100.)], "0 is its minimum");
    }

    #[test]
    fn a_module_the_rewrite_does_not_cover_is_named_with_its_line() {
        let modules = vec![("main.nui".to_owned(), "return 1\nreturn @ 3".to_owned())];
        let err = load(&modules, "main").unwrap_err();
        assert_eq!((err.module.as_str(), err.line), ("main.nui", Some(2)));
    }

    /// A text edit reads as its text, as a macro's name field does.
    #[test]
    fn a_text_control_reads_as_its_text() {
        let mut page = page(&[(
            "main.nui",
            r#"local ui = require "native_ui"
            local kontakt = require "kontakt"
            return function()
                return @ui.Text { text = kontakt.connect_parameter("Name"):value() }
            end"#,
        )]);
        let name = Control {
            name: "Name".into(),
            text: Some("Cutoff".into()),
            ..Control::default()
        };
        page.set_controls(std::slice::from_ref(&name)).unwrap();
        let tree = page.render(&[("Name".into(), 0.)]).unwrap().unwrap();
        assert_eq!(tree.prop("text"), Some(&Prop::Text("Cutoff".into())));
    }

    /// A menu reads and writes the index of its entry, not its value:
    /// Conflux's FX menus hold None as -1, and their pages hide an empty
    /// slot's knobs on index 0 and pick an effect by index.
    #[test]
    fn a_menu_reads_and_writes_its_entry_index() {
        let mut page = page(&[(
            "main.nui",
            r#"local ui = require "native_ui"
            local kontakt = require "kontakt"
            return function()
                local fx = kontakt.connect_parameter("Fx")
                return @ui.Text { text = fx:value() }
                .on_tap_gesture(complete = function() fx:set_value(2) end)
            end"#,
        )]);
        let entry = |t: &str, v: f64| (t.to_owned(), v);
        let fx = Control {
            name: "Fx".into(),
            entries: vec![entry("None", -1.), entry("Comp", 0.), entry("Digitize", 1.)],
            ..Control::default()
        };
        page.set_controls(std::slice::from_ref(&fx)).unwrap();
        let tree = page.render(&[("Fx".into(), -1.)]).unwrap().unwrap();
        assert_eq!(tree.prop("text"), Some(&Prop::Number(0.)));
        let Some(Prop::Callback(n)) = tree.mods[0].1[0].field("complete") else {
            panic!("no tap callback");
        };
        let writes = page.call(*n, [0.; 2], [1.; 2]).unwrap();
        assert_eq!(
            writes,
            [("Fx".to_owned(), 1.)],
            "entry 2 is Digitize, value 1"
        );
    }

    /// A canvas paints in the frame it is given: a path filled and
    /// stroked, a dashed line as its dashes. What its painter reads renders
    /// its instance again.
    #[test]
    fn a_canvas_paints_its_frame_and_renders_again_on_what_it_read() {
        let mut page = page(&[(
            "main.nui",
            r#"local ui = require "native_ui"
            local kontakt = require "kontakt"
            return function()
                local pb = kontakt.connect_parameter("PB")
                return @ui.Canvas { paint = function(p, frame)
                    p.stroke_style = ui.Color.white
                    p.fill_style = ui.no_style
                    p:move_to(0, frame.height * pb:value())
                    p:cubic_to(1, 2, 3, 4, frame.width, 0)
                    p:draw_path()
                    p.dash_pattern = {4, 6}
                    p:draw_line(0, 0, 20, 0)
                end }
            end"#,
        )]);
        let pb = Control {
            name: "PB".into(),
            ..Control::default()
        };
        page.set_controls(std::slice::from_ref(&pb)).unwrap();
        let tree = page.render(&[("PB".into(), 0.5)]).unwrap().unwrap();
        let Some(Prop::Callback(n)) = tree.prop("paint") else {
            panic!("no paint callback");
        };
        let paints = page.paint(*n, [40., 10.]).unwrap();
        let white = Rgba {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        };
        let curve = Paint {
            path: vec![Seg::Move([0., 5.]), Seg::Cubic([1., 2., 3., 4., 40., 0.])],
            fill: None,
            stroke: Some((white, 1.)),
        };
        let dashes = [[0., 4.], [10., 14.]]
            .iter()
            .flat_map(|&[a, b]| [Seg::Move([a, 0.]), Seg::Line([b, 0.])])
            .collect();
        assert_eq!(
            paints,
            [
                curve,
                Paint {
                    path: dashes,
                    fill: None,
                    stroke: Some((white, 1.))
                }
            ]
        );
        let again = page.update(&[("PB".into(), 1.)], &[]).unwrap();
        assert_eq!(again.len(), 1, "the painter read PB");
    }

    /// Rounding gives 0, not -0: Kontakt's `math.ceil` returns integers.
    #[test]
    fn rounding_to_zero_reads_0_not_minus_0() {
        let mut page = page(&[(
            "main.nui",
            r#"local ui = require "native_ui"
            return function()
                return @ui.Text { text = tostring(math.ceil(-0.5)) .. tostring(math.floor(-0)) }
            end"#,
        )]);
        let tree = page.render(&[]).unwrap().unwrap();
        assert_eq!(tree.prop("text"), Some(&Prop::Text("00".into())));
    }

    #[test]
    fn require_resolves_module_names_case_insensitively() {
        let mut page = page(&[
            (
                "cat-commons/browser.nui",
                "local state = { count = 0 }; state.count = state.count + 1; return state",
            ),
            (
                "cat-commons/init.nui",
                "local a = require('cat-commons.Browser'); local b = require('cat-commons.browser'); assert(a == b and a.count == 1); return a",
            ),
            (
                "project_components/init.lua",
                "local ui = require 'native_ui'; local c = ui.Color.gray:opacity(0.5); assert(c.a == 0.5); return { ok = true }",
            ),
            (
                "main.nui",
                r#"local ui = require "native_ui"
                local commons = require "cat-commons"
                local proj = require "project_components"
                return function()
                    return @ui.Text { text = tostring(commons.count) .. tostring(proj.ok) }
                end"#,
            ),
        ]);
        let tree = page.render(&[]).unwrap().unwrap();
        assert_eq!(tree.prop("text"), Some(&Prop::Text("1true".into())));
    }

    #[test]
    fn computed_memoizes_and_child_subtrees_survive_parent_meter_ticks() {
        let mut page = page(&[(
            "main.nui",
            r#"local ui = require "native_ui"
            local kontakt = require "kontakt"
            local meter = kontakt.connect_level_meter("main_meter")
            local cutoff = kontakt.connect_parameter("cutoff")
            local bg_runs = 0
            local cutoff_runs = 0
            local edit_page_runs = 0

            local function EditPage(props)
                edit_page_runs = edit_page_runs + 1
                local randomized_bg = ui.create_computed(function()
                    bg_runs = bg_runs + 1
                    return "bg_" .. tostring(bg_runs) .. ".webp"
                end)
                return @ui.Text {
                    text = randomized_bg() .. ":" .. tostring(edit_page_runs) .. ":" .. tostring(props.tab),
                    bg = randomized_bg,
                }
            end

            return function()
                local level = meter.level_value()
                local computed_bg = ui.create_computed(function()
                    return "root_bg_" .. tostring(bg_runs)
                end)
                local derived_cutoff = ui.create_computed(function()
                    cutoff_runs = cutoff_runs + 1
                    return math.floor(cutoff:value() * 100 + 0.5)
                end)
                return @ui.VStack {
                    @ui.Text { text = tostring(math.floor(level * 100 + 0.5)) .. ":" .. computed_bg() .. ":" .. tostring(derived_cutoff()) .. ":" .. tostring(cutoff_runs) },
                    @EditPage { tab = 1 },
                }
            end"#,
        )]);
        let cutoff_ctrl = Control {
            name: "cutoff".into(),
            min: 0.0,
            max: 1.0,
            normalized: true,
            ..Control::default()
        };
        page.set_controls(std::slice::from_ref(&cutoff_ctrl))
            .unwrap();
        let tree = page.render(&[("cutoff".into(), 0.25)]).unwrap().unwrap();
        assert_eq!(
            tree.children[0].prop("text"),
            Some(&Prop::Text("0:root_bg_0:25:1".into()))
        );
        assert_eq!(
            tree.children[1].prop("text"),
            Some(&Prop::Text("bg_1.webp:1:1".into()))
        );

        // Sub-threshold meter noise (< 5e-3) must not wake Lua at all.
        let noise = page.update_meters(&[("main_meter".into(), 0.002)]).unwrap();
        assert!(
            noise.is_empty(),
            "sub-threshold meter noise must be skipped"
        );

        // Large meter ticks re-render the root (which reads `main_meter`), but:
        // - `derived_cutoff` (reads only `cutoff`) must NOT recompute (`cutoff_runs` stays 1)
        // - `@EditPage{ tab = 1 }` must NOT be wiped or re-run (`edit_page_runs` & `bg_runs` stay 1)!
        let tick1 = page.update_meters(&[("main_meter".into(), 0.5)]).unwrap();
        assert_eq!(tick1.len(), 1);
        let root1 = tick1[0].1.as_ref().unwrap();
        assert_eq!(
            root1.children[0].prop("text"),
            Some(&Prop::Text("50:root_bg_0:25:1".into())),
            "derived_cutoff must stay memoized across unrelated meter ticks"
        );
        assert_eq!(
            root1.children[1].prop("text"),
            Some(&Prop::Text("bg_1.webp:1:1".into())),
            "unchanged child @EditPage must reuse cached subtree on parent meter tick"
        );

        // Passing an unchanged Control must be diffed out and produce zero updates.
        let noop = page
            .update(
                &[("cutoff".into(), 0.25)],
                std::slice::from_ref(&cutoff_ctrl),
            )
            .unwrap();
        assert!(
            noop.is_empty(),
            "unchanged Control snapshot must not trigger __update"
        );

        // Changing `cutoff` DOES invalidate `derived_cutoff`, while still preserving `@EditPage`.
        let moved = page.update(&[("cutoff".into(), 0.75)], &[]).unwrap();
        assert_eq!(moved.len(), 1);
        let root2 = moved[0].1.as_ref().unwrap();
        assert_eq!(
            root2.children[0].prop("text"),
            Some(&Prop::Text("50:root_bg_0:75:2".into())),
            "derived_cutoff must recompute once its own dependency `cutoff` changes"
        );
        assert_eq!(
            root2.children[1].prop("text"),
            Some(&Prop::Text("bg_1.webp:1:1".into())),
            "unrelated child @EditPage must remain memoized when parent param changes"
        );
    }

    #[test]
    fn backtick_interpolated_strings_and_unknown_native_ui_stubs_render_without_failing() {
        let mut page = load(
            &[(
                "main.nui".into(),
                r#"local ui = require("native_ui")
                local util = require("native_ui_util")
                return function()
                    local count = 3
                    local ignored = util.future_helper(count)
                    ui.future_side_effect(ignored)
                    return @ui.VStack {
                        @ui.FutureContainer {
                            mode = ui.FutureEnum.Compact
                            @ui.Text { text = `Slots: {count} ({count * 2})` }
                                .future_modifier(42)
                        }
                    }
                end"#
                    .into(),
            )],
            "main",
        )
        .expect("page with backticks and unknown native_ui/native_ui_util symbols must load");

        let tree = page
            .render(&[])
            .expect("render must not error on unknown native_ui stubs")
            .expect("root node");
        assert_eq!(tree.kind, "VStack");
        assert_eq!(tree.children.len(), 1);
        let container = &tree.children[0];
        assert_eq!(container.kind, "FutureContainer");
        assert_eq!(container.children.len(), 1);
        let text = &container.children[0];
        assert_eq!(text.kind, "Text");
        assert_eq!(text.prop("text"), Some(&Prop::Text("Slots: 3 (6)".into())));
        assert!(
            text.mods.iter().any(|(name, _)| name == "future_modifier"),
            "unknown modifier must still be recorded cleanly"
        );

        let warnings: Vec<String> = page.warnings().into_iter().map(|d| d.message).collect();
        assert_eq!(page.take_new_warnings().len(), warnings.len());
        assert!(page.take_new_warnings().is_empty());
        assert!(
            warnings
                .iter()
                .any(|m| m.contains("native_ui_util.future_helper")),
            "expected native_ui_util warning, got {warnings:?}"
        );
        assert!(
            warnings
                .iter()
                .any(|m| m.contains("native_ui.future_side_effect")),
            "expected native_ui warning, got {warnings:?}"
        );
        assert!(
            warnings
                .iter()
                .any(|m| m.contains("native_ui.FutureContainer")),
            "expected native_ui.FutureContainer warning, got {warnings:?}"
        );
    }
}
