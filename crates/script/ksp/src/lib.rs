//! KSP front end: Kontakt script source → a [`kontra_vm::Program`] plus what
//! the engine needs to run it (callbacks, UI controls, variables, symbols).
//!
//! The pipeline is lexer → condition preprocessor → parser → one compiler pass.
//! Builtins that are not lowered to bytecode become [`kontra_vm::Action`]s,
//! the front-end-neutral vocabulary the engine implements.

mod builtins;
mod compile;
mod consts;
#[cfg(test)]
mod fused;
mod lex;
mod parse;
mod persist;

use std::fmt;

pub use builtins::{Arg, Builtin, Ret, Sig};
pub use consts::{FIRST_UI_ID, SYMBOL_BASE, int as constant};
use kontra_vm::Program;
pub use persist::{Restore, named, restore};

/// Compiles a script. `conditions` are the `SET_CONDITION` symbols already set
/// (Kontakt's system-script switches). Its code runs fused ([`kontra_vm::fuse`]).
pub fn compile(source: &str, conditions: &[&str]) -> Result<Script, Error> {
    compile_with_view(source, conditions, &[])
}

/// [`compile`] for a script whose performance view has the controls `view`
/// (names with their type marks, kinds and declaration parameters, in the
/// view's order). A script that loads a view uses its controls by name without
/// declaring them; they are declared in the view's order, so their UI ids follow one another as
/// Kontakt's do (Conflux reaches macro `k` as `get_ui_id($Footer__Macro__1)
/// + k`). Names the view does not list are declared where first used.
pub fn compile_with_view<'a>(
    source: &'a str,
    conditions: &[&str],
    view: &[(&'a str, ControlKind, &'a [i32])],
) -> Result<Script, Error> {
    let mut script = compile_plain(source, conditions, view)?;
    script.program.code = kontra_vm::fuse(&script.program.code);
    Ok(script)
}

/// [`compile_with_view`] without fusing: one plain op per step.
fn compile_plain<'a>(
    source: &'a str,
    conditions: &[&str],
    view: &[(&'a str, ControlKind, &'a [i32])],
) -> Result<Script, Error> {
    let mut tokens = lex::lex(source).map_err(|e| e.at_stage("lex"))?;
    let mut set = conditions.iter().map(|&c| c.to_owned()).collect();
    lex::preprocess(&mut tokens, &mut set).map_err(|e| e.at_stage("preprocess"))?;
    let items = parse::parse(&tokens).map_err(|e| e.at_stage("parse"))?;
    let views = tokens.iter().any(
        |t| matches!(t.tok, lex::Tok::Word(w) if w.eq_ignore_ascii_case("load_performance_view")),
    );
    let listed = (view.iter().filter(|_| views))
        .map(|&(v, kind, params)| (v, Span::default(), Some(kind), params));
    let used = tokens.iter().filter_map(|t| match t.tok {
        lex::Tok::Var(v) if views && v.starts_with(['$', '%', '@', '?']) => {
            Some((v, t.span, None, &[][..]))
        }
        _ => None,
    });
    let view_names = listed.chain(used).collect::<Vec<_>>();
    compile::compile(&items, set, &view_names)
}

/// A compiled script. Immutable; one per loaded script slot.
#[derive(Debug)]
pub struct Script {
    pub program: Program,
    pub callbacks: Vec<Callback>,
    /// UI controls in declaration order. Every variable `n` has UI id
    /// `FIRST_UI_ID + n`; a control's is its variable's.
    pub controls: Vec<Control>,
    pub variables: Vec<Variable>,
    /// Catalog names used by identity; symbol `n` has value `SYMBOL_BASE + n`.
    pub symbols: Vec<Box<str>>,
    /// Conditions set when the source ends.
    pub conditions: Vec<String>,
    /// `(picture, control)` variables where the script sets the picture's
    /// frame or position from the control's value alone:
    /// `set_control_par(get_ui_id($picture), $CONTROL_PAR_PICTURE_STATE, 179 * $control / 1000000)`.
    pub shows: Vec<(u32, u32)>,
    /// `(picture, control)` variables where the script picks the picture's
    /// file by the control's value alone:
    /// `set_control_par_str(get_ui_id($name), $CONTROL_PAR_PICTURE, "label_" & $menu)`.
    pub picks: Vec<(u32, u32)>,
    /// Variables `load_array_str` fills in `on init` that are not persistent:
    /// their file is their only source, so [`Script::restore`] leaves out
    /// values an older save holds for them.
    pub file_arrays: Vec<u32>,
}

impl Script {
    /// The entry of a callback.
    #[must_use]
    pub fn callback(&self, kind: CallbackKind, control: Option<u32>) -> Option<u32> {
        self.callbacks
            .iter()
            .find(|c| c.kind == kind && c.control == control)
            .map(|c| c.entry)
    }

    /// The name a symbol value stands for.
    #[must_use]
    pub fn symbol(&self, value: i32) -> Option<&str> {
        let n = usize::try_from(value.checked_sub(SYMBOL_BASE)?).ok()?;
        self.symbols.get(n).map(|s| &**s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallbackKind {
    Init,
    Note,
    Release,
    Controller,
    PolyAt,
    UiControl,
    UiControls,
    UiUpdate,
    Listener,
    PgsChanged,
    PersistenceChanged,
    AsyncComplete,
    Rpn,
    Nrpn,
    NoteController,
    MidiIn,
}

impl CallbackKind {
    /// Every callback, for coverage reports.
    pub const ALL: [Self; 16] = [
        Self::Init,
        Self::Note,
        Self::Release,
        Self::Controller,
        Self::PolyAt,
        Self::UiControl,
        Self::UiControls,
        Self::UiUpdate,
        Self::Listener,
        Self::PgsChanged,
        Self::PersistenceChanged,
        Self::AsyncComplete,
        Self::Rpn,
        Self::Nrpn,
        Self::NoteController,
        Self::MidiIn,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Callback {
    pub kind: CallbackKind,
    /// The control of an `on ui_control`.
    pub control: Option<u32>,
    pub entry: u32,
}

/// A UI control type, numbered as `$NI_CONTROL_TYPE_*` (what
/// `$CONTROL_PAR_TYPE` reads).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ControlKind {
    Button = 1,
    Knob,
    Menu,
    ValueEdit,
    Label,
    Table,
    Waveform,
    Wavetable,
    Slider,
    TextEdit,
    FileSelector,
    Switch,
    Xy,
    LevelMeter,
    MouseArea,
    Panel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub kind: ControlKind,
    /// The variable holding its value.
    pub variable: u32,
    /// Declaration parameters (range, size); 0 where set at run time.
    pub params: Vec<i32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variable {
    pub name: Box<str>,
    pub cells: Cells,
    pub persistence: Persistence,
}

/// Where a variable lives in the [`kontra_vm::Instance`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cells {
    Int {
        base: u32,
        len: u32,
    },
    Real {
        base: u32,
        len: u32,
    },
    Text {
        base: u32,
        len: u32,
    },
    /// Per-callback cell.
    Poly(u16),
    /// Folded at compile time.
    Const,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Persistence {
    None,
    /// Saved with the instrument and snapshots.
    Snapshot,
    /// Saved with the instrument only.
    Instrument,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    fn new(start: usize, end: usize) -> Self {
        let at = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Self {
            start: at(start),
            end: at(end),
        }
    }

    fn to(self, other: Self) -> Self {
        Self {
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }
}

/// A compile error at a source span.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    /// First failing step in the front end.
    pub stage: &'static str,
    pub span: Span,
    pub message: String,
}

impl Error {
    fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            stage: "compile",
            span,
            message: message.into(),
        }
    }

    fn at_stage(mut self, stage: &'static str) -> Self {
        self.stage = stage;
        self
    }

    /// 1-based line and byte column of the error in `source`.
    #[must_use]
    pub fn line_column(&self, source: &str) -> (usize, usize) {
        let before = source.get(..self.span.start as usize).unwrap_or(source);
        let line = before.matches('\n').count() + 1;
        let column = before.len() - before.rfind('\n').map_or(0, |n| n + 1) + 1;
        (line, column)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at byte {})", self.message, self.span.start)
    }
}

impl std::error::Error for Error {}
