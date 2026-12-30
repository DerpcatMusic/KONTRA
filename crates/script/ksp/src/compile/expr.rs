//! Expressions and builtin calls.

use super::*;

const INIT_ONLY: &[Builtin] = &[
    Builtin::AddMenuItem,
    Builtin::DisableLogging,
    Builtin::FindZone,
    Builtin::GetFontId,
    Builtin::ReadPersistentVar,
    Builtin::SetListener,
    Builtin::SetMapEditorEventColor,
    Builtin::SetUiHeight,
    Builtin::SetUiHeightPx,
    Builtin::SetUiWidthPx,
    Builtin::WatchArrayIdx,
    Builtin::WatchVar,
];

impl<'a> Compiler<'a> {
    // ---- Expressions ----

    pub(super) fn condition(&mut self, e: &Expr<'a>) -> Result<(), Error> {
        match self.expr(e)? {
            Ty::Bool => Ok(()),
            ty => Err(Error::new(
                e.span,
                format!("expected a condition, found {}", ty.name()),
            )),
        }
    }

    /// Converts the value on the stack from `got` to `want`, where KSP allows it.
    pub(super) fn convert(&mut self, got: Ty, want: Ty, span: Span) -> Result<(), Error> {
        match (got, want) {
            _ if got == want => {}
            (Ty::Bool, Ty::Int) => {}
            (Ty::Int | Ty::Bool, Ty::Text) => self.emit(Op::TFromInt),
            (Ty::Real, Ty::Text) => self.emit(Op::TFromReal),
            _ => {
                return Err(Error::new(
                    span,
                    format!("expected {}, found {}", want.name(), got.name()),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn expr(&mut self, e: &Expr<'a>) -> Result<Ty, Error> {
        match &e.kind {
            ExprKind::Int(n) => Ok(self.constant(Value::Int(int_literal(*n, e.span)?))),
            ExprKind::Real(n) => Ok(self.constant(Value::Real(*n))),
            ExprKind::Str(s) => {
                let id = self.text(crate::lex::unescape(s));
                self.emit(Op::Text(id));
                Ok(Ty::Text)
            }
            ExprKind::Word(name) => Builtin::from_name(name)
                .ok_or_else(|| Error::new(e.span, format!("unknown name {name}")))
                .and_then(|b| self.value_builtin(b, &[], e.span)),
            ExprKind::Call(name, args) => match Builtin::from_name(name) {
                Some(b) => self.value_builtin(b, args, e.span),
                None if self.function_names.contains_key(&name.to_ascii_lowercase()) => {
                    Err(Error::new(e.span, "functions return no value"))
                }
                None => Err(Error::new(e.span, format!("unknown function {name}"))),
            },
            ExprKind::Var(name, index) => self.load(name, index.as_deref(), e.span),
            ExprKind::Unary(op, inner) => {
                if let (Un::Neg, ExprKind::Int(n)) = (op, &inner.kind) {
                    return Ok(
                        self.constant(Value::Int(int_literal(*n, inner.span)?.wrapping_neg()))
                    );
                }
                let ty = self.expr(inner)?;
                let code = match (op, ty) {
                    (Un::Neg, Ty::Int) => Op::INeg,
                    (Un::Neg, Ty::Real) => Op::FNeg,
                    (Un::BitNot, Ty::Int) => Op::IBitNot,
                    (Un::Not, Ty::Bool) => Op::Not,
                    _ => {
                        return Err(Error::new(
                            e.span,
                            format!("operator cannot take {}", ty.name()),
                        ));
                    }
                };
                self.emit(code);
                Ok(ty)
            }
            ExprKind::Binary(op, a, b) => self.binary(*op, a, b, e.span),
        }
    }

    pub(super) fn value_builtin(
        &mut self,
        b: Builtin,
        args: &[Expr<'a>],
        span: Span,
    ) -> Result<Ty, Error> {
        self.builtin(b, args, span)?
            .ok_or_else(|| Error::new(span, format!("{} returns no value", b.name())))
    }

    pub(super) fn load(
        &mut self,
        name: &'a str,
        index: Option<&Expr<'a>>,
        span: Span,
    ) -> Result<Ty, Error> {
        if let Ok(v) = self.lookup(name, span) {
            let var = self.var(v)?;
            let (ty, home) = (var.ty, var.home);
            return match (home, index) {
                (Home::Const(value), None) => Ok(self.constant(value)),
                (h, None) if let Some(op) = h.scalar_load() => {
                    self.emit(op);
                    Ok(ty)
                }
                (h, Some(i)) if let Some(op) = h.array_load() => {
                    self.expr_as(i, Ty::Int)?;
                    self.emit(op);
                    Ok(ty)
                }
                (Home::Cells { .. } | Home::Texts { .. }, None) => {
                    Err(Error::new(span, "an array needs an index"))
                }
                (_, Some(i)) => Err(Error::new(i.span, format!("{name} is not an array"))),
                _ => Err(Error::new(span, "bad variable")),
            };
        }
        if let Some(b) = Builtin::from_name(name).filter(|b| b.name().starts_with(['$', '%', '!']))
        {
            return match (b.array_len(), index) {
                (Some(_), Some(i)) => self.value_builtin(b, std::slice::from_ref(i), span),
                (None, None) => self.value_builtin(b, &[], span),
                (Some(_), None) => Err(Error::new(span, "an array needs an index")),
                (None, Some(i)) => Err(Error::new(i.span, format!("{name} is not an array"))),
            };
        }
        if let Some(i) = index {
            return Err(Error::new(i.span, format!("{name} is not an array")));
        }
        if let Some(value) = self.named_constant(name) {
            return Ok(self.constant(value));
        }
        if consts::is_catalog(name) {
            let id = self.symbol(name);
            self.emit(Op::Int(id));
            return Ok(Ty::Int);
        }
        Err(Error::new(span, format!("{name} is not declared")))
    }

    pub(super) fn binary(
        &mut self,
        op: Bin,
        a: &Expr<'a>,
        b: &Expr<'a>,
        span: Span,
    ) -> Result<Ty, Error> {
        if op == Bin::Concat {
            self.expr_as(a, Ty::Text)?;
            self.expr_as(b, Ty::Text)?;
            self.emit(Op::TConcat);
            return Ok(Ty::Text);
        }
        let left = self.expr(a)?;
        // `and` / `or` short-circuit once the left side decides.
        let skip = match (op, left) {
            (Bin::And | Bin::Or, Ty::Bool) => {
                self.emit(Op::Dup);
                let test = self.here();
                self.emit(Op::JumpIfZero(0));
                let jump = (op == Bin::Or).then(|| {
                    let at = self.here();
                    self.emit(Op::Jump(0));
                    self.patch(test, self.here());
                    at
                });
                self.emit(Op::Pop);
                Some(jump.unwrap_or(test))
            }
            _ => None,
        };
        let right = self.expr(b)?;
        let mismatch = || {
            Error::new(
                span,
                format!("operator cannot take {} and {}", left.name(), right.name()),
            )
        };
        if let Some(at) = skip {
            if right != Ty::Bool {
                return Err(mismatch());
            }
            self.patch(at, self.here());
            return Ok(Ty::Bool);
        }
        let int = |t| matches!(t, Ty::Int | Ty::Bool);
        let (code, ty) = match (op, left, right) {
            (Bin::Xor, Ty::Bool, Ty::Bool) => (Op::IXor, Ty::Bool),
            (_, l, r)
                if int(l) && int(r) && cmp_op(op).is_none() && (l, r) != (Ty::Int, Ty::Int) =>
            {
                return Err(mismatch());
            }
            (_, l, r) if int(l) && int(r) => match op {
                Bin::Add => (Op::IAdd, Ty::Int),
                Bin::Sub => (Op::ISub, Ty::Int),
                Bin::Mul => (Op::IMul, Ty::Int),
                Bin::Div => (Op::IDiv, Ty::Int),
                Bin::Mod => (Op::IMod, Ty::Int),
                Bin::BitAnd => (Op::IAnd, Ty::Int),
                Bin::BitOr => (Op::IOr, Ty::Int),
                Bin::BitXor => (Op::IXor, Ty::Int),
                _ => (Op::ICmp(cmp_op(op).ok_or_else(mismatch)?), Ty::Bool),
            },
            (_, Ty::Real, Ty::Real) => match op {
                Bin::Add => (Op::FAdd, Ty::Real),
                Bin::Sub => (Op::FSub, Ty::Real),
                Bin::Mul => (Op::FMul, Ty::Real),
                Bin::Div => (Op::FDiv, Ty::Real),
                Bin::Mod => (Op::FMod, Ty::Real),
                _ => (Op::FCmp(cmp_op(op).ok_or_else(mismatch)?), Ty::Bool),
            },
            _ => return Err(mismatch()),
        };
        self.emit(code);
        Ok(ty)
    }

    // ---- Builtins ----

    /// A system array passed whole (`search(%KEY_DOWN, 1)`): copied into hidden cells.
    fn system_array(&mut self, e: &Expr<'a>) -> Result<Option<(u32, u32)>, Error> {
        let ExprKind::Var(name, None) = &e.kind else {
            return Ok(None);
        };
        if self.lookup(name, e.span).is_ok() {
            return Ok(None);
        }
        let Some((action, len)) = Builtin::from_name(name)
            .filter(|b| b.name().starts_with('%'))
            .and_then(|b| Some((b.action()?, b.array_len()?)))
        else {
            return Ok(None);
        };
        let i = Self::cells(&mut self.cells, len + 1, e.span)?;
        let base = i + 1;
        self.emit_counted_loop(Op::Load(i), Op::Store(i), 0, len as i32, true, |c| {
            c.emit_all([Op::Load(i), Op::Load(i)]);
            c.host(action, 1, 0, Returns::Int);
            c.emit(Op::StoreAt { base, len });
        });
        Ok(Some((base, len)))
    }

    pub(super) fn host(&mut self, action: Action, ints: usize, texts: usize, returns: Returns) {
        self.emit(Op::Host {
            action,
            ints: ints as u8,
            texts: texts as u8,
            returns,
        });
    }

    /// The variable an argument names, and its control.
    pub(super) fn named(&self, e: &Expr<'a>) -> Result<(usize, Option<u32>), Error> {
        let ExprKind::Var(name, None) = &e.kind else {
            return Err(Error::new(e.span, "expected a variable"));
        };
        let v = self.lookup(name, e.span)?;
        Ok((v, self.var(v)?.control))
    }

    fn placed(&self, b: Builtin, span: Span) -> Result<(), Error> {
        let rpn = matches!(b, Builtin::RpnAddress | Builtin::RpnValue);
        let not_init = rpn || matches!(b, Builtin::GroupsAffected | Builtin::KeyDownOct);
        let in_rpn = matches!(self.callback, Some(CallbackKind::Rpn | CallbackKind::Nrpn));
        if (not_init && self.callback == Some(CallbackKind::Init))
            || (rpn && !in_rpn && self.callback.is_some())
            || (b == Builtin::FsNavigate
                && self.callback.is_some_and(|c| c != CallbackKind::UiControl))
        {
            return Err(Error::new(
                span,
                format!("{} is not allowed here", b.name()),
            ));
        }
        Ok(())
    }

    pub(super) fn builtin(
        &mut self,
        b: Builtin,
        args: &[Expr<'a>],
        span: Span,
    ) -> Result<Option<Ty>, Error> {
        let sig = b.sig();
        let required = sig.args.len() - usize::from(sig.optional);
        let init = self.callback == Some(CallbackKind::Init);
        if INIT_ONLY.contains(&b) && !init && self.current.is_none() {
            return Err(Error::new(
                span,
                format!("{} is only allowed in on init", b.name()),
            ));
        }
        self.placed(b, span)?;
        // `sort` and `search` take a full `<from>, <to>` range or none.
        let half_range = matches!(b, Builtin::Sort | Builtin::Search) && args.len() == 3;
        if args.len() < required || args.len() > sig.args.len() || half_range {
            return Err(Error::new(
                span,
                format!("{} takes {} arguments", b.name(), sig.args.len()),
            ));
        }
        let arg = |i: usize| {
            args.get(i)
                .ok_or_else(|| Error::new(span, "missing argument"))
        };
        // An array loaded in `on init` is implicitly persistent.
        if init && matches!(b, Builtin::LoadArray | Builtin::LoadArrayStr) {
            let (v, _) = self.named(arg(0)?)?;
            if let Some(var) = self
                .vars
                .get_mut(v)
                .filter(|v| v.persistence == Persistence::None)
            {
                var.persistence = Persistence::Snapshot;
            }
        }
        match b {
            Builtin::Exit => {
                // `exit` inside a `function` returns to its caller; at top level
                // `Op::Ret` finds an empty call stack and ends the callback.
                self.emit(Op::Ret);
                return Ok(None);
            }
            Builtin::Continue => {
                let top = *self
                    .loops
                    .last()
                    .ok_or_else(|| Error::new(span, "continue outside a loop"))?;
                self.emit(Op::Jump(top));
                return Ok(None);
            }
            Builtin::Inc | Builtin::Dec => {
                let target = arg(0)?;
                let op = if b == Builtin::Inc {
                    Bin::Add
                } else {
                    Bin::Sub
                };
                let value = Expr {
                    span,
                    kind: ExprKind::Binary(
                        op,
                        Box::new(target.clone()),
                        Box::new(Expr {
                            span,
                            kind: ExprKind::Int(1),
                        }),
                    ),
                };
                self.assign(target, &value)?;
                return Ok(None);
            }
            Builtin::Wait => {
                self.expr_as_at(arg(0)?, Ty::Int, span)?;
                self.emit(Op::Wait);
                return Ok(None);
            }
            Builtin::WaitTicks => {
                self.expr_as_at(arg(0)?, Ty::Int, span)?;
                self.host(Action::WaitTicks, 1, 0, Returns::Nothing);
                return Ok(None);
            }
            Builtin::IntToReal | Builtin::Real => {
                self.expr_as_at(arg(0)?, Ty::Int, span)?;
                self.emit(Op::IntToReal);
                return Ok(Some(Ty::Real));
            }
            Builtin::RealToInt | Builtin::Int => {
                self.expr_as_at(arg(0)?, Ty::Real, span)?;
                self.emit(Op::RealToInt(crate::builtins::NAN_INT));
                return Ok(Some(Ty::Int));
            }
            Builtin::ShLeft | Builtin::ShRight => {
                self.expr_as_at(arg(0)?, Ty::Int, span)?;
                self.expr_as_at(arg(1)?, Ty::Int, span)?;
                self.emit(if b == Builtin::ShLeft {
                    Op::IShl
                } else {
                    Op::IShr
                });
                return Ok(Some(Ty::Int));
            }
            Builtin::GetUiId => {
                let (v, _) = self.named(arg(0)?)?;
                self.emit(Op::Int(ui_id(v)));
                return Ok(Some(Ty::Int));
            }
            Builtin::MakePersistent
            | Builtin::MakeInstrPersistent
            | Builtin::Pers
            | Builtin::Instpers => {
                let (v, _) = self.named(arg(0)?)?;
                if let Some(var) = self.vars.get_mut(v) {
                    var.persistence = if matches!(b, Builtin::MakePersistent | Builtin::Pers) {
                        Persistence::Snapshot
                    } else {
                        Persistence::Instrument
                    };
                }
                return Ok(None);
            }
            Builtin::WatchVar => {
                let (v, _) = self.named(arg(0)?)?;
                let home = self.var(v)?.home;
                match home {
                    Home::Cell(cell) => {
                        self.emit(Op::Int(cell as i32));
                        self.emit(Op::Load(cell));
                    }
                    _ => {
                        self.emit(Op::Int(v as i32));
                        self.emit(Op::Int(0));
                    }
                }
                self.host(Action::WatchVar, 2, 0, Returns::Nothing);
                return Ok(None);
            }
            Builtin::WatchArrayIdx => {
                let (v, _) = self.named(arg(0)?)?;
                let (base, len) = self.var(v)?.array().unwrap_or((0, 0));
                self.emit_all([Op::Int(base as i32), Op::Int(len as i32)]);
                self.expr_as(arg(1)?, Ty::Int)?;
                self.host(Action::WatchArrayIdx, 3, 0, Returns::Nothing);
                return Ok(None);
            }
            Builtin::NumElements => return self.num_elements(arg(0)?),
            Builtin::ReadPersistentVar => {
                let (v, _) = self.named(arg(0)?)?;
                let (base, len, text) = self.var(v)?.home.cell_span();
                self.emit_all([Op::Int(base as i32), Op::Int(len as i32), Op::Int(text)]);
                self.host(Action::ReadPersistentVar, 3, 0, Returns::Nothing);
                return Ok(None);
            }
            _ => {}
        }
        let Some(action) = b.action() else {
            return Err(Error::new(
                span,
                format!("{} cannot be used here", b.name()),
            ));
        };
        let (mut ints, mut texts) = (0, 0);
        let mut number: Option<Ty> = None;
        let mut array_len = 0;
        let mut texts_array = false;
        for (i, kind) in sig.args.iter().enumerate() {
            let Some(e) = args.get(i) else {
                let last = i == 3 && matches!(b, Builtin::Search | Builtin::Sort);
                match kind {
                    _ if last => {
                        self.emit(Op::Int(array_len as i32 - 1));
                        ints += 1;
                    }
                    Arg::S | Arg::K => {
                        let id = self.text("");
                        self.emit(Op::Text(id));
                        texts += 1;
                    }
                    Arg::R => {
                        self.emit(Op::Real(0.0));
                        ints += 1;
                    }
                    _ => {
                        self.emit(Op::Int(0));
                        ints += 1;
                    }
                }
                continue;
            };
            match kind {
                Arg::I | Arg::R => {
                    self.expr_as(e, if *kind == Arg::I { Ty::Int } else { Ty::Real })?;
                    ints += 1;
                }
                Arg::N => {
                    let got = match self.expr(e)? {
                        Ty::Bool => Ty::Int,
                        t => t,
                    };
                    let want = *number.get_or_insert(got);
                    if !matches!(got, Ty::Int | Ty::Real) || got != want {
                        return Err(Error::new(e.span, "expected numbers of one type"));
                    }
                    ints += 1;
                }
                Arg::S => {
                    self.expr_as(e, Ty::Text)?;
                    texts += 1;
                }
                Arg::K => {
                    if let ExprKind::Word(word) = &e.kind {
                        let id = self.text(*word);
                        self.emit(Op::Text(id));
                    } else {
                        self.expr_as(e, Ty::Text)?;
                    }
                    texts += 1;
                }
                Arg::V => {
                    let (v, _) = self.named(e)?;
                    self.emit(Op::Int(ui_id(v)));
                    ints += 1;
                }
                Arg::W => {
                    let (v, _) = self.named(e)?;
                    let Home::Cell(cell) = self.var(v)?.home else {
                        return Err(Error::new(e.span, "expected a number variable"));
                    };
                    self.emit(Op::Int(cell as i32));
                    ints += 1;
                }
                Arg::A => {
                    let files = matches!(
                        b,
                        Builtin::LoadArray
                            | Builtin::SaveArray
                            | Builtin::LoadArrayStr
                            | Builtin::SaveArrayStr
                    );
                    let (ty, base, len) = match self.system_array(e)? {
                        Some((base, len)) => (Ty::Int, base, len),
                        None => {
                            let (v, _) = self.named(e)?;
                            let var = self.var(v)?;
                            let Some((base, len)) =
                                var.array().filter(|_| files || var.ty != Ty::Text)
                            else {
                                return Err(Error::new(
                                    e.span,
                                    "expected an integer or real array",
                                ));
                            };
                            (var.ty, base, len)
                        }
                    };
                    texts_array |= ty == Ty::Text;
                    let ty = if ty == Ty::Text { Ty::Int } else { ty };
                    if number.is_some_and(|want| want != ty) {
                        return Err(Error::new(e.span, "array and value types differ"));
                    }
                    number.get_or_insert(ty);
                    array_len = len;
                    self.emit_all([Op::Int(base as i32), Op::Int(len as i32)]);
                    ints += 2;
                }
            }
        }
        if sig.args.iter().any(|a| matches!(a, Arg::N | Arg::A)) {
            let kind = if texts_array {
                2
            } else {
                i32::from(number == Some(Ty::Real))
            };
            self.emit(Op::Int(kind));
            ints += 1;
        }
        let ty = match sig.ret {
            Ret::Void => None,
            Ret::Int => Some(Ty::Int),
            Ret::Bool => Some(Ty::Bool),
            Ret::Real => Some(Ty::Real),
            Ret::Text => Some(Ty::Text),
            Ret::Num => Some(number.unwrap_or(Ty::Int)),
        };
        let returns = match ty {
            None => Returns::Nothing,
            Some(Ty::Int | Ty::Bool) => Returns::Int,
            Some(Ty::Real) => Returns::Real,
            Some(Ty::Text) => Returns::Text,
        };
        if ints > usize::from(u8::MAX) || texts > usize::from(u8::MAX) {
            return Err(Error::new(span, "too many arguments"));
        }
        self.host(action, ints, texts, returns);
        Ok(ty)
    }

    fn num_elements(&mut self, e: &Expr<'a>) -> Result<Option<Ty>, Error> {
        let ExprKind::Var(name, None) = &e.kind else {
            return Err(Error::new(e.span, "expected an array"));
        };
        if let Ok(v) = self.lookup(name, e.span) {
            let len = self
                .var(v)?
                .array()
                .map(|(_, len)| len)
                .ok_or_else(|| Error::new(e.span, "expected an array"))?;
            self.emit(Op::Int(len as i32));
            return Ok(Some(Ty::Int));
        }
        let Some(b) = Builtin::from_name(name) else {
            return Err(Error::new(e.span, "expected an array"));
        };
        match b {
            Builtin::UserZoneIds => self.host(Action::NumUserZones, 0, 0, Returns::Int),
            Builtin::GroupsAffected => {
                self.placed(b, e.span)?;
                self.host(Action::NumGroupsAffected, 0, 0, Returns::Int);
            }
            Builtin::GroupsSelected => {
                self.placed(b, e.span)?;
                self.host(Action::NumGroupsSelected, 0, 0, Returns::Int);
            }
            Builtin::DndItemsAudio | Builtin::DndItemsMidi | Builtin::DndItemsArray => {
                let kind = match b {
                    Builtin::DndItemsAudio => 0,
                    Builtin::DndItemsMidi => 1,
                    _ => 2,
                };
                self.emit(Op::Int(kind));
                self.host(Action::DndItemsCount, 1, 0, Returns::Int);
            }
            _ => {
                self.placed(b, e.span)?;
                let len = b
                    .array_len()
                    .ok_or_else(|| Error::new(e.span, "expected an array"))?;
                self.emit(Op::Int(len as i32));
            }
        }
        Ok(Some(Ty::Int))
    }
}
