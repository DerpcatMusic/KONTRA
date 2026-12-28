//! Declarations and the constant folding their sizes and values need.

use super::*;

const RANGE_PARS: [&str; 2] = ["$CONTROL_PAR_MIN_VALUE", "$CONTROL_PAR_MAX_VALUE"];

const CONTROL_KINDS: &[(&str, ControlKind)] = &[
    ("ui_button", ControlKind::Button),
    ("ui_knob", ControlKind::Knob),
    ("ui_menu", ControlKind::Menu),
    ("ui_value_edit", ControlKind::ValueEdit),
    ("ui_label", ControlKind::Label),
    ("ui_table", ControlKind::Table),
    ("ui_waveform", ControlKind::Waveform),
    ("ui_wavetable", ControlKind::Wavetable),
    ("ui_slider", ControlKind::Slider),
    ("ui_text_edit", ControlKind::TextEdit),
    ("ui_file_selector", ControlKind::FileSelector),
    ("ui_switch", ControlKind::Switch),
    ("ui_xy", ControlKind::Xy),
    ("ui_level_meter", ControlKind::LevelMeter),
    ("ui_mouse_area", ControlKind::MouseArea),
    ("ui_panel", ControlKind::Panel),
];

/// A builtin folded at compile time, and the function it folds with.
type UnaryFold = (Builtin, fn(f64) -> f64);

const REAL_UNARY_FOLDS: &[UnaryFold] = &[
    (Builtin::Abs, f64::abs),
    (Builtin::Sqrt, f64::sqrt),
    (Builtin::Cbrt, f64::cbrt),
    (Builtin::Exp, f64::exp),
    (Builtin::Exp2, f64::exp2),
    (Builtin::Log, f64::ln),
    (Builtin::Log2, f64::log2),
    (Builtin::Log10, f64::log10),
    (Builtin::Sin, f64::sin),
    (Builtin::Cos, f64::cos),
    (Builtin::Tan, f64::tan),
    (Builtin::Asin, f64::asin),
    (Builtin::Acos, f64::acos),
    (Builtin::Atan, f64::atan),
    (Builtin::Floor, f64::floor),
    (Builtin::Ceil, f64::ceil),
    (Builtin::Round, f64::round),
];

impl<'a> Compiler<'a> {
    // ---- Declarations ----

    pub(super) fn cells(counter: &mut u32, len: u32, span: Span) -> Result<u32, Error> {
        let base = *counter;
        *counter = base
            .checked_add(len)
            .filter(|&n| n < u32::MAX / 2)
            .ok_or_else(|| Error::new(span, "too many variables"))?;
        Ok(base)
    }

    pub(super) fn declarations(&mut self, body: &[Stmt<'a>]) -> Result<(), Error> {
        for s in body {
            match &s.kind {
                StmtKind::Declare(d) => self.declare(d)?,
                StmtKind::If(_, yes, no) => {
                    self.declarations(yes)?;
                    self.declarations(no)?;
                }
                StmtKind::While(_, body) => self.declarations(body)?,
                StmtKind::Select(_, cases) => {
                    cases.iter().try_for_each(|c| self.declarations(&c.body))?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn declare(&mut self, d: &Declare<'a>) -> Result<(), Error> {
        let span = d.span;
        let key = d.name.to_ascii_lowercase();
        if self.names.contains_key(&key) {
            return Err(Error::new(span, format!("{} is declared twice", d.name)));
        }
        // A name Kontakt defines is refused here; harvested catalog names are not definitions.
        if Builtin::from_name(d.name).is_some()
            || consts::int(d.name).is_some()
            || consts::real(d.name).is_some()
        {
            return Err(Error::new(span, format!("{} is a reserved name", d.name)));
        }
        let (ty, array) = prefix(d.name);
        let len = match (&d.size, array) {
            (Some(size), true) => {
                let n = self.fold_int(size)?;
                Some(
                    u32::try_from(n)
                        .ok()
                        .filter(|n| (1..=MAX_ARRAY).contains(n))
                        .ok_or_else(|| Error::new(size.span, "array size must be 1 to 1000000"))?,
                )
            }
            (None, true) => return Err(Error::new(span, "an array needs a size")),
            (Some(size), false) => return Err(Error::new(size.span, "only arrays take a size")),
            (None, false) => None,
        };
        let persistence = match d.storage {
            Storage::Persistent => Persistence::Snapshot,
            Storage::InstrumentPersistent => Persistence::Instrument,
            _ => Persistence::None,
        };
        let home = match (d.storage, len, ty) {
            (Storage::Const, None, _) => {
                let [init] = d.init.as_slice() else {
                    return Err(Error::new(span, "a constant needs one value"));
                };
                let value = self.fold(init)?;
                if value.ty() != ty && !(ty == Ty::Int && value.ty() == Ty::Bool) {
                    return Err(Error::new(init.span, format!("expected {}", ty.name())));
                }
                Home::Const(value)
            }
            (Storage::Const, Some(_), _) => {
                return Err(Error::new(span, "constants cannot be arrays"));
            }
            (Storage::Polyphonic, None, Ty::Int | Ty::Real) => {
                let n = self.poly;
                self.poly = n
                    .checked_add(1)
                    .ok_or_else(|| Error::new(span, "too many polyphonic variables"))?;
                Home::Poly(n)
            }
            (Storage::Polyphonic, ..) => {
                return Err(Error::new(
                    span,
                    "polyphonic variables are integer or real scalars",
                ));
            }
            (_, None, Ty::Text) => Home::Text(Self::cells(&mut self.text_cells, 1, span)?),
            (_, None, _) => Home::Cell(Self::cells(&mut self.cells, 1, span)?),
            (_, Some(len), Ty::Text) => Home::Texts {
                base: Self::cells(&mut self.text_cells, len, span)?,
                len,
            },
            (_, Some(len), _) => Home::Cells {
                base: Self::cells(&mut self.cells, len, span)?,
                len,
            },
        };
        let control = match d.ui {
            Some((word, at)) => {
                let kind = lookup_str(CONTROL_KINDS, word)
                    .ok_or_else(|| Error::new(at, format!("unknown declaration keyword {word}")))?;
                let expected = match kind {
                    ControlKind::Table => (Ty::Int, true),
                    ControlKind::Xy => (Ty::Real, true),
                    ControlKind::TextEdit => (Ty::Text, false),
                    _ => (Ty::Int, false),
                };
                if (ty, array) != expected || matches!(home, Home::Const(_) | Home::Poly(_)) {
                    return Err(Error::new(
                        span,
                        format!("{word} needs a different variable"),
                    ));
                }
                let mut params = Vec::with_capacity(d.params.len());
                let mut constant = 0;
                for (i, p) in d.params.iter().enumerate() {
                    let folded = self.fold_int(p).ok();
                    constant |= u32::from(folded.is_some()) << i.min(31);
                    params.push(folded.unwrap_or(0));
                }
                self.constant_params.push(constant);
                let index = self.controls.len() as u32;
                self.controls.push(Control {
                    kind,
                    variable: self.vars.len() as u32,
                    params,
                });
                Some(index)
            }
            None if !d.params.is_empty() => {
                return Err(Error::new(span, "only UI controls take parameters"));
            }
            None => None,
        };
        self.declared.insert(span.start, self.vars.len());
        self.names.insert(key, self.vars.len());
        self.vars.push(Var {
            name: d.name.into(),
            at: span.start,
            ty,
            home,
            control,
            persistence,
        });
        Ok(())
    }

    /// A control of the loaded performance view, declared on first sight.
    pub(super) fn view_control(
        &mut self,
        name: &'a str,
        span: Span,
        kind: Option<ControlKind>,
        params: &[i32],
    ) -> Result<(), Error> {
        let key = name.to_ascii_lowercase();
        if self.names.contains_key(&key)
            || Builtin::from_name(name).is_some()
            || self.named_constant(name).is_some()
            || consts::is_catalog(name)
        {
            return Ok(());
        }
        let (kind, ty, home) = match name.as_bytes().first() {
            Some(b'%') => {
                let len = params
                    .get(3)
                    .copied()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| (1..=MAX_ARRAY).contains(n))
                    .unwrap_or(128);
                (
                    ControlKind::Table,
                    Ty::Int,
                    Home::Cells {
                        base: Self::cells(&mut self.cells, len, span)?,
                        len,
                    },
                )
            }
            Some(b'?') => {
                let len = params
                    .first()
                    .copied()
                    .and_then(|n| u32::try_from(n).ok())
                    .and_then(|c| c.checked_mul(2))
                    .filter(|n| (2..=MAX_ARRAY).contains(n))
                    .unwrap_or(32);
                (
                    ControlKind::Xy,
                    Ty::Real,
                    Home::Cells {
                        base: Self::cells(&mut self.cells, len, span)?,
                        len,
                    },
                )
            }
            Some(b'@') => (
                ControlKind::TextEdit,
                Ty::Text,
                Home::Text(Self::cells(&mut self.text_cells, 1, span)?),
            ),
            _ => (
                kind.unwrap_or(ControlKind::Knob),
                Ty::Int,
                Home::Cell(Self::cells(&mut self.cells, 1, span)?),
            ),
        };
        let index = self.controls.len() as u32;
        self.constant_params.push(u32::MAX);
        self.controls.push(Control {
            kind,
            variable: self.vars.len() as u32,
            params: params.to_vec(),
        });
        self.names.insert(key, self.vars.len());
        self.vars.push(Var {
            name: name.into(),
            at: 0,
            ty,
            home,
            control: Some(index),
            persistence: Persistence::None,
        });
        Ok(())
    }

    /// The code a declaration runs where `on init` reaches it.
    pub(super) fn declaration(&mut self, d: &Declare<'a>) -> Result<(), Error> {
        let Some(var) = self
            .declared
            .get(&d.span.start)
            .and_then(|&v| self.vars.get(v))
        else {
            return Ok(());
        };
        let (ty, home, control) = (var.ty, var.home, var.control);
        if let Some(control) = control {
            self.control_params(d, control)?;
            // A knob, slider or value edit starts at its minimum.
            let is_ranged = self
                .controls
                .get(control as usize)
                .is_some_and(|c| ranged(c.kind));
            if let (true, Some(min), None) = (is_ranged, d.params.first(), d.init.first()) {
                self.expr_as(min, Ty::Int)?;
                self.store_scalar(home);
            }
        }
        match home {
            Home::Const(_) => {}
            Home::Poly(n) => {
                if d.list {
                    return Err(Error::new(d.span, "a scalar takes one value"));
                }
                if let Some(init) = d.init.first() {
                    if ty == Ty::Text {
                        return Err(Error::new(
                            init.span,
                            "a string is declared without a value",
                        ));
                    }
                    self.expr_as(init, ty)?;
                    self.emit(Op::StorePolyDefault(n));
                }
            }
            Home::Cell(_) | Home::Text(_) => {
                if d.list {
                    return Err(Error::new(d.span, "a scalar takes one value"));
                }
                if let Some(init) = d.init.first() {
                    if ty == Ty::Text {
                        return Err(Error::new(
                            init.span,
                            "a string is declared without a value",
                        ));
                    }
                    self.expr_as(init, ty)?;
                    self.store_scalar(home);
                }
            }
            Home::Cells { base, len } | Home::Texts { base, len } => {
                if d.init.is_empty() {
                    return Ok(());
                }
                if !d.list {
                    return Err(Error::new(d.span, "an array takes a list: := (a, b, ...)"));
                }
                if d.init.len() > len as usize {
                    return Err(Error::new(d.span, "more values than array elements"));
                }
                let text = ty == Ty::Text;
                let mut last_zero = false;
                for (i, init) in d.init.iter().enumerate() {
                    last_zero = matches!(init.kind, ExprKind::Int(0));
                    self.expr_as(init, ty)?;
                    self.emit(if text {
                        Op::TStore(base + i as u32)
                    } else {
                        Op::Store(base + i as u32)
                    });
                }
                // The last value repeats to the end (Kontakt).
                let given = d.init.len() as u32;
                if given < len && !(last_zero && !text) {
                    self.fill(base, len, given, text);
                }
            }
        }
        Ok(())
    }

    /// Copies element `from - 1` into `from..len`.
    pub(super) fn fill(&mut self, base: u32, len: u32, from: u32, text: bool) {
        let last = base + from - 1;
        let (load, store) = if text {
            (Op::TLoad(last), Op::TStoreAt { base, len })
        } else {
            (Op::Load(last), Op::StoreAt { base, len })
        };
        if len - from <= UNROLL {
            for i in from..len {
                self.emit_all([Op::Int(i as i32), load, store]);
            }
            return;
        }
        let i = self.scratch_poly();
        self.emit_counted_loop(
            Op::LoadPoly(i),
            Op::StorePoly(i),
            from as i32,
            len as i32,
            false,
            |c| {
                c.emit_all([Op::LoadPoly(i), load, store]);
            },
        );
    }

    /// Every knob, slider and value edit's constant range, set as `on init` starts.
    pub(super) fn declared_ranges(&mut self) {
        let bounds: Vec<(u32, usize, i32)> = self
            .controls
            .iter()
            .zip(&self.constant_params)
            .filter(|(c, _)| ranged(c.kind))
            .flat_map(|(c, &constant)| {
                c.params
                    .iter()
                    .take(2)
                    .enumerate()
                    .filter(move |&(i, _)| constant & (1 << i) != 0)
                    .map(|(i, &v)| (c.variable, i, v))
            })
            .collect();
        if bounds.is_empty() {
            return;
        }
        let pars = RANGE_PARS.map(|p| self.symbol(p));
        for (variable, par, value) in bounds {
            if let Some(&par) = pars.get(par) {
                self.emit_all([
                    Op::Int(ui_id(variable as usize)),
                    Op::Int(par),
                    Op::Int(value),
                ]);
                self.host(Action::SetControlPar, 3, 0, Returns::Nothing);
            }
        }
    }

    /// A knob, slider, value edit, or table whose range comes from variables
    /// (e.g. `$NUM_OUTPUT_CHANNELS`) gets it set where the declaration runs.
    pub(super) fn control_params(&mut self, d: &Declare<'a>, control: u32) -> Result<(), Error> {
        let kind = self.controls.get(control as usize).map(|c| c.kind);
        for (i, p) in d.params.iter().enumerate() {
            if self.fold_int(p).is_ok() {
                continue;
            }
            let par = match (kind, i) {
                (Some(k), _) if ranged(k) => RANGE_PARS.get(i).copied(),
                (Some(ControlKind::Table), 2) => Some("$CONTROL_PAR_MAX_VALUE"),
                _ => None,
            };
            let Some(par) = par else {
                return Err(Error::new(p.span, "expected a constant"));
            };
            let par = self.symbol(par);
            let variable = self
                .controls
                .get(control as usize)
                .map_or(0, |c| c.variable);
            self.emit_all([Op::Int(ui_id(variable as usize)), Op::Int(par)]);
            self.expr_as(p, Ty::Int)?;
            self.host(Action::SetControlPar, 3, 0, Returns::Nothing);
        }
        Ok(())
    }

    // ---- Constant folding (sizes, constants, UI parameters) ----

    pub(super) fn fold_int(&mut self, e: &Expr<'a>) -> Result<i32, Error> {
        match self.fold(e)? {
            Value::Int(n) => Ok(n),
            _ => Err(Error::new(e.span, "expected an integer constant")),
        }
    }

    pub(super) fn fold(&mut self, e: &Expr<'a>) -> Result<Value, Error> {
        let not_constant = || Error::new(e.span, "expected a constant");
        Ok(match &e.kind {
            ExprKind::Int(n) => Value::Int(int_literal(*n, e.span)?),
            ExprKind::Real(n) => Value::Real(*n),
            ExprKind::Var(name, None) => {
                // A declared variable wins over the catalog.
                if self.is_declared(name) {
                    self.declared_value(name).ok_or_else(not_constant)?
                } else if let Some(value) = self.named_constant(name) {
                    value
                } else if consts::is_catalog(name) && Builtin::from_name(name).is_none() {
                    Value::Int(self.symbol(name))
                } else {
                    return Err(not_constant());
                }
            }
            ExprKind::Unary(Un::Neg, inner) => match (&inner.kind, self.fold(inner)?) {
                (ExprKind::Int(n), _) => Value::Int(int_literal(*n, e.span)?.wrapping_neg()),
                (_, Value::Int(n)) => Value::Int(n.wrapping_neg()),
                (_, Value::Real(n)) => Value::Real(-n),
                _ => return Err(not_constant()),
            },
            ExprKind::Unary(Un::BitNot, inner) => match self.fold(inner)? {
                Value::Int(n) => Value::Int(!n),
                _ => return Err(not_constant()),
            },
            ExprKind::Unary(Un::Not, inner) => match self.fold(inner)? {
                Value::Bool(b) => Value::Bool(!b),
                _ => return Err(not_constant()),
            },
            ExprKind::Binary(op, a, b) => {
                let (a, b) = (self.fold(a)?, self.fold(b)?);
                fold_binary(*op, a, b).ok_or_else(not_constant)?
            }
            ExprKind::Call(name, args) => {
                if Builtin::from_name(name) == Some(Builtin::NumElements) {
                    let [
                        Expr {
                            kind: ExprKind::Var(array, None),
                            ..
                        },
                    ] = args.as_slice()
                    else {
                        return Err(not_constant());
                    };
                    return Ok(Value::Int(
                        self.array_len(array).ok_or_else(not_constant)? as i32
                    ));
                }
                let values: Vec<Value> = args
                    .iter()
                    .map(|a| self.fold(a))
                    .collect::<Result<_, _>>()?;
                fold_call(name, &values).ok_or_else(not_constant)?
            }
            _ => return Err(not_constant()),
        })
    }

    pub(super) fn named_constant(&self, name: &str) -> Option<Value> {
        self.declared_value(name)
            .or_else(|| consts::int(name).map(Value::Int))
            .or_else(|| consts::real(name).map(Value::Real))
    }

    /// The length of the array `name` names: system array first, then script declaration.
    pub(super) fn array_len(&self, name: &str) -> Option<u32> {
        if let Some(len) = Builtin::from_name(name).and_then(Builtin::array_len) {
            return Some(len);
        }
        let v = *self.names.get(&name.to_ascii_lowercase())?;
        self.var(v).ok()?.array().map(|(_, len)| len)
    }

    pub(super) fn is_declared(&self, name: &str) -> bool {
        self.names.contains_key(&name.to_ascii_lowercase())
    }

    /// The constant a declared name folds to: only a `const`'s value.
    pub(super) fn declared_value(&self, name: &str) -> Option<Value> {
        match self
            .vars
            .get(*self.names.get(&name.to_ascii_lowercase())?)?
            .home
        {
            Home::Const(value) => Some(value),
            _ => None,
        }
    }
}

/// Folds a call of a pure arithmetic builtin on values already folded.
fn fold_call(name: &str, args: &[Value]) -> Option<Value> {
    use Value::{Int, Real};
    let b = Builtin::from_name(name)?;
    if let [Real(a)] = args
        && let Some(f) = REAL_UNARY_FOLDS
            .iter()
            .find_map(|&(k, f)| (k == b).then_some(f))
    {
        return Some(Real(f(*a)));
    }
    Some(match (b, args) {
        (Builtin::ShLeft, [Int(a), Int(n)]) => Int(a.wrapping_shl(*n as u32)),
        (Builtin::ShRight, [Int(a), Int(n)]) => Int(a.wrapping_shr(*n as u32)),
        (Builtin::Abs, [Int(a)]) => Int(a.wrapping_abs()),
        (Builtin::IntToReal | Builtin::Real, [Int(a)]) => Real(f64::from(*a)),
        (Builtin::IntToReal | Builtin::Real, [Value::Bool(b)]) => Real(f64::from(i32::from(*b))),
        (Builtin::RealToInt | Builtin::Int, [Real(a)]) => Int(if a.is_nan() {
            crate::builtins::NAN_INT
        } else {
            *a as i32
        }),
        (Builtin::Sgn, [Int(a)]) => Int(a.signum()),
        (Builtin::Signbit, [Int(a)]) => Int(i32::from(*a < 0)),
        (Builtin::Pow, [Real(a), Real(b)]) => Real(a.powf(*b)),
        _ => return None,
    })
}

fn fold_binary(op: Bin, a: Value, b: Value) -> Option<Value> {
    use Value::{Bool, Int, Real};
    let as_int = |v: Value| match v {
        Int(n) => Some(n),
        Bool(b) => Some(i32::from(b)),
        Real(_) => None,
    };
    Some(match (op, a, b) {
        (Bin::Add, Int(a), Int(b)) => Int(a.wrapping_add(b)),
        (Bin::Sub, Int(a), Int(b)) => Int(a.wrapping_sub(b)),
        (Bin::Mul, Int(a), Int(b)) => Int(a.wrapping_mul(b)),
        (Bin::Div, Int(a), Int(b)) => Int(a.checked_div(b)?),
        (Bin::Mod, Int(a), Int(b)) => Int(a.checked_rem(b)?),
        (Bin::BitAnd, Int(a), Int(b)) => Int(a & b),
        (Bin::BitOr, Int(a), Int(b)) => Int(a | b),
        (Bin::BitXor, Int(a), Int(b)) => Int(a ^ b),
        (Bin::Add, Real(a), Real(b)) => Real(a + b),
        (Bin::Sub, Real(a), Real(b)) => Real(a - b),
        (Bin::Mul, Real(a), Real(b)) => Real(a * b),
        (Bin::Div, Real(a), Real(b)) => Real(a / b),
        (Bin::Mod, Real(a), Real(b)) => Real(a % b),
        (Bin::And, Bool(a), Bool(b)) => Bool(a && b),
        (Bin::Or, Bool(a), Bool(b)) => Bool(a || b),
        (Bin::Xor, Bool(a), Bool(b)) => Bool(a != b),
        (op, Real(a), Real(b)) => Bool(match cmp_op(op)? {
            Cmp::Eq => a == b,
            Cmp::Ne => a != b,
            Cmp::Lt => a < b,
            Cmp::Gt => a > b,
            Cmp::Le => a <= b,
            Cmp::Ge => a >= b,
        }),
        (op, a, b) => {
            let (a, b) = (as_int(a)?, as_int(b)?);
            Bool(match cmp_op(op)? {
                Cmp::Eq => a == b,
                Cmp::Ne => a != b,
                Cmp::Lt => a < b,
                Cmp::Gt => a > b,
                Cmp::Le => a <= b,
                Cmp::Ge => a >= b,
            })
        }
    })
}

/// Whether a control of `kind` has a value range.
fn ranged(kind: ControlKind) -> bool {
    matches!(
        kind,
        ControlKind::Knob | ControlKind::Slider | ControlKind::ValueEdit
    )
}
