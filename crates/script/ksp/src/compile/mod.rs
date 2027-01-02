//! Resolution, type checking and code generation, straight from the syntax tree.

mod declare;
mod expr;

use std::borrow::Cow;
use std::collections::HashMap;

use kontra_vm::{Action, Cmp, Op, Program, Returns, Text};

use crate::builtins::{Arg, Builtin, Ret};
use crate::consts::{self, FIRST_UI_ID, SYMBOL_BASE};
use crate::parse::{Bin, Case, Declare, Expr, ExprKind, Item, Stmt, StmtKind, Storage, Un};
use crate::{
    Callback, CallbackKind, Cells, Control, ControlKind, Error, Persistence, Script, Span, Variable,
};

const MAX_ARRAY: u32 = 1_000_000;
/// Array fills longer than this run as a loop instead of unrolled stores.
const UNROLL: u32 = 16;

/// Zero-allocation ASCII-lowercase lookup in a lowercase-keyed map.
pub(super) fn get_ci<'a, V>(map: &'a HashMap<String, V>, name: &str) -> Option<&'a V> {
    if name.len() <= 128 && name.is_ascii() {
        let mut buf = [0u8; 128];
        if let Some(dst) = buf.get_mut(..name.len()) {
            for (d, &b) in dst.iter_mut().zip(name.as_bytes()) {
                *d = b.to_ascii_lowercase();
            }
            if let Ok(key) = std::str::from_utf8(dst) {
                return map.get(key);
            }
        }
    }
    map.get(&name.to_ascii_lowercase())
}

const CALLBACK_KINDS: &[(&str, CallbackKind)] = &[
    ("init", CallbackKind::Init),
    ("note", CallbackKind::Note),
    ("release", CallbackKind::Release),
    ("controller", CallbackKind::Controller),
    ("poly_at", CallbackKind::PolyAt),
    ("ui_control", CallbackKind::UiControl),
    ("ui_controls", CallbackKind::UiControls),
    ("ui_update", CallbackKind::UiUpdate),
    ("listener", CallbackKind::Listener),
    ("pgs_changed", CallbackKind::PgsChanged),
    // Kontakt 8 takes this older spelling of no other callback tried (`_note` is a syntax error).
    ("_pgs_changed", CallbackKind::PgsChanged),
    ("persistence_changed", CallbackKind::PersistenceChanged),
    ("async_complete", CallbackKind::AsyncComplete),
    ("rpn", CallbackKind::Rpn),
    ("nrpn", CallbackKind::Nrpn),
    ("note_controller", CallbackKind::NoteController),
    ("midi_in", CallbackKind::MidiIn),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Int,
    Real,
    Text,
    Bool,
}

impl Ty {
    fn name(self) -> &'static str {
        match self {
            Self::Int => "an integer",
            Self::Real => "a real",
            Self::Text => "a string",
            Self::Bool => "a condition",
        }
    }
}

enum Assignment<'e, 'a> {
    Set(&'e Expr<'a>),
    /// Read the target and apply IAdd or ISub with 1.
    Update(Op),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Value {
    Int(i32),
    Real(f64),
    Bool(bool),
}

impl Value {
    fn ty(self) -> Ty {
        match self {
            Self::Int(_) => Ty::Int,
            Self::Real(_) => Ty::Real,
            Self::Bool(_) => Ty::Bool,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Home {
    Cell(u32),
    Cells { base: u32, len: u32 },
    Text(u32),
    Texts { base: u32, len: u32 },
    Poly(u16),
    Const(Value),
}

impl Home {
    fn scalar_load(self) -> Option<Op> {
        match self {
            Self::Cell(n) => Some(Op::Load(n)),
            Self::Text(n) => Some(Op::TLoad(n)),
            Self::Poly(n) => Some(Op::LoadPoly(n)),
            _ => None,
        }
    }

    fn scalar_store(self) -> Option<Op> {
        match self {
            Self::Cell(n) => Some(Op::Store(n)),
            Self::Text(n) => Some(Op::TStore(n)),
            Self::Poly(n) => Some(Op::StorePoly(n)),
            _ => None,
        }
    }

    fn array_load(self) -> Option<Op> {
        match self {
            Self::Cells { base, len } => Some(Op::LoadAt { base, len }),
            Self::Texts { base, len } => Some(Op::TLoadAt { base, len }),
            _ => None,
        }
    }

    fn array_store(self) -> Option<Op> {
        match self {
            Self::Cells { base, len } => Some(Op::StoreAt { base, len }),
            Self::Texts { base, len } => Some(Op::TStoreAt { base, len }),
            _ => None,
        }
    }

    fn cell_span(self) -> (u32, u32, i32) {
        match self {
            Self::Cell(n) => (n, 1, 0),
            Self::Cells { base, len } => (base, len, 0),
            Self::Text(n) => (n, 1, 1),
            Self::Texts { base, len } => (base, len, 1),
            _ => (0, 0, 0),
        }
    }

    fn to_cells(self, ty: Ty) -> Cells {
        match self {
            Self::Cell(base) if ty == Ty::Real => Cells::Real { base, len: 1 },
            Self::Cell(base) => Cells::Int { base, len: 1 },
            Self::Cells { base, len } if ty == Ty::Real => Cells::Real { base, len },
            Self::Cells { base, len } => Cells::Int { base, len },
            Self::Text(base) => Cells::Text { base, len: 1 },
            Self::Texts { base, len } => Cells::Text { base, len },
            Self::Poly(n) => Cells::Poly(n),
            Self::Const(_) => Cells::Const,
        }
    }
}

/// The UI id of variable `v`: ids count every declaration from [`FIRST_UI_ID`].
fn ui_id(v: usize) -> i32 {
    FIRST_UI_ID.saturating_add(i32::try_from(v).unwrap_or(i32::MAX))
}

fn lookup_str<T: Copy>(table: &[(&str, T)], key: &str) -> Option<T> {
    table.iter().find_map(|&(k, v)| (k == key).then_some(v))
}

fn cmp_op(op: Bin) -> Option<Cmp> {
    Some(match op {
        Bin::Eq => Cmp::Eq,
        Bin::Ne => Cmp::Ne,
        Bin::Lt => Cmp::Lt,
        Bin::Gt => Cmp::Gt,
        Bin::Le => Cmp::Le,
        Bin::Ge => Cmp::Ge,
        _ => return None,
    })
}

struct Var {
    name: Box<str>,
    /// Where it is declared: Kontakt compiles in one pass, so a use earlier in
    /// the text is an error (conformance `fn_before_init_later_var`,
    /// `order_note_before_init`).
    at: u32,
    ty: Ty,
    home: Home,
    control: Option<u32>,
    persistence: Persistence,
}

impl Var {
    fn array(&self) -> Option<(u32, u32)> {
        match self.home {
            Home::Cells { base, len } | Home::Texts { base, len } => Some((base, len)),
            _ => None,
        }
    }
}

struct Function {
    span: Span,
    entry: Option<u32>,
    calls: Vec<usize>,
}

/// `view_names` are the `$`, `%` and `@` names of a script that loads a performance view:
/// those it never declares are the view's controls.
pub fn compile<'a>(
    items: &[Item<'a>],
    conditions: Vec<String>,
    view_names: &[(&'a str, Span, Option<ControlKind>, &'a [i32])],
) -> Result<Script, Error> {
    let mut c = Compiler::<'a>::default();
    for item in items {
        if let Item::Function { name, span, .. } = item {
            let key = name.to_ascii_lowercase();
            if c.function_names.contains_key(&key) {
                return Err(Error::new(
                    *span,
                    format!("function {name} is defined twice"),
                ));
            }
            c.function_names.insert(key, c.functions.len());
            c.functions.push(Function {
                span: *span,
                entry: None,
                calls: Vec::new(),
            });
        }
    }
    for item in items {
        let (Item::Callback { body, .. } | Item::Function { body, .. }) = item;
        c.declarations(body)?;
    }
    for &(name, span, kind, params) in view_names {
        c.view_control(name, span, kind, params)?;
    }
    let (mut callbacks, mut roots): (Vec<Callback>, Vec<Vec<usize>>) = (Vec::new(), Vec::new());
    for item in items {
        let entry = c.here();
        c.current = None;
        c.called.clear();
        match item {
            Item::Callback {
                name,
                span,
                arg,
                body,
            } => {
                let kind = lookup_str(CALLBACK_KINDS, name)
                    .ok_or_else(|| Error::new(*span, format!("unknown callback {name}")))?;
                let control = match (kind, arg) {
                    (CallbackKind::UiControl, Some((var, at))) => {
                        let v = c.lookup(var, *at)?;
                        Some(
                            c.vars
                                .get(v)
                                .and_then(|v| v.control)
                                .ok_or_else(|| Error::new(*at, "not a UI control"))?,
                        )
                    }
                    (CallbackKind::UiControl, None) => {
                        return Err(Error::new(*span, "ui_control needs a control"));
                    }
                    (_, Some((_, at))) => {
                        return Err(Error::new(*at, "this callback takes no argument"));
                    }
                    (_, None) => None,
                };
                // Kontakt compiles a callback defined twice (ANALOG STRINGS ships
                // several ui_control pairs); the later one replaces the earlier.
                c.callback = Some(kind);
                if kind == CallbackKind::Init {
                    c.declared_ranges();
                }
                c.block(body)?;
                c.callback = None;
                c.emit(Op::Exit);
                let callback = Callback {
                    kind,
                    control,
                    entry,
                };
                let called = std::mem::take(&mut c.called);
                let pos = callbacks
                    .iter()
                    .position(|cb| cb.kind == kind && cb.control == control);
                if let Some((cb, root)) =
                    pos.and_then(|at| Some((callbacks.get_mut(at)?, roots.get_mut(at)?)))
                {
                    *cb = callback;
                    *root = called;
                } else {
                    callbacks.push(callback);
                    roots.push(called);
                }
            }
            Item::Function { name, body, .. } => {
                let f = get_ci(&c.function_names, name).copied();
                c.current = f;
                c.block(body)?;
                c.current = None;
                c.emit(Op::Ret);
                if let Some(f) = f.and_then(|f| c.functions.get_mut(f)) {
                    f.entry = Some(entry);
                    f.calls = std::mem::take(&mut c.called);
                }
            }
        }
    }
    for &(at, f) in &c.fixups {
        let entry = c.functions.get(f).and_then(|f| f.entry).unwrap_or(0);
        if let Some(op) = c.code.get_mut(at) {
            *op = Op::Call(entry);
        }
    }
    let depths = call_depths(&c.functions)?;
    let max_depth = roots
        .iter()
        .flat_map(|calls| calls.iter().map(|&f| depths.get(f).copied().unwrap_or(0)))
        .max()
        .unwrap_or(0);
    c.file_arrays
        .retain(|&v| (c.vars.get(v as usize)).is_some_and(|v| v.persistence == Persistence::None));
    let variables = c
        .vars
        .iter()
        .map(|v| Variable {
            name: v.name.clone(),
            cells: v.home.to_cells(v.ty),
            persistence: v.persistence,
        })
        .collect();
    Ok(Script {
        program: Program {
            code: c.code,
            texts: c.texts,
            cells: c.cells as usize,
            text_cells: c.text_cells as usize,
            poly_cells: usize::from(c.poly),
            max_depth: max_depth + 1,
            max_stack: c.max_stack + 2,
        },
        callbacks,
        controls: c.controls,
        variables,
        symbols: c.symbols,
        conditions,
        shows: c.shows,
        picks: c.picks,
        file_arrays: c.file_arrays,
    })
}

/// Longest call chain below each function; recursion is an error (Kontakt rejects it).
fn call_depths(functions: &[Function]) -> Result<Vec<usize>, Error> {
    const UNSEEN: usize = usize::MAX;
    const VISITING: usize = usize::MAX - 1;
    fn visit(f: usize, functions: &[Function], depth: &mut [usize]) -> Result<usize, Error> {
        match depth.get(f).copied() {
            Some(VISITING) => {
                let span = functions.get(f).map_or_else(Span::default, |f| f.span);
                return Err(Error::new(span, "recursive function call"));
            }
            Some(UNSEEN) => {}
            Some(d) => return Ok(d),
            None => return Ok(0),
        }
        if let Some(d) = depth.get_mut(f) {
            *d = VISITING;
        }
        let mut deepest = 0;
        for &callee in functions.get(f).map_or(&[][..], |f| f.calls.as_slice()) {
            deepest = deepest.max(visit(callee, functions, depth)?);
        }
        if let Some(d) = depth.get_mut(f) {
            *d = deepest + 1;
        }
        Ok(deepest + 1)
    }
    let mut depth = vec![UNSEEN; functions.len()];
    for f in 0..functions.len() {
        visit(f, functions, &mut depth)?;
    }
    Ok(depth)
}

/// Element type and whether the name is an array, from its prefix.
fn prefix(name: &str) -> (Ty, bool) {
    match name.as_bytes().first() {
        Some(b'%') => (Ty::Int, true),
        Some(b'~') => (Ty::Real, false),
        Some(b'?') => (Ty::Real, true),
        Some(b'@') => (Ty::Text, false),
        Some(b'!') => (Ty::Text, true),
        _ => (Ty::Int, false),
    }
}

#[derive(Default)]
struct Compiler<'a> {
    code: Vec<Op>,
    texts: Vec<Text>,
    text_ids: HashMap<Cow<'a, str>, u32>,
    vars: Vec<Var>,
    /// Lowercase name → variable (KSP names are case-insensitive).
    names: HashMap<String, usize>,
    /// Declaration span start → variable.
    declared: HashMap<u32, usize>,
    function_names: HashMap<String, usize>,
    functions: Vec<Function>,
    /// `Call` instructions waiting for their function's entry.
    fixups: Vec<(usize, usize)>,
    current: Option<usize>,
    /// The callback whose own body compiles (None in a function).
    callback: Option<CallbackKind>,
    called: Vec<usize>,
    /// `continue` targets of the enclosing loops.
    loops: Vec<u32>,
    cells: u32,
    text_cells: u32,
    poly: u16,
    scratch_poly: Option<u16>,
    scratch_text: Option<u32>,
    depth: usize,
    text_depth: usize,
    max_stack: usize,
    controls: Vec<Control>,
    /// By control, which declaration parameters are constants (bit i: parameter i).
    constant_params: Vec<u32>,
    symbols: Vec<Box<str>>,
    symbol_ids: HashMap<&'a str, i32>,
    shows: Vec<(u32, u32)>,
    picks: Vec<(u32, u32)>,
    /// Variables `load_array_str` names in `on init`.
    file_arrays: Vec<u32>,
}

impl<'a> Compiler<'a> {
    // ---- Emission ----

    fn here(&self) -> u32 {
        self.code.len() as u32
    }

    fn emit(&mut self, op: Op) {
        let (ints, texts): (isize, isize) = match op {
            Op::Int(_) | Op::Real(_) | Op::Dup | Op::Load(_) | Op::LoadPoly(_) => (1, 0),
            Op::Text(_) | Op::TLoad(_) => (0, 1),
            Op::Pop
            | Op::Store(_)
            | Op::StorePoly(_)
            | Op::StorePolyDefault(_)
            | Op::JumpIfZero(_)
            | Op::Wait
            | Op::IAdd
            | Op::ISub
            | Op::IMul
            | Op::IDiv
            | Op::IMod
            | Op::IAnd
            | Op::IOr
            | Op::IXor
            | Op::IShl
            | Op::IShr
            | Op::FAdd
            | Op::FSub
            | Op::FMul
            | Op::FDiv
            | Op::FMod
            | Op::ICmp(_)
            | Op::FCmp(_) => (-1, 0),
            Op::StoreAt { .. } => (-2, 0),
            Op::TStore(_) | Op::TConcat => (0, -1),
            Op::TLoadAt { .. } | Op::TFromInt | Op::TFromReal => (-1, 1),
            Op::TStoreAt { .. } => (-1, -1),
            Op::Host {
                ints,
                texts,
                returns,
                ..
            } => (
                isize::from(matches!(returns, Returns::Int | Returns::Real)) - ints as isize,
                isize::from(returns == Returns::Text) - texts as isize,
            ),
            _ => (0, 0),
        };
        self.depth = self.depth.saturating_add_signed(ints);
        self.text_depth = self.text_depth.saturating_add_signed(texts);
        self.max_stack = self.max_stack.max(self.depth).max(self.text_depth);
        self.code.push(op);
    }

    fn emit_all(&mut self, ops: impl IntoIterator<Item = Op>) {
        ops.into_iter().for_each(|op| self.emit(op));
    }

    /// Emits a `for i in from..len` bytecode loop using `load_i`/`store_i` as the counter.
    fn emit_counted_loop(
        &mut self,
        load_i: Op,
        store_i: Op,
        from: i32,
        len: i32,
        checked: bool,
        body: impl FnOnce(&mut Self),
    ) {
        self.emit_all([Op::Int(from), store_i]);
        let top = self.here();
        if checked {
            self.emit(Op::LoopCheck { exit: 0 });
        }
        self.emit_all([load_i, Op::Int(len), Op::ICmp(Cmp::Lt)]);
        let leave = self.here();
        self.emit(Op::JumpIfZero(0));
        body(self);
        self.emit_all([load_i, Op::Int(1), Op::IAdd, store_i, Op::Jump(top)]);
        let end = self.here();
        if checked {
            self.emit(Op::LoopExit);
            self.patch(top, end);
        }
        self.patch(leave, end);
    }

    fn patch(&mut self, at: u32, target: u32) {
        if let Some(Op::Jump(t) | Op::JumpIfZero(t) | Op::LoopCheck { exit: t }) =
            self.code.get_mut(at as usize)
        {
            *t = target;
        }
    }

    fn text(&mut self, s: impl Into<Cow<'a, str>>) -> u32 {
        let s = s.into();
        if let Some(&id) = self.text_ids.get(s.as_ref()) {
            return id;
        }
        let id = self.texts.len() as u32;
        self.texts.push(Text::from_str_cut(s.as_ref()).0);
        self.text_ids.insert(s, id);
        id
    }

    fn symbol(&mut self, name: &'a str) -> i32 {
        if let Some(&id) = self.symbol_ids.get(name) {
            return id;
        }
        let id = SYMBOL_BASE + self.symbols.len() as i32;
        self.symbols.push(name.into());
        self.symbol_ids.insert(name, id);
        id
    }

    fn constant(&mut self, v: Value) -> Ty {
        self.emit(match v {
            Value::Int(n) => Op::Int(n),
            Value::Real(n) => Op::Real(n),
            Value::Bool(b) => Op::Int(i32::from(b)),
        });
        v.ty()
    }

    fn scratch_poly(&mut self) -> u16 {
        *self.scratch_poly.get_or_insert_with(|| {
            let n = self.poly;
            self.poly += 1;
            n
        })
    }

    fn expr_as(&mut self, e: &Expr<'a>, want: Ty) -> Result<(), Error> {
        self.expr_as_at(e, want, e.span)
    }

    fn expr_as_at(&mut self, e: &Expr<'a>, want: Ty, span: Span) -> Result<(), Error> {
        let got = self.expr(e)?;
        self.convert(got, want, span)
    }

    // ---- Names ----

    fn lookup(&self, name: &str, span: Span) -> Result<usize, Error> {
        let v = get_ci(&self.names, name)
            .copied()
            .ok_or_else(|| Error::new(span, format!("{name} is not declared")))?;
        if self.vars.get(v).is_some_and(|var| var.at > span.start) {
            return Err(Error::new(
                span,
                format!("{name} is used before it is declared"),
            ));
        }
        Ok(v)
    }

    /// `(picture, control)` when `args` set one of `pars` of a literal
    /// `get_ui_id($picture)` from a value reading exactly one control,
    /// unindexed or as an index (Script::shows, Script::names).
    fn binding(&self, args: &[Expr<'a>], pars: &[&str]) -> Option<(u32, u32)> {
        let [id, par, value] = args else { return None };
        let ExprKind::Call(f, of) = &id.kind else {
            return None;
        };
        let [
            Expr {
                kind: ExprKind::Var(picture, None),
                ..
            },
        ] = of.as_slice()
        else {
            return None;
        };
        let ExprKind::Var(par, None) = &par.kind else {
            return None;
        };
        let par = par.trim_start_matches('$');
        if !f.eq_ignore_ascii_case("get_ui_id") || !pars.iter().any(|m| m.eq_ignore_ascii_case(par))
        {
            return None;
        }
        let mut read = Vec::new();
        reads(value, &mut read);
        let mut controls = read.iter().filter_map(|n| {
            let v = *get_ci(&self.names, n)?;
            self.vars.get(v)?.control.map(|_| v)
        });
        let control = controls.next()?;
        let picture = *get_ci(&self.names, picture)?;
        (controls.all(|c| c == control) && control != picture)
            .then_some((picture as u32, control as u32))
    }

    fn var(&self, v: usize) -> Result<&Var, Error> {
        self.vars
            .get(v)
            .ok_or_else(|| Error::new(Span::default(), "bad variable"))
    }

    // ---- Statements ----

    fn block(&mut self, body: &[Stmt<'a>]) -> Result<(), Error> {
        body.iter().try_for_each(|s| self.statement(s))
    }

    fn statement(&mut self, s: &Stmt<'a>) -> Result<(), Error> {
        match &s.kind {
            StmtKind::Declare(d) => self.declaration(d),
            StmtKind::Assign(target, value) => self.assign(target, Assignment::Set(value)),
            // Kontakt rejects `call` in on init however the function is written
            // or placed, and takes it in on note (conformance `call_init_*`, `call_note_after`).
            StmtKind::Call(_) if self.callback == Some(CallbackKind::Init) => {
                Err(Error::new(s.span, "call is not allowed in on init"))
            }
            StmtKind::Call(name) => self.call(name, s.span),
            StmtKind::Command(name, args) => {
                // A function is called with `call`: Kontakt rejects a bare `name`.
                let b = Builtin::from_name(name)
                    .ok_or_else(|| Error::new(s.span, format!("unknown command {name}")))?;
                const MOVES: &[&str] = &[
                    "CONTROL_PAR_PICTURE_STATE",
                    "CONTROL_PAR_POS_X",
                    "CONTROL_PAR_POS_Y",
                ];
                let bound = match b {
                    Builtin::SetControlPar => self.binding(args, MOVES).map(|p| (p, false)),
                    Builtin::SetControlParStr => self
                        .binding(args, &["CONTROL_PAR_PICTURE"])
                        .map(|p| (p, true)),
                    _ => None,
                };
                if let Some((pair, picked)) = bound {
                    let list = if picked {
                        &mut self.picks
                    } else {
                        &mut self.shows
                    };
                    if !list.contains(&pair) {
                        list.push(pair);
                    }
                }
                match self.builtin(b, args, s.span)? {
                    None => {}
                    Some(Ty::Text) => {
                        let t = match self.scratch_text {
                            Some(t) => t,
                            None => {
                                let t = Self::cells(&mut self.text_cells, 1, s.span)?;
                                self.scratch_text = Some(t);
                                t
                            }
                        };
                        self.emit(Op::TStore(t));
                    }
                    Some(_) => self.emit(Op::Pop),
                }
                Ok(())
            }
            StmtKind::If(cond, yes, no) => {
                self.condition(cond)?;
                let skip = self.here();
                self.emit(Op::JumpIfZero(0));
                self.block(yes)?;
                if no.is_empty() {
                    self.patch(skip, self.here());
                } else {
                    let over = self.here();
                    self.emit(Op::Jump(0));
                    self.patch(skip, self.here());
                    self.block(no)?;
                    self.patch(over, self.here());
                }
                Ok(())
            }
            StmtKind::While(cond, body) => {
                let top = self.here();
                self.emit(Op::LoopCheck { exit: 0 });
                self.condition(cond)?;
                let leave = self.here();
                self.emit(Op::JumpIfZero(0));
                self.loops.push(top);
                self.block(body)?;
                self.loops.pop();
                self.emit(Op::Jump(top));
                let end = self.here();
                self.emit(Op::LoopExit);
                self.patch(top, end);
                self.patch(leave, end);
                Ok(())
            }
            StmtKind::Select(value, cases) => self.select(value, cases),
        }
    }

    fn call(&mut self, name: &str, span: Span) -> Result<(), Error> {
        let f = get_ci(&self.function_names, name)
            .copied()
            .ok_or_else(|| Error::new(span, format!("unknown function {name}")))?;
        // "The function has to be declared before it is called" (KSP manual).
        if self
            .functions
            .get(f)
            .is_some_and(|f| f.span.start > span.start)
        {
            return Err(Error::new(
                span,
                format!("{name} is called before it is defined"),
            ));
        }
        self.fixups.push((self.code.len(), f));
        if !self.called.contains(&f) {
            self.called.push(f);
        }
        self.emit(Op::Call(0));
        Ok(())
    }

    /// The selector stays on the stack while cases are tested and is popped
    /// before the chosen case runs.
    fn select(&mut self, value: &Expr<'a>, cases: &[Case<'a>]) -> Result<(), Error> {
        self.expr_as(value, Ty::Int)?;
        let base = self.depth;
        let mut ends = Vec::with_capacity(cases.len());
        for case in cases {
            self.depth = base;
            let mut misses = Vec::with_capacity(2);
            self.emit(Op::Dup);
            self.expr_as(&case.low, Ty::Int)?;
            if let Some(high) = &case.high {
                self.emit(Op::ICmp(Cmp::Ge));
                misses.push(self.here());
                self.emit_all([Op::JumpIfZero(0), Op::Dup]);
                self.expr_as(high, Ty::Int)?;
                self.emit(Op::ICmp(Cmp::Le));
            } else {
                self.emit(Op::ICmp(Cmp::Eq));
            }
            misses.push(self.here());
            self.emit_all([Op::JumpIfZero(0), Op::Pop]);
            self.block(&case.body)?;
            ends.push(self.here());
            self.emit(Op::Jump(0));
            let next = self.here();
            misses.into_iter().for_each(|m| self.patch(m, next));
        }
        self.depth = base;
        self.emit(Op::Pop);
        let end = self.here();
        ends.into_iter().for_each(|at| self.patch(at, end));
        Ok(())
    }

    fn assign(&mut self, target: &Expr<'a>, rhs: Assignment<'_, 'a>) -> Result<(), Error> {
        let ExprKind::Var(name, index) = &target.kind else {
            return Err(Error::new(target.span, "expected a variable"));
        };
        // For inc/dec the index is already on the stack for the store.
        // Read through a copy so even random() selects just one element.
        let Ok(v) = self.lookup(name, target.span) else {
            let (read, write) = match (Builtin::from_name(name), index) {
                (Some(Builtin::Cc), Some(i)) => {
                    self.expr_as(i, Ty::Int)?;
                    (Action::Cc, Action::SetController)
                }
                (Some(Builtin::EventVelocity), None) => {
                    self.host(Action::EventId, 0, 0, Returns::Int);
                    (Action::EventVelocity, Action::ChangeVelo)
                }
                (Some(_), _) => {
                    return Err(Error::new(target.span, format!("{name} is read-only")));
                }
                (None, _) if self.named_constant(name).is_some() => {
                    return Err(Error::new(target.span, format!("{name} is read-only")));
                }
                _ => return Err(Error::new(target.span, format!("{name} is not declared"))),
            };
            match rhs {
                Assignment::Set(value) => self.expr_as(value, Ty::Int)?,
                Assignment::Update(op) => {
                    if index.is_some() {
                        self.emit(Op::Dup);
                    }
                    self.host(read, usize::from(index.is_some()), 0, Returns::Int);
                    self.emit_all([Op::Int(1), op]);
                }
            }
            self.host(write, 2, 0, Returns::Nothing);
            return Ok(());
        };
        let var = self.var(v)?;
        let (ty, home) = (var.ty, var.home);
        let (load, store) = match (home, index) {
            (Home::Const(_), _) => {
                return Err(Error::new(target.span, format!("{name} is a constant")));
            }
            (h, Some(i)) if let (Some(load), Some(store)) = (h.array_load(), h.array_store()) => {
                self.expr_as(i, Ty::Int)?;
                (load, store)
            }
            (_, Some(i)) => return Err(Error::new(i.span, format!("{name} is not an array"))),
            (h, None) if let (Some(load), Some(store)) = (h.scalar_load(), h.scalar_store()) => {
                (load, store)
            }
            (_, None) => return Err(Error::new(target.span, "an array needs an index")),
        };
        match rhs {
            Assignment::Set(value) => {
                let got = self.expr(value)?;
                self.stored(got, ty, value.span)?;
            }
            Assignment::Update(op) => {
                if ty != Ty::Int {
                    return Err(Error::new(target.span, "expected an integer variable"));
                }
                if index.is_some() {
                    self.emit(Op::Dup);
                }
                self.emit_all([load, Op::Int(1), op]);
            }
        }
        self.emit(store);
        Ok(())
    }

    /// [`Self::convert`] for an assignment: Kontakt rejects `$x := ($t = 1)`.
    fn stored(&mut self, got: Ty, ty: Ty, span: Span) -> Result<(), Error> {
        if (got, ty) == (Ty::Bool, Ty::Int) {
            return Err(Error::new(
                span,
                "a boolean cannot be assigned to an integer",
            ));
        }
        self.convert(got, ty, span)
    }

    fn store_scalar(&mut self, home: Home) {
        if let Some(op) = home.scalar_store() {
            self.emit(op);
        }
    }
}

fn int_literal(n: u64, span: Span) -> Result<i32, Error> {
    u32::try_from(n)
        .map(|n| n as i32)
        .map_err(|_| Error::new(span, "integer out of range"))
}

/// The unindexed variables `e` reads; an indexed array element is not a
/// control's value.
fn reads<'a>(e: &Expr<'a>, out: &mut Vec<&'a str>) {
    match &e.kind {
        ExprKind::Var(name, None) => out.push(name),
        ExprKind::Var(_, Some(i)) | ExprKind::Unary(_, i) => reads(i, out),
        ExprKind::Call(_, args) => args.iter().for_each(|a| reads(a, out)),
        ExprKind::Binary(_, a, b) => {
            reads(a, out);
            reads(b, out);
        }
        ExprKind::Int(_) | ExprKind::Real(_) | ExprKind::Str(_) | ExprKind::Word(_) => {}
    }
}
