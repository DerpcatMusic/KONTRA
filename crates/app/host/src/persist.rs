//! A part's script state for the project: persistent KSP variables and Lua widgets,
//! captured incrementally on the audio thread via [`Capture`] and serialized to saved form.

use std::collections::HashMap;

use kontra_engine::{Engine, Level, Saved, Text};
#[cfg(feature = "compat")]
use kontra_ksp::{Cells, FIRST_UI_ID, Persistence, Script};

use crate::ui::lua::Page as _;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vars {
    pub script: usize,
    pub vars: Vec<Var>,
    /// Scalar variables no snapshot saves (`Persistence::None`), kept across
    /// a type-1 snapshot recall so the rebuilt engine sees the same runtime
    /// state (GGD's `$KitLock`, for one).
    pub keep: Vec<Var>,
    pub widgets: Vec<(Box<str>, u32)>,
    pub state: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Var {
    pub name: Box<str>,
    pub real: bool,
    pub text: bool,
    pub base: u32,
    pub len: u32,
    pub control: Option<i32>,
    pub instrument: bool,
}

impl Vars {
    #[cfg(feature = "compat")]
    #[must_use]
    pub fn of(script: usize, compiled: &Script) -> Self {
        let control = |n: usize| {
            let n = u32::try_from(n).ok()?;
            compiled.controls.iter().find(|c| c.variable == n)?;
            Some(FIRST_UI_ID + i32::try_from(n).ok()?)
        };
        let map = |n: usize, v: &kontra_ksp::Variable| {
            let (real, text, base, len) = match v.cells {
                Cells::Int { base, len } => (false, false, base, len),
                Cells::Real { base, len } => (true, false, base, len),
                Cells::Text { base, len } => (false, true, base, len),
                _ => return None,
            };
            Some(Var {
                name: v.name.clone(),
                real,
                text,
                base,
                len,
                control: control(n),
                instrument: v.persistence == Persistence::Instrument,
            })
        };
        let mut vars = Vec::new();
        let mut keep = Vec::new();
        for (n, v) in compiled.variables.iter().enumerate() {
            if v.persistence != Persistence::None {
                if let Some(var) = map(n, v) {
                    vars.push(var);
                }
            } else if let Some(var) = map(n, v).filter(|var| var.len == 1) {
                keep.push(var);
            }
        }
        Self {
            script,
            vars,
            keep,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn lua(script: usize, page: &kontra_lua::Ui) -> Self {
        const VALUED: [&str; 6] = [
            "Knob",
            "Slider",
            "NumBox",
            "Menu",
            "OnOffButton",
            "MultiStateButton",
        ];
        let widgets = (0u32..)
            .zip(&page.widgets)
            .filter(|(_, w)| w.persistent && !w.name.is_empty() && VALUED.contains(&&*w.kind))
            .map(|(n, w)| (w.name.as_str().into(), n))
            .collect();
        Self {
            script,
            widgets,
            state: true,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn recall(&self, saved: &[String]) -> kontra_engine::Saved {
        #[cfg(feature = "compat")]
        {
            let restore = kontra_ksp::restore(saved, |key| {
                let var = self.vars.iter().find(|v| kontra_ksp::named(&v.name, key))?;
                let (base, len) = (var.base, var.len);
                Some(match (var.text, var.real) {
                    (true, _) => Cells::Text { base, len },
                    (false, true) => Cells::Real { base, len },
                    (false, false) => Cells::Int { base, len },
                })
            });
            kontra_engine::Saved {
                ints: restore.ints,
                texts: restore
                    .texts
                    .iter()
                    .map(|(c, t)| (*c, Text::from_str_cut(t).0))
                    .collect(),
            }
        }
        #[cfg(not(feature = "compat"))]
        {
            let _ = saved;
            kontra_engine::Saved::default()
        }
    }
}

pub struct Capture {
    pub(crate) part: usize,
    pub(crate) generation: u64,
    pub(crate) persist_epoch: u64,
    spans: Box<[Span]>,
    values: Box<[i64]>,
    controls: Box<[(u8, usize, usize)]>,
    text_spans: Box<[Span]>,
    texts: Box<[Text]>,
    widgets: Box<[(u8, u32)]>,
    widget_values: Box<[Option<f64>]>,
    states: Box<[State]>,
    files: Box<[State]>,
    seen: Box<[Option<u32>]>,
    fresh: Box<[bool]>,
    /// The engine's groups by whether a script purged them, as a bitset of
    /// [`PURGE_BITS`] groups, and how many groups the engine has.
    purged: [u64; PURGE_WORDS],
    groups: usize,
    /// Each group's level as the scripts set it ([`Capture::for_groups`]).
    levels: Box<[Level]>,
    /// Whether a script switched each group's round robin on.
    cycles: Box<[bool]>,
    /// The engine parameters the scripts' controls set, as far as there was
    /// room, and how many there were. The room is made on demand
    /// ([`Self::make_room`]).
    pars: Vec<kontra_engine::WrittenPar>,
    pars_set: usize,
    at: Cursor,
}

/// Groups whose purge state a capture can hold (Kontakt's group limit is 4096).
const PURGE_WORDS: usize = 64;
const PURGE_BITS: usize = PURGE_WORDS * 64;

#[derive(Clone, Copy, Debug)]
struct Span {
    slot: u8,
    base: usize,
    len: usize,
    to: usize,
    read: bool,
    control: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Cursor {
    #[default]
    Start,
    Numbers(usize, usize),
    Texts(usize, usize),
    Controls(usize),
    Done,
}

type State = (u8, Box<[u8]>, Option<usize>);

const TEXT_WEIGHT: usize = size_of::<Text>() / size_of::<i64>();
const CONTROL_WEIGHT: usize = 16;
const STATE: usize = 16 << 10;

fn is_fresh(fresh: &[bool], slot: u8) -> bool {
    fresh.get(usize::from(slot)).copied().unwrap_or(false)
}

fn keep_spans<T: Copy>(
    mine: &mut [Span],
    theirs: &[Span],
    dst: &mut [T],
    src: &[T],
    fresh: &[bool],
) {
    for (m, t) in mine
        .iter_mut()
        .zip(theirs)
        .filter(|(s, _)| !is_fresh(fresh, s.slot))
    {
        m.read = t.read;
        let range = m.to..m.to + m.len;
        if let (Some(to), Some(from)) = (dst.get_mut(range.clone()), src.get(range)) {
            to.copy_from_slice(from);
        }
    }
}

fn upsert_entry(
    entries: &mut Vec<String>,
    by_name: &mut HashMap<String, usize>,
    key: String,
    entry: String,
) {
    match by_name.get(&key).and_then(|&n| entries.get_mut(n)) {
        Some(old) => *old = entry,
        None => {
            by_name.insert(key, entries.len());
            entries.push(entry);
        }
    }
}

impl Capture {
    #[must_use]
    pub fn new(part: usize, generation: u64, slots: &[Vars]) -> Box<Self> {
        let slotted = || {
            slots
                .iter()
                .enumerate()
                .filter_map(|(s, v)| Some((u8::try_from(s).ok()?, v)))
        };
        let build_spans = |text: bool| -> Box<[Span]> {
            let mut to = 0;
            slotted()
                .flat_map(|(slot, v)| {
                    v.vars
                        .iter()
                        .chain(v.keep.iter())
                        .map(move |var| (slot, var))
                })
                .filter(|(_, var)| var.text == text)
                .filter_map(|(slot, var)| {
                    let (base, len) = (
                        usize::try_from(var.base).ok()?,
                        usize::try_from(var.len).ok()?,
                    );
                    let span = Span {
                        slot,
                        base,
                        len,
                        to,
                        read: false,
                        control: var.control.is_some(),
                    };
                    to += len;
                    Some(span)
                })
                .collect()
        };
        let (spans, text_spans) = (build_spans(false), build_spans(true));
        let controls = spans
            .iter()
            .filter(|s| s.control)
            .flat_map(|s| (0..s.len).map(move |n| (s.slot, s.base + n, s.to + n)))
            .collect();
        let widgets: Box<[(u8, u32)]> = slotted()
            .flat_map(|(slot, v)| v.widgets.iter().map(move |&(_, n)| (slot, n)))
            .collect();
        let states: Box<[State]> = slotted()
            .filter(|(_, v)| v.state)
            .map(|(slot, _)| (slot, vec![0; STATE].into(), None))
            .collect();
        let files = states.clone();
        Box::new(Self {
            part,
            generation,
            persist_epoch: 0,
            values: vec![0; spans.iter().map(|s| s.len).sum()].into(),
            texts: vec![Text::EMPTY; text_spans.iter().map(|s| s.len).sum()].into(),
            spans,
            controls,
            text_spans,
            widget_values: vec![None; widgets.len()].into(),
            widgets,
            states,
            files,
            seen: vec![None; slots.len()].into(),
            fresh: vec![false; slots.len()].into(),
            purged: [0; PURGE_WORDS],
            groups: 0,
            levels: Box::default(),
            cycles: Box::default(),
            pars: Vec::new(),
            pars_set: 0,
            at: Cursor::Start,
        })
    }

    /// Makes room for the levels of `groups` groups: reading them, on the
    /// audio thread, allocates nothing.
    #[must_use]
    pub fn for_groups(mut self: Box<Self>, groups: usize) -> Box<Self> {
        self.levels = vec![Level::UNITY; groups].into();
        self.cycles = vec![false; groups].into();
        self
    }

    /// Snapshot initialized values before the first audio tick. Leave queued
    /// file writes for the normal control-thread persistence drain.
    pub(crate) fn initialized(
        engine: &mut Engine,
        slots: &[Vars],
        loaded: &[Vec<String>],
    ) -> Vec<Vec<String>> {
        let mut capture = Self::new(0, 0, slots);
        capture.files = Box::default();
        let mut budget = usize::MAX;
        let complete = capture.read(engine, &mut budget);
        debug_assert!(complete);
        saved(loaded, slots, &capture)
    }

    pub(crate) fn read(&mut self, engine: &mut Engine, budget: &mut usize) -> bool {
        if self.at == Cursor::Start {
            self.begin(engine);
            self.at = Cursor::Numbers(0, 0);
        }
        let engine = &*engine;
        if let Cursor::Numbers(span, done) = self.at {
            let mut at = (span, done);
            if !copy(
                &mut self.spans,
                &mut self.values,
                &self.fresh,
                &mut at,
                budget,
                1,
                |s, r| engine.vm(s)?.cells(r),
            ) {
                self.at = Cursor::Numbers(at.0, at.1);
                return false;
            }
            self.at = Cursor::Texts(0, 0);
        }
        if let Cursor::Texts(span, done) = self.at {
            let mut at = (span, done);
            if !copy(
                &mut self.text_spans,
                &mut self.texts,
                &self.fresh,
                &mut at,
                budget,
                TEXT_WEIGHT,
                |s, r| engine.vm(s)?.texts(r),
            ) {
                self.at = Cursor::Texts(at.0, at.1);
                return false;
            }
            self.at = Cursor::Controls(0);
        }
        if let Cursor::Controls(mut next) = self.at {
            while let Some(&(slot, cell, to)) = self.controls.get(next) {
                let fresh = is_fresh(&self.fresh, slot);
                let Some(left) = budget.checked_sub(if fresh { CONTROL_WEIGHT } else { 1 }) else {
                    self.at = Cursor::Controls(next);
                    return false;
                };
                *budget = left;
                if fresh
                    && let (Some(saved), Some(value)) =
                        (engine.script_saved_in(slot, cell), self.values.get_mut(to))
                {
                    *value = saved;
                }
                next += 1;
            }
            self.at = Cursor::Done;
        }
        true
    }

    fn begin(&mut self, engine: &mut Engine) {
        // Which groups are purged now: Kontakt saves this with the instrument,
        // and an instrument whose scripts purge only from controls (Piano in
        // Blue's mics) depends on it to come back with the same mics loaded.
        self.groups = engine.plan().groups.len();
        self.purged = [0; PURGE_WORDS];
        for g in engine.purged().filter(|&g| g < PURGE_BITS) {
            if let Some(word) = self.purged.get_mut(g / 64) {
                *word |= 1 << (g % 64);
            }
        }
        for (level, now) in self.levels.iter_mut().zip(engine.group_levels()) {
            *level = now;
        }
        for (cycling, now) in self.cycles.iter_mut().zip(engine.group_cycles()) {
            *cycling = now == Some(true);
        }
        self.pars.clear();
        let set = engine.written_pars();
        self.pars_set = set.len();
        self.pars
            .extend_from_slice(set.get(..self.pars.capacity()).unwrap_or(set));
        for (slot, (seen, fresh)) in (0u8..).zip(self.seen.iter_mut().zip(self.fresh.iter_mut())) {
            let now = engine.vm(slot).map(kontra_engine::Vm::runs);
            *fresh = now.is_none() || *seen != now;
            *seen = now;
        }
        for (slot, room, len) in self
            .states
            .iter_mut()
            .filter(|s| is_fresh(&self.fresh, s.0))
        {
            *len = engine.save_state(*slot, room);
        }
        for (slot, room, len) in self.files.iter_mut() {
            *len = is_fresh(&self.fresh, *slot)
                .then(|| engine.take_file(*slot, room))
                .flatten();
        }
        for (value, &(slot, n)) in self
            .widget_values
            .iter_mut()
            .zip(self.widgets.iter())
            .filter(|(_, w)| is_fresh(&self.fresh, w.0))
        {
            *value = engine.vm(slot).and_then(|vm| vm.widget_saved_value(n));
        }
    }

    pub(crate) fn take_files(&mut self) -> Vec<(String, String)> {
        self.files
            .iter_mut()
            .filter_map(|(_, room, len)| {
                let (path, text) = std::str::from_utf8(room.get(..len.take()?)?)
                    .ok()?
                    .split_once('\n')?;
                Some((path.to_owned(), text.to_owned()))
            })
            .collect()
    }

    /// Each group's purge state when it was read, or `None` before a read or
    /// for an engine with more groups than a capture holds.
    #[must_use]
    pub fn purged_groups(&self) -> Option<Vec<bool>> {
        (self.at == Cursor::Done && self.groups > 0 && self.groups <= PURGE_BITS).then(|| {
            (0..self.groups)
                .map(|g| {
                    self.purged
                        .get(g / 64)
                        .is_some_and(|w| w >> (g % 64) & 1 == 1)
                })
                .collect()
        })
    }

    /// Each group's `[gain, pan, tune]` when it was read, or `None` before a
    /// read or without room for every group.
    #[must_use]
    pub fn group_levels(&self) -> Option<Vec<[f64; 3]>> {
        (self.at == Cursor::Done && self.groups > 0 && self.groups == self.levels.len()).then(
            || {
                (self.levels.iter())
                    .map(|l| [l.gain.into(), l.pan.into(), l.tune])
                    .collect()
            },
        )
    }

    /// Which groups' round robins a script had switched on when it was read;
    /// `None` when none was.
    #[must_use]
    pub fn group_cycles(&self) -> Option<Vec<bool>> {
        (self.at == Cursor::Done && self.cycles.contains(&true)).then(|| self.cycles.to_vec())
    }

    /// The engine parameters the scripts' controls had set when it was read,
    /// first set first;
    /// `None` before a read.
    #[must_use]
    pub fn written_pars(&self) -> Option<Vec<kontra_engine::WrittenPar>> {
        (self.at == Cursor::Done).then(|| {
            let mut pars = self.pars.clone();
            pars.sort_unstable_by_key(|p| p.order);
            pars
        })
    }

    /// Makes the room the last read lacked for the scripts' engine parameters,
    /// off the audio thread; whether it lacked any, so it must be read again.
    pub(crate) fn make_room(&mut self) -> bool {
        let short = self.pars_set > self.pars.capacity();
        if short {
            self.pars = Vec::with_capacity(self.pars_set.next_power_of_two());
        }
        short
    }

    pub(crate) fn is_at_start(&self) -> bool {
        self.at == Cursor::Start
    }

    pub fn after(&mut self, last: Option<&Self>) {
        match last.filter(|l| l.seen.len() == self.seen.len()) {
            Some(last) => self.seen.copy_from_slice(&last.seen),
            None => self.seen.fill(None),
        }
        self.persist_epoch = 0;
        self.fresh.fill(false);
        self.at = Cursor::Start;
    }

    fn keep(&mut self, last: Option<&mut Self>) {
        let Some(last) = last.filter(|l| l.generation == self.generation) else {
            return;
        };
        keep_spans(
            &mut self.spans,
            &last.spans,
            &mut self.values,
            &last.values,
            &self.fresh,
        );
        keep_spans(
            &mut self.text_spans,
            &last.text_spans,
            &mut self.texts,
            &last.texts,
            &self.fresh,
        );
        for ((mine, _), theirs) in self
            .widget_values
            .iter_mut()
            .zip(self.widgets.iter())
            .zip(last.widget_values.iter())
            .filter(|((_, w), _)| !is_fresh(&self.fresh, w.0))
        {
            *mine = *theirs;
        }
        for (mine, theirs) in self
            .states
            .iter_mut()
            .zip(last.states.iter_mut())
            .filter(|(s, _)| !is_fresh(&self.fresh, s.0))
        {
            std::mem::swap(&mut mine.1, &mut theirs.1);
            mine.2 = theirs.2;
        }
    }
}

pub(crate) fn landed(
    mut c: Box<Capture>,
    latest: &mut Option<Box<Capture>>,
    spare: &mut Option<Box<Capture>>,
) {
    // A group that loaded or purged after its script ran changes the capture
    // with no script running since, and so does a recall that forgets the
    // engine parameters.
    let moved = latest
        .as_deref()
        .is_none_or(|l| (l.groups, l.purged, &l.pars) != (c.groups, c.purged, &c.pars));
    if c.at == Cursor::Done && (c.fresh.contains(&true) || moved) {
        c.keep(latest.as_deref_mut());
        *spare = latest.replace(c);
    } else {
        *spare = Some(c);
    }
}

fn copy<'e, T: Copy + 'e>(
    spans: &mut [Span],
    values: &mut [T],
    fresh: &[bool],
    at: &mut (usize, usize),
    budget: &mut usize,
    weight: usize,
    cells: impl Fn(u8, std::ops::Range<usize>) -> Option<&'e [T]>,
) -> bool {
    while let Some(span) = spans.get_mut(at.0) {
        let left = span.len.saturating_sub(at.1);
        if left == 0 || !is_fresh(fresh, span.slot) {
            *at = (at.0 + 1, 0);
            continue;
        }
        let n = left.min(*budget / weight);
        if n == 0 {
            return false;
        }
        *budget -= n * weight;
        if at.1 == 0 {
            span.read = true;
        }
        let (from, to) = (span.base + at.1, span.to + at.1);
        match (cells(span.slot, from..from + n), values.get_mut(to..to + n)) {
            (Some(src), Some(dst)) => dst.copy_from_slice(src),
            _ => span.read = false,
        }
        at.1 += n;
    }
    true
}

#[must_use]
pub fn saved(loaded: &[Vec<String>], slots: &[Vars], capture: &Capture) -> Vec<Vec<String>> {
    let spans: HashMap<(u8, usize, bool), Span> = capture
        .spans
        .iter()
        .map(|s| ((s.slot, s.base, false), *s))
        .chain(
            capture
                .text_spans
                .iter()
                .map(|s| ((s.slot, s.base, true), *s)),
        )
        .collect();
    let mut out = loaded.to_vec();
    if let Some(last) = slots.iter().map(|v| v.script).max() {
        out.resize_with(out.len().max(last + 1), Vec::new);
    }
    lua_saved(&mut out, slots, capture);
    for (slot, vars) in slots.iter().enumerate() {
        let (Ok(slot), Some(entries)) = (u8::try_from(slot), out.get_mut(vars.script)) else {
            continue;
        };
        let mut by_name: HashMap<String, usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(n, e)| Some((bare(e.split(' ').next()?), n)))
            .collect();
        for var in &vars.vars {
            let Some(span) = usize::try_from(var.base)
                .ok()
                .and_then(|base| spans.get(&(slot, base, var.text)))
                .filter(|s| s.read && usize::try_from(var.len).is_ok_and(|len| len == s.len))
            else {
                continue;
            };
            let range = span.to..span.to + span.len;
            let entry = if var.text {
                let Some(values) = capture.texts.get(range) else {
                    continue;
                };
                let values: Vec<&str> = values.iter().map(Text::as_str).collect();
                let end = if values.len() > 1 { "\n" } else { "" };
                format!("{} {}{end}", var.name, values.join("\n"))
            } else {
                let Some(values) = capture.values.get(range) else {
                    continue;
                };
                numbers_entry(&var.name, values, var.real)
            };
            upsert_entry(entries, &mut by_name, bare(&var.name), entry);
        }
    }
    out
}

/// The kept non-snapshot scalar values in `capture`, by script slot, as
/// cell writes the rebuilt type-1 recall engine receives with its snapshot
/// values.
#[must_use]
pub fn transient_saved(slots: &[Vars], capture: &Capture) -> Vec<Saved> {
    let spans: HashMap<(u8, usize, bool), Span> = capture
        .spans
        .iter()
        .map(|s| ((s.slot, s.base, false), *s))
        .chain(
            capture
                .text_spans
                .iter()
                .map(|s| ((s.slot, s.base, true), *s)),
        )
        .collect();
    let mut out = vec![Saved::default(); slots.len()];
    for (slot, vars) in slots.iter().enumerate() {
        let (Ok(at), Some(dst)) = (u8::try_from(slot), out.get_mut(slot)) else {
            continue;
        };
        for var in &vars.keep {
            let Some(base) = usize::try_from(var.base).ok() else {
                continue;
            };
            let Some(span) = spans
                .get(&(at, base, var.text))
                .filter(|s| s.read && usize::try_from(var.len).ok() == Some(s.len))
            else {
                continue;
            };
            let range = span.to..span.to + span.len;
            if var.text {
                for (n, text) in capture.texts.get(range).unwrap_or(&[]).iter().enumerate() {
                    if let Ok(cell) = u32::try_from(base + n) {
                        dst.texts.push((cell, *text));
                    }
                }
            } else {
                for (n, &value) in capture.values.get(range).unwrap_or(&[]).iter().enumerate() {
                    if let Ok(cell) = u32::try_from(base + n) {
                        dst.ints.push((cell, value));
                    }
                }
            }
        }
        dst.ints.sort_by_key(|&(cell, _)| cell);
        dst.texts.sort_by_key(|&(cell, _)| cell);
    }
    out
}

fn numbers_entry(name: &str, cells: &[i64], real: bool) -> String {
    use std::fmt::Write as _;
    let mut entry = String::with_capacity(name.len() + cells.len() * 4);
    entry.push_str(name);
    for &cell in cells {
        let _ = if real {
            write!(entry, " {}", f64::from_bits(cell.cast_unsigned()))
        } else {
            write!(entry, " {}", cell as i32)
        };
    }
    entry
}

fn lua_saved(out: &mut [Vec<String>], slots: &[Vars], capture: &Capture) {
    let read: HashMap<(u8, u32), Option<f64>> = capture
        .widgets
        .iter()
        .copied()
        .zip(capture.widget_values.iter().copied())
        .collect();
    for (slot, vars) in slots.iter().enumerate() {
        let (Ok(slot), Some(entries)) = (u8::try_from(slot), out.get_mut(vars.script)) else {
            continue;
        };
        let mut by_name: HashMap<String, usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(n, e)| Some((e.split_once('=')?.0.to_owned(), n)))
            .collect();
        let state = capture
            .states
            .iter()
            .find(|s| s.0 == slot)
            .and_then(|(_, room, len)| std::str::from_utf8(room.get(..(*len)?)?).ok())
            .map(|s| {
                (
                    kontra_lua::STATE.into(),
                    format!("{}={s}", kontra_lua::STATE),
                )
            });
        let values = vars.widgets.iter().filter_map(|(name, n)| {
            let value = read.get(&(slot, *n)).copied().flatten()?;
            Some((name.to_string(), format!("{name}={value}")))
        });
        for (name, entry) in values.chain(state) {
            upsert_entry(entries, &mut by_name, name, entry);
        }
    }
}

fn bare(name: &str) -> String {
    name.trim_start_matches(['$', '%', '~', '?', '@', '!'])
        .to_ascii_lowercase()
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lua_pages_persistent_widgets_save_as_name_equals_value() {
        let page = kontra_lua::compile(
            r#"Knob{"Air", 64, 0, 127} Knob{"Temp", 1, persistent=false}
               OnOffButton{"Hold", false} Label{"Says"}"#,
            &[],
            &[],
        )
        .unwrap()
        .ui;
        let vars = Vars::lua(0, &page);
        assert_eq!(vars.widgets, [("Air".into(), 0), ("Hold".into(), 2)]);
        let mut capture = Capture::new(0, 0, std::slice::from_ref(&vars));
        capture.widget_values = [Some(100.), Some(1.)].into();
        let state = br#"{["ccVel"]=100,}"#;
        let (_, room, len) = &mut capture.states[0];
        room[..state.len()].copy_from_slice(state);
        *len = Some(state.len());
        let loaded = vec![vec!["Air=64".to_owned(), "Other=3".to_owned()]];
        let out = saved(&loaded, std::slice::from_ref(&vars), &capture);
        let state = r#"__state={["ccVel"]=100,}"#;
        assert_eq!(out, [vec!["Air=100", "Other=3", "Hold=1", state]]);
    }

    /// Non-snapshot scalar runtime state is captured for a type-1 native
    /// recall rebuild but never written into a preset or project.
    #[cfg(feature = "compat")]
    #[test]
    fn scalar_runtime_state_is_kept_for_recall_but_not_saved() {
        let script = kontra_ksp::compile(
            "on init
                declare $kept
                make_persistent($kept)
                declare $runtime
            end on",
            &[],
        )
        .unwrap();
        let vars = Vars::of(0, &script);
        let names: Vec<_> = vars.vars.iter().map(|v| &*v.name).collect();
        let kept: Vec<_> = vars.keep.iter().map(|v| &*v.name).collect();
        assert_eq!(names, ["$kept"]);
        assert_eq!(kept, ["$runtime"]);
        let mut capture = Capture::new(0, 0, std::slice::from_ref(&vars));
        capture.spans.iter_mut().for_each(|s| s.read = true);
        let base = |name: &str| {
            vars.vars
                .iter()
                .chain(&vars.keep)
                .find(|v| &*v.name == name)
                .unwrap()
                .base
        };
        for (name, value) in [("$kept", 7), ("$runtime", 42)] {
            let span = capture
                .spans
                .iter()
                .find(|s| (s.base..s.base + s.len).contains(&(base(name) as usize)))
                .unwrap();
            let at = span.to + base(name) as usize - span.base;
            capture.values[at] = value;
        }
        let loaded = vec![vec!["$kept 1".to_owned()]];
        let out = saved(&loaded, std::slice::from_ref(&vars), &capture);
        assert_eq!(out, [vec!["$kept 7"]]);
        let runtime = transient_saved(std::slice::from_ref(&vars), &capture);
        assert_eq!(runtime[0].ints, [(base("$runtime"), 42)]);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn captured_values_replace_the_loaded_ones_in_kontakts_form() {
        let script = kontra_ksp::compile(
            "on init
                declare ui_knob $vol(0, 100, 1)
                declare ~tone
                declare %steps[3]
                declare $scratch
                declare @name
                make_persistent($vol)
                make_persistent(~tone)
                make_persistent(%steps)
                make_persistent(@name)
            end on",
            &[],
        )
        .unwrap();
        let vars = Vars::of(0, &script);
        let names: Vec<_> = vars.vars.iter().map(|v| &*v.name).collect();
        assert_eq!(names, ["$vol", "~tone", "%steps", "@name"]);
        assert!(vars.vars[0].control.is_some() && vars.vars[1].control.is_none());
        let mut capture = Capture::new(0, 0, std::slice::from_ref(&vars));
        let cell = |name: &str| vars.vars.iter().find(|v| &*v.name == name).unwrap().base;
        capture.spans.iter_mut().for_each(|s| s.read = true);
        capture.text_spans.iter_mut().for_each(|s| s.read = true);
        let set = |c: &mut Capture, cell: u32, v: i64| {
            let span = c
                .spans
                .iter()
                .find(|s| (s.base..s.base + s.len).contains(&(cell as usize)));
            let at = span.map(|s| s.to + cell as usize - s.base).unwrap();
            c.values[at] = v;
        };
        set(&mut capture, cell("$vol"), 37);
        set(&mut capture, cell("~tone"), 0.25f64.to_bits() as i64);
        for n in 0..3 {
            set(&mut capture, cell("%steps") + n, i64::from(n) - 1);
        }
        let at = capture
            .text_spans
            .iter()
            .find(|s| s.base == cell("@name") as usize);
        capture.texts[at.unwrap().to] = Text::from_str_cut("solo cello").0;
        let loaded = vec![vec!["$VOL 10".to_owned(), "@name strings".to_owned()]];
        let out = saved(&loaded, std::slice::from_ref(&vars), &capture);
        assert_eq!(
            out,
            [vec![
                "$vol 37",
                "@name solo cello",
                "~tone 0.25",
                "%steps -1 0 1"
            ]]
        );
        // What it writes restores to the same cells.
        let r = script.restore(&out[0]);
        assert!(r.ints.contains(&(cell("$vol"), 37)) && r.skipped.is_empty());
        assert_eq!(r.texts, [(cell("@name"), "solo cello".to_owned())]);
    }
}
