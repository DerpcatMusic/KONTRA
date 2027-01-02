//! A Kontakt 8 `native_ui` page in the tree: rendered over the script's
//! controls ([`kontra_lua::nui`]), laid out ([`layout`]) in place of their
//! own widgets, and kept current: a control's change renders again only
//! the component instances that read it, each back in its own room.

use kontra_ksp::ControlKind;
use kontra_lua::nui::{self, Control};
use kontra_ui_model as ui;

use super::{Builder, Decl, Face};

mod layout;
pub(super) use layout::Slot;

/// A page's modules (path under `native_ui/`, source) and its entry.
#[derive(Clone, Debug, Default)]
pub struct Native {
    modules: Vec<(String, String)>,
    entry: String,
    siblings: Vec<(u8, Face)>,
    pub(super) tool: Option<String>,
}

impl Face {
    /// Bind declarations in the same script scope. Only slots that actually
    /// publish their controls at runtime participate in the page's lookup.
    pub fn bind_native_pages(
        faces: &mut [Option<Self>],
        scope_start: usize,
        container: Option<&std::path::Path>,
    ) {
        // Finish a scope before resolving either direction. Temporarily
        // detach each page so it can borrow the declaration list.
        for index in scope_start..faces.len() {
            let Some(page) = faces.get_mut(index).and_then(Option::as_mut) else {
                continue;
            };
            let Some(mut native) = page.native.take() else {
                continue;
            };
            native.bind(faces, index, scope_start, container);
            if let Some(page) = faces.get_mut(index).and_then(Option::as_mut) {
                page.native = Some(native);
            }
        }
    }
}

impl Native {
    fn bind(
        &mut self,
        faces: &[Option<Face>],
        owner: usize,
        scope_start: usize,
        container: Option<&std::path::Path>,
    ) {
        // A folded player has a separate resource archive from the instrument.
        // Keep only the tool name, never a machine path, in the interface.
        self.tool = container
            .and_then(super::picture::tool_name)
            .map(str::to_owned);
        self.siblings = faces
            .iter()
            .enumerate()
            .skip(scope_start)
            .filter(|(index, _)| *index != owner)
            .rev()
            .filter_map(|(i, face)| {
                let source = face.as_ref()?;
                // Keep the declaration metadata only, never another page's modules or bindings.
                Some((
                    u8::try_from(i).ok()?,
                    Face {
                        controls: source.controls.clone(),
                        symbols: source.symbols.clone(),
                        view: source.view.clone(),
                        native: None,
                        wallpaper: None,
                        shows: Vec::new(),
                        picks: Vec::new(),
                        player: source.player,
                    },
                ))
            })
            .collect();
    }

    /// The page among a script's library files, if it loads one.
    pub(super) fn of(data: &[(String, Vec<u8>)]) -> Option<Self> {
        let (_, entry) = data.iter().find(|(n, _)| n == "native_ui.entry")?;
        let modules = data
            .iter()
            .filter_map(|(n, bytes)| {
                let path = n.strip_prefix("native_ui/")?;
                Some((path.to_owned(), String::from_utf8_lossy(bytes).into_owned()))
            })
            .collect();
        Some(Self {
            modules,
            siblings: Vec::new(),
            tool: None,
            entry: String::from_utf8_lossy(entry).into_owned(),
        })
    }
}

/// The name a tap area's widget carries, then its `start`, `complete`, and
/// optional `double` callbacks' numbers (0 for none).
pub(super) const TAP: &str = "native_ui tap";

/// The name a Lua drag area's widget carries, then its `start`, `update`, and
/// `complete` callbacks' numbers (0 for none).
pub(super) const DRAG: &str = "native_ui drag";

/// The name a Lua wheel gesture area's widget carries, then its `start`,
/// `update`, and `complete` callbacks' numbers (0 for none).
pub(super) const WHEEL: &str = "native_ui wheel";

/// The name a canvas's widget carries, then its `paint` callback's number.
pub(super) const CANVAS: &str = "native_ui canvas";

/// Paints the page's canvases inside `range`, each in its size.
fn paint_range(page: &mut nui::Page, bld: &mut Builder<'_>, range: std::ops::Range<usize>) {
    let mut failed = None;
    if let Some(slice) = bld.ui.widgets.get_mut(range) {
        for w in slice {
            let Some(n) = (w.name.strip_prefix(CANVAS)).and_then(|n| n.trim().parse().ok()) else {
                continue;
            };
            match page.paint(n, [w.rect.width, w.rect.height]) {
                Ok(p) => w.kind = ui::Kind::Canvas(p),
                Err(e) => failed = Some(e),
            }
        }
    }
    if let Some(e) = failed {
        report(bld, &e);
    }
}

/// The page's id of a control: its script name without the sigil.
fn id(name: &str) -> &str {
    name.trim_start_matches(['$', '%', '@', '~', '?', '!'])
}

fn table_cells(bld: &Builder<'_>, first: usize, d: &Decl<'_>) -> Option<Vec<f64>> {
    if d.kind != ControlKind::Table {
        return None;
    }
    let slice = bld.ui.widgets.get(..first).unwrap_or(&bld.ui.widgets);
    slice
        .iter()
        .find(|w| w.source_id == Some(d.id) || (d.id < 0 && w.name == d.name))
        .and_then(|w| match &w.kind {
            ui::Kind::Table { cells, .. } => Some(cells.clone()),
            _ => None,
        })
}

fn control(face: &Face, d: &Decl<'_>, table: Option<Vec<f64>>) -> Control {
    let range = matches!(
        d.kind,
        ControlKind::Knob | ControlKind::Slider | ControlKind::ValueEdit
    );
    let par = |i: usize| {
        range
            .then(|| d.params.get(i))
            .flatten()
            .map(|&v| f64::from(v))
    };
    let props = super::props(face, d);
    let text = |k: &str| props.text(k).map(str::to_owned);
    let entries = if d.look.menu.is_empty() {
        let menu = d.view.map(|v| v.menu.as_slice()).unwrap_or_default();
        menu.iter()
            .map(|(t, v, _)| (t.clone(), f64::from(*v)))
            .collect()
    } else {
        let menu = d.look.menu.iter();
        menu.map(|m| (m.text.as_str().to_owned(), f64::from(m.value)))
            .collect()
    };
    let (min, max) = match d.kind {
        ControlKind::Button | ControlKind::Switch => (0., 1.),
        ControlKind::Table => {
            let r = props
                .int("$CONTROL_PAR_MAX_VALUE")
                .or_else(|| d.params.get(2).copied())
                .unwrap_or(100);
            (
                if r < 0 { f64::from(r) } else { 0.0 },
                f64::from(r.unsigned_abs()),
            )
        }
        _ => (
            props
                .int("$CONTROL_PAR_MIN_VALUE")
                .map(f64::from)
                .or_else(|| par(0))
                .unwrap_or(0.),
            props
                .int("$CONTROL_PAR_MAX_VALUE")
                .map(f64::from)
                .or_else(|| par(1))
                .unwrap_or(1_000_000.),
        ),
    };
    Control {
        name: id(d.name).to_owned(),
        label: text("$CONTROL_PAR_TEXT").unwrap_or_else(|| id(d.name).to_owned()),
        value_text: text("$CONTROL_PAR_LABEL").unwrap_or_default(),
        min,
        max,
        default: props.int("$CONTROL_PAR_DEFAULT_VALUE").map(f64::from),
        // A value edit reads raw: a page's steppers read knobs 0..1 and
        // their value edits raw (`denorm`), both with an index.
        normalized: matches!(d.kind, ControlKind::Knob | ControlKind::Slider) && max > min,
        entries,
        text: d.text.map(str::to_owned),
        table,
    }
}

/// Binding from a KSP `ui_level_meter` control to its engine bus/channel.
#[derive(Clone, Debug)]
struct MeterBinding {
    name: String,
    bus: usize,
    channel: usize,
}

struct Sibling {
    index: usize,
    key: super::Key,
    seen: super::Seen,
}

/// A page shown: its state, where its widgets start in the tree, its size
/// and where its instances were placed.
pub(crate) struct Shown {
    page: nui::Page,
    /// Each control's UI id, by the page's id.
    controls: Vec<(u8, i32, String)>,
    siblings: Vec<Sibling>,
    owner: u8,
    /// Each KSP level meter's NUI name and engine bus/channel.
    meters: Vec<MeterBinding>,
    first: usize,
    size: ui::Size,
    root: nui::Node,
    pub(super) slots: Vec<Slot>,
}

fn replace_in_prop(prop: &mut nui::Prop, path: &str, replacement: &nui::Node) -> bool {
    match prop {
        nui::Prop::Node(n) => replace_subtree(n, path, replacement),
        nui::Prop::Table(entries) => entries
            .iter_mut()
            .any(|(_, p)| replace_in_prop(p, path, replacement)),
        _ => false,
    }
}

fn replace_subtree(node: &mut nui::Node, path: &str, replacement: &nui::Node) -> bool {
    if node.instance.as_deref() == Some(path) {
        *node = replacement.clone();
        return true;
    }
    for child in &mut node.children {
        if replace_subtree(child, path, replacement) {
            return true;
        }
    }
    for (_, args) in &mut node.mods {
        for arg in args {
            if replace_in_prop(arg, path, replacement) {
                return true;
            }
        }
    }
    for (_, prop) in &mut node.props {
        if replace_in_prop(prop, path, replacement) {
            return true;
        }
    }
    false
}

/// The controls in `decls` as the page reads them, and their raw values
/// (the page's parameters scale them, [`Control::normalized`]).
fn read(
    bld: &Builder<'_>,
    first: usize,
    face: &Face,
    decls: &[Decl<'_>],
) -> (Vec<Control>, Vec<(String, f64)>) {
    let controls: Vec<_> = decls
        .iter()
        .map(|d| control(face, d, table_cells(bld, first, d)))
        .collect();
    let values = decls
        .iter()
        .zip(&controls)
        .filter_map(|(d, c)| Some((c.name.clone(), d.look.value? as f64)))
        .collect();
    (controls, values)
}

fn meter_bindings(bld: &Builder<'_>, first: usize) -> Vec<MeterBinding> {
    bld.ui
        .widgets
        .get(..first)
        .unwrap_or(&bld.ui.widgets)
        .iter()
        .filter_map(|w| match w.kind {
            ui::Kind::LevelMeter { channel, bus, .. } => Some(MeterBinding {
                name: id(&w.name).to_owned(),
                bus: bus.map_or(0, usize::from),
                channel: channel.map_or(0, usize::from).min(1),
            }),
            _ => None,
        })
        .collect()
}

fn report(bld: &mut Builder<'_>, e: &nui::Diagnostic) {
    let at = e.line.map_or_else(String::new, |l| format!(":{l}"));
    bld.unsupported(
        None,
        "native_ui",
        format!("{}{at}: {}", e.module, e.message),
    );
}

/// Renders `native` over the script's controls and appends what it draws
/// on the page, in place of the controls' own widgets. Whatever the page
/// does not cover is reported, and then it shows nothing of the page.
pub(super) fn face(
    bld: &mut Builder<'_>,
    face: &Face,
    native: &Native,
    owner: u8,
    decls: &[Decl<'_>],
    engine: &dyn super::Looks,
) -> Option<Shown> {
    let first = bld.ui.widgets.len();
    let (mut read, mut values) = read(bld, first, face, decls);
    let meters = meter_bindings(bld, first);
    let mut controls: Vec<_> = decls
        .iter()
        .zip(&read)
        .map(|(d, c)| (owner, d.id, c.name.clone()))
        .collect();
    // Resolve names once for both reads and writes. Local names win.
    let mut siblings = Vec::new();
    let mut names: std::collections::HashSet<_> = read.iter().map(|c| c.name.clone()).collect();
    for (index, (slot, sibling)) in native.siblings.iter().enumerate() {
        if !engine.exposed_controls(*slot) {
            continue;
        }
        for key in super::keys(sibling) {
            let Some(d) = super::decl(sibling, *slot, engine, key) else {
                continue;
            };
            let name = id(d.name);
            if !names.insert(name.to_owned()) {
                continue;
            }
            controls.push((*slot, d.id, name.to_owned()));
            siblings.push(Sibling {
                index,
                key,
                seen: super::Seen::of(&d, *slot, engine),
            });
            read.push(sibling_control(sibling, &d, *slot, engine));
            if let Some(value) = d.look.value {
                values.push((name.to_owned(), value as f64));
            }
        }
    }
    let rendered = nui::load(&native.modules, &native.entry).and_then(|mut page| {
        page.set_controls(&read)?;
        let root = page.render(&values);
        for warning in page.take_new_warnings() {
            report(bld, &warning);
        }
        Ok((page, root?))
    });
    let (mut page, root) = match rendered {
        Ok((page, Some(root))) => (page, root),
        Ok(_) => return None,
        Err(e) => {
            report(bld, &e);
            return None;
        }
    };
    let size = match bld.ui.pages.first_mut() {
        Some(p) => {
            if let Some(rows) = p.height_rows.take() {
                p.size.height = f64::from(rows * 68);
            }
            if p.size.width <= 0. || p.size.height <= 0. {
                p.size = PAGE;
            }
            p.size
        }
        None => PAGE,
    };
    for w in &mut bld.ui.widgets {
        w.hidden = true;
    }
    bld.nui.clear();
    layout::lower(&root, size, bld);
    let end = bld.ui.widgets.len();
    paint_range(&mut page, bld, first..end);
    bld.ui.paint_order = Some(order(bld, first));
    Some(Shown {
        page,
        controls,
        siblings,
        owner,
        meters,
        first,
        size,
        root,
        slots: std::mem::take(&mut bld.nui),
    })
}

fn sibling_control(face: &Face, d: &Decl<'_>, slot: u8, engine: &dyn super::Looks) -> Control {
    let table = match (d.kind, d.cells) {
        (ControlKind::Table, kontra_ksp::Cells::Int { base, len }) => (base..base + len)
            .map(|n| engine.script_cell_in(slot, n as usize).map(|v| v as f64))
            .collect(),
        _ => None,
    };
    control(face, d, table)
}

impl Shown {
    pub(super) fn changes(
        &mut self,
        face: &Face,
        engine: &dyn super::Looks,
    ) -> Vec<(Control, Option<i64>)> {
        let Some(native) = &face.native else {
            return Vec::new();
        };
        self.siblings
            .iter_mut()
            .filter_map(|binding| {
                let (slot, source) = native.siblings.get(binding.index)?;
                let d = super::decl(source, *slot, engine, binding.key)?;
                let now = super::Seen::of(&d, *slot, engine);
                if binding.seen == now {
                    return None;
                }
                binding.seen = now;
                Some((sibling_control(source, &d, *slot, engine), d.look.value))
            })
            .collect()
    }

    /// Whether a state the page keeps changed: [`Shown::refresh`] has
    /// something to render again even when no control moved.
    pub(super) fn dirty(&self) -> bool {
        self.page.dirty()
    }

    fn map_writes(&self, writes: Vec<nui::Write>) -> Vec<(u8, i32, u32, i64)> {
        writes
            .into_iter()
            .filter_map(|w| {
                let (slot, ui_id, _) = self.controls.iter().find(|(_, _, name)| *name == w.id)?;
                Some((*slot, *ui_id, w.index.unwrap_or(0), w.value.round() as i64))
            })
            .collect()
    }

    /// The user pressed (`value` 1) or let go (0) of tap or drag area `w`:
    /// runs `start` or `complete` and returns `(slot, UI id, cell index, raw value)`.
    pub(super) fn tap_writes(&mut self, w: &ui::Widget, value: f64) -> Vec<(u8, i32, u32, i64)> {
        let n = if let Some(rest) = w.name.strip_prefix(TAP) {
            let mut words = rest.split_whitespace();
            let (start, complete) = (words.next(), words.next());
            (if value > 0. { start } else { complete }).and_then(|s| s.parse::<u32>().ok())
        } else if let Some(rest) = w
            .name
            .strip_prefix(DRAG)
            .or_else(|| w.name.strip_prefix(WHEEL))
        {
            let mut words = rest.split_whitespace();
            let (start, _update, complete) = (words.next(), words.next(), words.next());
            (if value > 0. { start } else { complete }).and_then(|s| s.parse::<u32>().ok())
        } else {
            None
        };
        let Some(n) = n.filter(|&n| n > 0) else {
            return Vec::new();
        };
        let at = [w.rect.width / 2., w.rect.height / 2.];
        let event = nui::Event {
            position: at,
            start_position: at,
            delta: [0.; 2],
            frame: [w.rect.width, w.rect.height],
            modifiers: nui::Modifiers::default(),
        };
        let writes = self.page.call_event(n, event).unwrap_or_default();
        self.map_writes(writes)
    }

    /// The user pressed (`value` 1) or let go (0) of tap area `w`: the
    /// page's own `start` or `complete` callback runs, and what it wrote
    /// comes back as (UI id, the control's value).
    pub(super) fn tap(&mut self, w: &ui::Widget, value: f64) -> Vec<(i32, i64)> {
        self.tap_writes(w, value)
            .into_iter()
            .filter_map(|(slot, ui_id, _cell, raw)| (slot == self.owner).then_some((ui_id, raw)))
            .collect()
    }

    /// The user double-clicked tap area `w`: runs its `double` callback.
    pub(super) fn double_tap(
        &mut self,
        w: &ui::Widget,
        position: [f64; 2],
        modifiers: nui::Modifiers,
    ) -> Vec<(u8, i32, u32, i64)> {
        let mut words = w
            .name
            .strip_prefix(TAP)
            .unwrap_or_default()
            .split_whitespace();
        let (_start, _complete, double) = (words.next(), words.next(), words.next());
        let Some(n) = double
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&n| n > 0)
        else {
            return Vec::new();
        };
        let event = nui::Event {
            position,
            start_position: position,
            delta: [0.; 2],
            frame: [w.rect.width, w.rect.height],
            modifiers,
        };
        let writes = self.page.call_event(n, event).unwrap_or_default();
        self.map_writes(writes)
    }

    /// Dispatches a `start`, `update`, or `complete` Lua `on_drag_gesture` event.
    pub(super) fn drag(
        &mut self,
        w: &ui::Widget,
        phase: nui::DragPhase,
        event: nui::Event,
    ) -> Vec<(u8, i32, u32, i64)> {
        let mut words = w
            .name
            .strip_prefix(DRAG)
            .or_else(|| w.name.strip_prefix(WHEEL))
            .unwrap_or_default()
            .split_whitespace();
        let (start, update, complete) = (words.next(), words.next(), words.next());
        let picked = match phase {
            nui::DragPhase::Start => start,
            nui::DragPhase::Update => update,
            nui::DragPhase::Complete => complete,
        };
        let Some(n) = picked
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&n| n > 0)
        else {
            return Vec::new();
        };
        let writes = self.page.call_event(n, event).unwrap_or_default();
        self.map_writes(writes)
    }

    fn apply_updates(
        &mut self,
        bld: &mut Builder<'_>,
        out: Vec<(String, Option<nui::Node>)>,
    ) -> Vec<ui::WidgetRef> {
        for warning in self.page.take_new_warnings() {
            report(bld, &warning);
        }
        if out.is_empty() {
            return Vec::new();
        }
        bld.nui = std::mem::take(&mut self.slots);
        let mut dirty_ranges: Vec<(usize, usize)> = Vec::new();
        let mut structural = false;
        let mut relayout_root = false;
        for (path, node) in &out {
            if path.is_empty() {
                if let Some(n) = node {
                    self.root = n.clone();
                }
            } else if let Some(n) = node {
                replace_subtree(&mut self.root, path, n);
            }
            let Some(spliced) = layout::splice(bld, self.first, self.size, path, node.as_ref())
            else {
                continue;
            };
            if spliced.size_changed && !path.is_empty() {
                relayout_root = true;
                continue;
            }
            if spliced.shift != 0 || spliced.z_changed || path.is_empty() {
                structural = true;
            }
            paint_range(&mut self.page, bld, spliced.start..spliced.end);
            if path.is_empty() {
                dirty_ranges.clear();
                dirty_ranges.push((spliced.start, spliced.end));
                continue;
            }
            if spliced.shift != 0 {
                let mut adjusted = Vec::with_capacity(dirty_ranges.len() + 1);
                for (a, b) in dirty_ranges {
                    if b <= spliced.start {
                        adjusted.push((a, b));
                    } else if a >= spliced.old_end {
                        let na = (a as isize + spliced.shift).max(0) as usize;
                        let nb = (b as isize + spliced.shift).max(na as isize) as usize;
                        adjusted.push((na, nb));
                    }
                }
                dirty_ranges = adjusted;
            }
            if spliced.start < spliced.end {
                dirty_ranges.push((spliced.start, spliced.end));
            }
        }
        if relayout_root
            && let Some(spliced) = layout::splice(bld, self.first, self.size, "", Some(&self.root))
        {
            structural = true;
            paint_range(&mut self.page, bld, spliced.start..spliced.end);
            dirty_ranges.clear();
            dirty_ranges.push((spliced.start, spliced.end));
        }
        self.slots = std::mem::take(&mut bld.nui);
        if structural || bld.ui.paint_order.is_none() {
            bld.ui.paint_order = Some(order(bld, self.first));
        }
        let mut dirty: Vec<ui::WidgetRef> = dirty_ranges
            .into_iter()
            .flat_map(|(a, b)| (a..b).map(ui::WidgetRef))
            .collect();
        dirty.sort_unstable();
        dirty.dedup();
        dirty
    }

    /// Takes the controls in `decls` as they are now: the instances that
    /// read one that moved render again, each back in its room, and the
    /// page's widgets come back; nothing when nothing it reads moved.
    pub(super) fn refresh(
        &mut self,
        bld: &mut Builder<'_>,
        face: &Face,
        decls: &[Decl<'_>],
        siblings: Vec<(Control, Option<i64>)>,
    ) -> Vec<ui::WidgetRef> {
        let (mut controls, mut values) = read(bld, self.first, face, decls);
        for (control, value) in siblings {
            if let Some(v) = value {
                values.push((control.name.clone(), v as f64));
            }
            controls.push(control);
        }
        let out = match self.page.update(&values, &controls) {
            Ok(out) => out,
            Err(e) => {
                report(bld, &e);
                return Vec::new();
            }
        };
        self.apply_updates(bld, out)
    }

    /// Feeds live bus/channel audio peak levels into `__meters` and splices
    /// any component instances that read a meter whose level changed.
    pub(super) fn set_meters(
        &mut self,
        bld: &mut Builder<'_>,
        levels: &[[f64; 2]],
    ) -> Vec<ui::WidgetRef> {
        if self.meters.is_empty() {
            return Vec::new();
        }
        let values: Vec<(String, f64)> = self
            .meters
            .iter()
            .map(|m| {
                let peak = levels
                    .get(m.bus)
                    .or_else(|| levels.first())
                    .and_then(|lr| lr.get(m.channel).copied())
                    .unwrap_or(0.0);
                (m.name.clone(), peak)
            })
            .collect();
        let out = match self.page.update_meters(&values) {
            Ok(out) => out,
            Err(e) => {
                report(bld, &e);
                return Vec::new();
            }
        };
        self.apply_updates(bld, out)
    }
}

/// Interactive priority within a `z` layer: decorative visual primitives stay
/// behind interactive gesture areas and controls so non-interactive overlays
/// never steal pointer events, while stable sort preserves nested child
/// gestures above their enclosing parent gestures.
fn interactive_layer(w: &ui::Widget) -> u8 {
    let decorative = !w.intercepts_mouse
        || matches!(
            w.kind,
            ui::Kind::Panel
                | ui::Kind::Label
                | ui::Kind::Image
                | ui::Kind::Shape(_)
                | ui::Kind::Canvas(_)
        );
    u8::from(!decorative)
}

/// The page's widgets from `first` on, back to front: in place order, with
/// interactive gesture/control layers above decorative overlays at the same
/// `z`, and open popovers (`z` 1) over the rest.
fn order(bld: &Builder<'_>, first: usize) -> Vec<ui::WidgetRef> {
    let mut all: Vec<_> = (first..bld.ui.widgets.len()).map(ui::WidgetRef).collect();
    all.sort_by_key(|w| {
        bld.ui
            .widgets
            .get(w.0)
            .map_or((0, 0), |w| (w.z, interactive_layer(w)))
    });
    all
}

/// Kontakt 8's instrument page when the script sets none.
const PAGE: ui::Size = ui::Size {
    width: 970.,
    height: 600.,
};

impl super::Live {
    /// Winning exposed controls and their backing cells, resolved during page construction.
    pub fn sibling_reads(&self, face: &Face) -> impl Iterator<Item = (u8, i32, kontra_ksp::Cells)> {
        self.native
            .iter()
            .flat_map(|shown| &shown.siblings)
            .filter_map(|binding| {
                let (slot, source) = face.native.as_ref()?.siblings.get(binding.index)?;
                Some((
                    *slot,
                    binding.key.id,
                    source.controls.get(binding.key.control?)?.2,
                ))
            })
    }

    /// The user pressed (`value` 1) or let go (0) of `widget`, a native_ui
    /// page's tap or drag area: the controls the page set, as (UI id, value);
    /// `None` for any other widget.
    pub fn tap(&mut self, widget: usize, value: f64) -> Option<Vec<(i32, i64)>> {
        let w = self.tree.widgets.get_mut(widget).filter(|w| {
            w.name.starts_with(TAP) || w.name.starts_with(DRAG) || w.name.starts_with(WHEEL)
        })?;
        // Held while pressed, as a momentary button is: its release is a
        // change the editor reports.
        w.initial_value = value;
        Some(self.native.as_mut()?.tap(w, value))
    }

    /// Like [`Self::tap`], preserving 0-based table cell indices for `ui_table`
    /// writes (`(slot, UI id, cell index, raw value)`).
    pub fn tap_writes(&mut self, widget: usize, value: f64) -> Option<Vec<(u8, i32, u32, i64)>> {
        let w = self.tree.widgets.get_mut(widget).filter(|w| {
            w.name.starts_with(TAP) || w.name.starts_with(DRAG) || w.name.starts_with(WHEEL)
        })?;
        w.initial_value = value;
        Some(self.native.as_mut()?.tap_writes(w, value))
    }

    /// Dispatches a double-click (`on_tap_gesture(double = ...)`) on a native_ui
    /// tap area, returning `(slot, UI id, cell index, raw value)` writes.
    pub fn double_tap(
        &mut self,
        widget: usize,
        position: [f64; 2],
        modifiers: nui::Modifiers,
    ) -> Option<Vec<(u8, i32, u32, i64)>> {
        let w = self
            .tree
            .widgets
            .get(widget)
            .filter(|w| w.name.starts_with(TAP))?;
        Some(self.native.as_mut()?.double_tap(w, position, modifiers))
    }

    /// Dispatches a Lua `on_drag_gesture` (`start`, `update`, or `complete`) on
    /// a native_ui drag area, returning `(slot, UI id, cell index, raw value)` writes.
    pub fn drag(
        &mut self,
        widget: usize,
        phase: nui::DragPhase,
        position: [f64; 2],
        start_position: [f64; 2],
        delta: [f64; 2],
        modifiers: nui::Modifiers,
    ) -> Option<Vec<(u8, i32, u32, i64)>> {
        let w = self
            .tree
            .widgets
            .get(widget)
            .filter(|w| w.name.starts_with(DRAG) || w.name.starts_with(WHEEL))?;
        let event = nui::Event {
            position,
            start_position,
            delta,
            frame: [w.rect.width, w.rect.height],
            modifiers,
        };
        Some(self.native.as_mut()?.drag(w, phase, event))
    }

    /// Whether this live face has a `native_ui` page with any connected audio level meters.
    #[must_use]
    pub fn has_meters(&self) -> bool {
        self.native.as_ref().is_some_and(|n| !n.meters.is_empty())
    }

    /// Feeds live audio bus/channel peak levels (`[L, R]` per bus, index 0 = Main)
    /// into a native_ui page's `__meters` and returns the widgets that changed.
    pub fn set_meters(
        &mut self,
        levels: &[[f64; 2]],
        picture: &dyn Fn(&str) -> Option<ui::ImageMeta>,
    ) -> Vec<ui::WidgetRef> {
        let Some(native) = &mut self.native else {
            return Vec::new();
        };
        let mut bld = Builder {
            ui: std::mem::take(&mut self.tree),
            assets: std::mem::take(&mut self.assets),
            styles: std::mem::take(&mut self.styles),
            picture,
            nui: Vec::new(),
            tool: self.tool.as_deref(),
        };
        let dirty = native.set_meters(&mut bld, levels);
        (self.tree, self.assets, self.styles) = (bld.ui, bld.assets, bld.styles);
        dirty
    }
}
