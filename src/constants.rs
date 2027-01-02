//! Evaluate every scalar constant before lowering function bodies.
use crate::ast::{Binary, Constant, Expr, ExprKind, Logical, Type, Unary};
use crate::diagnostic::{Diagnostic, Span};
use crate::layout::Layout;
use std::collections::HashMap;

const MAX_DEPTH: usize = 128;
type Result<T> = std::result::Result<T, Diagnostic>;

#[derive(Debug, Clone, Copy)]
pub struct Value {
    pub ty: Type,
    pub bits: u64,
}

impl Value {
    fn new(ty: Type, bits: u64) -> Self {
        let mask = u64::MAX >> (64 - ty.bytes() * 8);
        Self {
            ty,
            bits: bits & mask,
        }
    }

    fn boolean(value: bool) -> Self {
        Self::new(Type::Bool, u64::from(value))
    }

    // i128 contains the complete mathematical range of both i64 and u64.
    fn number(self) -> i128 {
        if self.ty.signed() {
            let shift = 64 - self.ty.bytes() * 8;
            i128::from(((self.bits << shift) as i64) >> shift)
        } else {
            i128::from(self.bits)
        }
    }

    fn checked(ty: Type, number: i128) -> Option<Self> {
        let value = Self::new(ty, number as u64);
        (value.number() == number).then_some(value)
    }

    fn literal(ty: Type, number: i128, span: Span) -> Result<Self> {
        Self::checked(ty, number).ok_or_else(|| {
            Diagnostic::new(
                span,
                format!("integer literal {number} does not fit in {ty}"),
            )
        })
    }
}

enum State {
    Visiting,
    Done(usize),
}

#[derive(Clone, Copy)]
enum Mode {
    Evaluate,
    CheckOnly,
}

impl Mode {
    // A skipped operand must still be a well-typed constant expression.
    // Only its type is used, so arithmetic and checked casts can be skipped.
    fn fold(self, ty: Type, compute: impl FnOnce() -> Result<Value>) -> Result<Value> {
        match self {
            Self::Evaluate => compute(),
            Self::CheckOnly => Ok(Value::new(ty, 0)),
        }
    }
}

struct Evaluator<'a> {
    layouts: &'a [Layout],
    defs: HashMap<&'a str, &'a Constant>,
    states: HashMap<&'a str, State>,
    values: HashMap<String, Value>,
}

pub fn evaluate(defs: &[Constant], layouts: &[Layout]) -> Result<HashMap<String, Value>> {
    let mut evaluator = Evaluator {
        layouts,
        defs: HashMap::new(),
        states: HashMap::new(),
        values: HashMap::new(),
    };
    for def in defs {
        let name = &def.name;
        if def.ty.scalar().is_none() {
            return Err(Diagnostic::new(
                name.span,
                "a constant must have a scalar type",
            ));
        }
        if evaluator.defs.insert(&name.text, def).is_some() {
            return Err(Diagnostic::new(
                name.span,
                format!("duplicate constant '{}'", name.text),
            ));
        }
    }
    for def in defs {
        evaluator.resolve(&def.name.text, def.name.span, 0)?;
    }
    Ok(evaluator.values)
}

impl<'a> Evaluator<'a> {
    // Walk each initializer iteratively when resolving names. Recursing into
    // definitions from expr() would multiply the two nesting limits.
    fn resolve(&mut self, name: &'a str, span: Span, ancestors: usize) -> Result<usize> {
        let too_deep = || {
            Diagnostic::new(
                span,
                format!("constant dependency depth exceeds {MAX_DEPTH}"),
            )
        };
        match self.states.get(name) {
            Some(State::Visiting) => {
                return Err(Diagnostic::new(
                    span,
                    format!("cyclic constant dependency on '{name}'"),
                ));
            }
            // Count cached dependencies too so declaration order cannot
            // change whether a chain is accepted.
            Some(State::Done(depth)) if ancestors + depth <= MAX_DEPTH => return Ok(*depth),
            Some(State::Done(_)) => return Err(too_deep()),
            None if ancestors == MAX_DEPTH => return Err(too_deep()),
            None => {}
        }
        let Some(&def) = self.defs.get(name) else {
            return Err(Diagnostic::new(span, format!("unknown constant '{name}'")));
        };
        self.states.insert(name, State::Visiting);
        let mut depth = 1;
        let mut pending = vec![&def.value];
        while let Some(expr) = pending.pop() {
            match &expr.kind {
                ExprKind::Var(other) => {
                    depth = depth.max(1 + self.resolve(other, expr.span, ancestors + 1)?);
                }
                ExprKind::Unary(_, arg) | ExprKind::Cast(arg, _) => pending.push(arg),
                ExprKind::Binary(_, left, right) | ExprKind::Logical(_, left, right) => {
                    pending.push(right);
                    pending.push(left);
                }
                _ => {}
            }
        }
        let value = self.expr(&def.value, Some(def.ty), Mode::Evaluate)?;
        self.values.insert(name.to_owned(), value);
        self.states.insert(name, State::Done(depth));
        Ok(depth)
    }

    fn hint(&self, expr: &Expr) -> Option<Type> {
        match &expr.kind {
            ExprKind::Var(name) => Some(self.values[name].ty),
            ExprKind::Byte(_) => Some(Type::U8),
            ExprKind::Cast(_, ty) => Some(*ty),
            ExprKind::SizeOf(_) | ExprKind::AlignOf(_) | ExprKind::OffsetOf(..) => Some(Type::I32),
            ExprKind::Bool(_) | ExprKind::Unary(Unary::Not, _) | ExprKind::Logical(..) => {
                Some(Type::Bool)
            }
            ExprKind::Unary(_, arg) => self.hint(arg),
            ExprKind::Binary(op, _, _) if op.is_comparison() => Some(Type::Bool),
            ExprKind::Binary(_, left, right) => self.hint(left).or_else(|| self.hint(right)),
            _ => None,
        }
    }

    fn expr(&self, expr: &Expr, expected: Option<Type>, mode: Mode) -> Result<Value> {
        let span = expr.span;
        let integer = expected.filter(|ty| ty.integer());
        let value = match &expr.kind {
            ExprKind::Var(name) => self.values[name],
            ExprKind::Bool(b) => Value::boolean(*b),
            ExprKind::Byte(byte) => Value::new(Type::U8, u64::from(*byte)),
            ExprKind::Int(n) => Value::literal(integer.unwrap_or(Type::I32), i128::from(*n), span)?,
            ExprKind::SizeOf(id) => Value::new(Type::I32, self.layouts[*id].size as u64),
            ExprKind::AlignOf(id) => Value::new(Type::I32, self.layouts[*id].align as u64),
            ExprKind::OffsetOf(id, field) => {
                Value::new(Type::I32, self.layouts[*id].field(field)?.offset as u64)
            }
            ExprKind::Cast(arg, ty) => {
                let src = self.expr(arg, None, mode)?;
                if !src.ty.integer() || !ty.integer() {
                    return Err(Diagnostic::new(span, "casts require integer types"));
                }
                mode.fold(*ty, || {
                    let number = src.number();
                    Value::checked(*ty, number).ok_or_else(|| {
                        Diagnostic::new(
                            span,
                            format!("constant cast of {number} does not fit in {ty}"),
                        )
                    })
                })?
            }
            ExprKind::Unary(Unary::Neg, arg) => {
                let ty = integer
                    .or_else(|| self.hint(arg))
                    .filter(|t| t.signed())
                    .unwrap_or(Type::I32);
                if let ExprKind::Int(n) = arg.kind {
                    // A signed minimum fits even though its magnitude alone does not.
                    Value::literal(ty, -i128::from(n), span)?
                } else {
                    let src = self.expr(arg, Some(ty), mode)?;
                    mode.fold(ty, || {
                        Value::checked(ty, -src.number()).ok_or_else(|| overflow(span, ty))
                    })?
                }
            }
            ExprKind::Unary(Unary::Not, arg) => {
                let src = self.expr(arg, Some(Type::Bool), mode)?;
                mode.fold(Type::Bool, || Ok(Value::boolean(src.bits == 0)))?
            }
            ExprKind::Unary(Unary::BitNot, arg) => {
                let ty = integer
                    .or_else(|| self.hint(arg))
                    .filter(|t| t.integer())
                    .unwrap_or(Type::I32);
                let src = self.expr(arg, Some(ty), mode)?;
                mode.fold(ty, || Ok(Value::new(ty, !src.bits)))?
            }
            ExprKind::Logical(op, left, right) => {
                let a = self.expr(left, Some(Type::Bool), mode)?;
                let skip = match op {
                    Logical::And => a.bits == 0,
                    Logical::Or => a.bits != 0,
                };
                // Propagate CheckOnly through every nested logical operator.
                let rhs_mode = if skip { Mode::CheckOnly } else { mode };
                let b = self.expr(right, Some(Type::Bool), rhs_mode)?;
                if skip {
                    a
                } else {
                    b
                }
            }
            ExprKind::Binary(op, left, right) => {
                let ty = integer
                    .filter(|_| !op.is_comparison())
                    .or_else(|| self.hint(left))
                    .or_else(|| self.hint(right))
                    .unwrap_or(Type::I32);
                if ty == Type::Bool && !matches!(op, Binary::Eq | Binary::Ne) {
                    return Err(Diagnostic::new(
                        span,
                        "this operator requires integer operands",
                    ));
                }
                let a = self.expr(left, Some(ty), mode)?;
                let b = self.expr(right, Some(ty), mode)?;
                let result = if op.is_comparison() { Type::Bool } else { ty };
                mode.fold(result, || binary(*op, a, b, span))?
            }
            ExprKind::Call(..) => {
                return Err(Diagnostic::new(
                    span,
                    "function calls are not allowed in constant expressions",
                ));
            }
            _ => {
                return Err(Diagnostic::new(
                    span,
                    "expected a scalar constant expression",
                ))
            }
        };
        if let Some(ty) = expected {
            if value.ty != ty {
                return Err(Diagnostic::new(
                    span,
                    format!("expected {ty}, found {}", value.ty),
                ));
            }
        }
        Ok(value)
    }
}

fn overflow(span: Span, ty: Type) -> Diagnostic {
    Diagnostic::new(
        span,
        format!("arithmetic overflow in {ty} constant expression"),
    )
}

fn binary(op: Binary, a: Value, b: Value, span: Span) -> Result<Value> {
    use Binary::*;
    let ty = a.ty;
    let (x, y) = (a.number(), b.number());
    let number = match op {
        Eq => return Ok(Value::boolean(x == y)),
        Ne => return Ok(Value::boolean(x != y)),
        Lt => return Ok(Value::boolean(x < y)),
        Le => return Ok(Value::boolean(x <= y)),
        Gt => return Ok(Value::boolean(x > y)),
        Ge => return Ok(Value::boolean(x >= y)),
        Add => x + y,
        Sub => x - y,
        // A product of two u64 values can exceed even i128.
        Mul => x.checked_mul(y).ok_or_else(|| overflow(span, ty))?,
        Div | Rem => {
            if y == 0 {
                return Err(Diagnostic::new(
                    span,
                    "division or remainder by zero in constant expression",
                ));
            }
            // The native backend traps on MIN % -1 as well as MIN / -1.
            let quotient = Value::checked(ty, x / y).ok_or_else(|| overflow(span, ty))?;
            if op == Div {
                return Ok(quotient);
            }
            x % y
        }
        WrapAdd => return Ok(Value::new(ty, a.bits.wrapping_add(b.bits))),
        WrapSub => return Ok(Value::new(ty, a.bits.wrapping_sub(b.bits))),
        WrapMul => return Ok(Value::new(ty, a.bits.wrapping_mul(b.bits))),
        BitAnd => x & y,
        BitOr => x | y,
        BitXor => x ^ y,
        Shl | Shr => {
            let width = ty.bytes() * 8;
            if y < 0 || y >= width as i128 {
                return Err(Diagnostic::new(
                    span,
                    format!("invalid shift count {y} for {ty}"),
                ));
            }
            let shifted = if op == Shl { x << y } else { x >> y };
            return Ok(Value::new(ty, shifted as u64));
        }
    };
    Value::checked(ty, number).ok_or_else(|| overflow(span, ty))
}
