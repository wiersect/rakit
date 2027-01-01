//! Resolve names, check types and control flow, and lower into typed slots.
use crate::ast::{self, Binary, Expr, ExprKind, Name, Stmt, StmtKind, Type, Unary};
use crate::builtins::{self, BYTES};
use crate::constants::Value;
use crate::diagnostic::{Diagnostic, Span};
use crate::ir::{Function, Inst, Label, Slot};
use crate::layout::Layout;
use std::collections::{HashMap, HashSet};

mod sequences;
mod storage;

#[derive(Clone, Copy)]
struct Binding {
    slot: Slot,
    mutable: bool,
    loop_depth: usize,
}

#[derive(Clone, Copy)]
struct Loan {
    owner: Slot,
    exclusive: bool,
}

type Result<T> = std::result::Result<T, Diagnostic>;
type Signatures<'a> = HashMap<&'a str, &'a ast::Function>;

type Constants = HashMap<String, Value>;

pub fn lower(
    source: &[ast::Function],
    layouts: &[Layout],
    constants: &Constants,
) -> Result<Vec<Function>> {
    // Collect every signature first so forward calls and recursion work.
    let mut functions = HashMap::new();
    for function in source {
        let name = &function.name;
        if functions.insert(name.text.as_str(), function).is_some() {
            return Err(Diagnostic::new(
                name.span,
                format!("duplicate function '{}'", name.text),
            ));
        }
        if function.result.scalar().is_none() {
            return Err(Diagnostic::new(
                name.span,
                "functions must return a scalar value, references, arrays and structs cannot escape",
            ));
        }
        let mut registers = 0;
        for (param, ty) in &function.params {
            registers += if matches!(ty, Type::Slice(..)) { 2 } else { 1 };
            if matches!(ty, Type::Struct(_)) {
                return Err(Diagnostic::new(
                    param.span,
                    "pass a struct by reference using &T or &mut T",
                ));
            }
            if matches!(ty, Type::Array(..)) {
                return Err(Diagnostic::new(
                    param.span,
                    "pass an array by reference using &[T; N] or &mut [T; N]",
                ));
            }
        }
        if registers > 6 {
            return Err(Diagnostic::new(
                name.span,
                "a function can use at most six argument registers, each slice uses two",
            ));
        }
    }
    let Some(main) = functions.get("main") else {
        return Err(Diagnostic::new(
            Span::new(0, 0),
            "missing entry point 'fn main() -> i32'",
        ));
    };
    if !main.params.is_empty() || main.result != Type::I32 {
        return Err(Diagnostic::new(
            main.name.span,
            "the entry point must be 'fn main() -> i32'",
        ));
    }

    source
        .iter()
        .map(|function| Checker::new(&functions, function, layouts, constants).finish(function))
        .collect()
}

struct Checker<'a> {
    functions: &'a Signatures<'a>,
    layouts: &'a [Layout],
    constants: &'a Constants,
    scopes: Vec<HashMap<&'a str, Binding>>,
    loans: Vec<Loan>,
    moved: HashSet<&'a str>,
    loops: Vec<(Label, Label)>,
    ir: Function,
    next_label: Label,
}

impl<'a> Checker<'a> {
    fn new(
        functions: &'a Signatures<'a>,
        function: &ast::Function,
        layouts: &'a [Layout],
        constants: &'a Constants,
    ) -> Self {
        Self {
            functions,
            layouts,
            constants,
            scopes: vec![HashMap::new()],
            loans: Vec::new(),
            moved: HashSet::new(),
            loops: Vec::new(),
            ir: Function {
                name: function.name.text.clone(),
                params: function.params.len(),
                result: function.result,
                slots: Vec::new(),
                body: Vec::new(),
            },
            next_label: 0,
        }
    }

    fn finish(mut self, function: &'a ast::Function) -> Result<Function> {
        for (name, ty) in &function.params {
            let slot = self.slot(*ty);
            self.bind(name, slot, false)?;
        }
        if !self.block(&function.body)? {
            return Err(Diagnostic::new(
                function.name.span,
                format!(
                    "function '{}' must return {} on every path",
                    function.name.text, function.result
                ),
            ));
        }
        if crate::backend::frame_size(&self.ir.slots, self.layouts) > 1024 * 1024 {
            return Err(Diagnostic::new(
                function.name.span,
                "stack frame exceeds the 1 MiB per-function limit",
            ));
        }
        Ok(self.ir)
    }

    fn slot(&mut self, ty: Type) -> Slot {
        let index = self.ir.slots.len();
        self.ir.slots.push(ty);
        index
    }

    fn label(&mut self) -> Label {
        let label = self.next_label;
        self.next_label += 1;
        label
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).copied())
    }

    fn bind(&mut self, name: &'a Name, slot: Slot, mutable: bool) -> Result<()> {
        if self.lookup(&name.text).is_some() {
            return Err(Diagnostic::new(
                name.span,
                format!("duplicate binding '{}': choose a different name", name.text),
            ));
        }
        self.scopes.last_mut().unwrap().insert(
            &name.text,
            Binding {
                slot,
                mutable,
                loop_depth: self.loops.len(),
            },
        );
        Ok(())
    }

    /// The result is true if control cannot fall through the end of the block.
    fn block(&mut self, stmts: &'a [Stmt]) -> Result<bool> {
        let base = self.loans.len();
        self.scopes.push(HashMap::new());
        let mut terminated = false;
        for stmt in stmts {
            if terminated {
                return Err(Diagnostic::new(stmt.span, "unreachable statement"));
            }
            match &stmt.kind {
                StmtKind::Let(name, annotation, expr) | StmtKind::Var(name, annotation, expr) => {
                    let mutable = matches!(stmt.kind, StmtKind::Var(..));
                    self.declare(name, *annotation, expr, mutable)?;
                }
                StmtKind::Assign(target, value) => self.assign(target, value)?,
                StmtKind::Call(expr) => {
                    if let ExprKind::Call(name, args) = &expr.kind {
                        self.call(name, args, expr.span)?;
                    } else {
                        self.expr(expr, None)?;
                    }
                }
                StmtKind::PrintText(text) => self.ir.body.push(Inst::PrintText(text.clone())),
                StmtKind::PrintValue(expr) => {
                    if matches!(expr.kind, ExprKind::Borrow(..)) || self.hint(expr) == Some(BYTES) {
                        let base = self.loans.len();
                        let bytes = self.reference(expr, true)?;
                        self.require(bytes, Some(BYTES), expr.span)?;
                        self.ir.body.push(Inst::PrintBytes(bytes));
                        self.loans.truncate(base);
                    } else {
                        let value = self.expr(expr, None)?;
                        self.ir.body.push(Inst::PrintValue(value));
                    }
                }
                StmtKind::Return(expr) => {
                    let result = self.expr(expr, Some(self.ir.result))?;
                    self.ir.body.push(Inst::Return(result));
                    terminated = true;
                }
                StmtKind::Block(body) => terminated = self.block(body)?,
                StmtKind::If(condition, yes, no) => {
                    terminated = self.conditional(condition, yes, no)?;
                }
                StmtKind::While(condition, body) => {
                    let start = self.label();
                    let end = self.label();
                    self.ir.body.push(Inst::Mark(start));
                    let value = self.expr(condition, Some(Type::Bool))?;
                    self.ir.body.push(Inst::JumpIfFalse(value, end));
                    self.loops.push((start, end));
                    if !self.block(body)? {
                        self.ir.body.push(Inst::Jump(start));
                    }
                    self.loops.pop();
                    self.ir.body.push(Inst::Mark(end));
                }
                StmtKind::Break | StmtKind::Continue => {
                    let Some(&(start, end)) = self.loops.last() else {
                        return Err(Diagnostic::new(
                            stmt.span,
                            "break and continue require an enclosing loop",
                        ));
                    };
                    let target = if matches!(stmt.kind, StmtKind::Break) {
                        end
                    } else {
                        start
                    };
                    self.ir.body.push(Inst::Jump(target));
                    terminated = true;
                }
            }
        }
        self.loans.truncate(base);
        for name in self.scopes.pop().unwrap().keys() {
            self.moved.remove(name);
        }
        Ok(terminated)
    }

    fn conditional(&mut self, condition: &Expr, yes: &'a [Stmt], no: &'a [Stmt]) -> Result<bool> {
        let value = self.expr(condition, Some(Type::Bool))?;
        let otherwise = self.label();
        self.ir.body.push(Inst::JumpIfFalse(value, otherwise));
        let before = self.moved.clone();
        let yes_ends = self.block(yes)?;
        let end = if !yes_ends && !no.is_empty() {
            let end = self.label();
            self.ir.body.push(Inst::Jump(end));
            Some(end)
        } else {
            None
        };
        self.ir.body.push(Inst::Mark(otherwise));

        // Both arms start with the same owners. Only arms that fall through
        // can make a binding unavailable after the join.
        let after_yes = std::mem::replace(&mut self.moved, before);
        let no_ends = self.block(no)?;
        if no_ends {
            self.moved = after_yes;
        } else if !yes_ends {
            self.moved.extend(after_yes);
        }
        if let Some(end) = end {
            self.ir.body.push(Inst::Mark(end));
        }
        Ok(yes_ends && no_ends)
    }

    // A number has no intrinsic signedness. Look through arithmetic on either
    // side of an operator before defaulting a literal-only expression to i32.
    fn hint(&self, expr: &Expr) -> Option<Type> {
        match &expr.kind {
            ExprKind::Int(_) => None,
            ExprKind::Bool(_) | ExprKind::Unary(Unary::Not, _) => Some(Type::Bool),
            ExprKind::Unary(Unary::Neg | Unary::BitNot, arg) => self.hint(arg),
            ExprKind::Struct(id, _) => Some(Type::Struct(*id)),
            ExprKind::Field(base, name) => {
                let id = self.hint(base)?.struct_id()?;
                self.layouts[id]
                    .field(name)
                    .ok()
                    .map(|field| field.ty.into())
            }
            ExprKind::SizeOf(_) | ExprKind::AlignOf(_) | ExprKind::OffsetOf(..) => Some(Type::I32),
            ExprKind::Cast(_, target) => Some(*target),
            ExprKind::Var(name) => self
                .lookup(name)
                .map(|b| self.ir.slots[b.slot])
                .or_else(|| self.constants.get(name).map(|v| v.ty)),
            ExprKind::Len(_) => Some(Type::I32),
            ExprKind::Deref(e) => match self.hint(e) {
                Some(Type::Ref(s, _)) => Some(s.into()),
                _ => None,
            },
            ExprKind::Index(e, _) => self.hint(e)?.element().map(Type::from),
            ExprKind::Array(_)
            | ExprKind::Repeat(..)
            | ExprKind::Range(..)
            | ExprKind::Borrow(..) => None,
            ExprKind::Text(_) => Some(BYTES),
            ExprKind::Call(name, _) => builtins::lookup(name)
                .map(|f| f.result)
                .or_else(|| self.functions.get(name.as_str()).map(|f| f.result)),
            ExprKind::Binary(op, _, _) if op.is_comparison() => Some(Type::Bool),
            ExprKind::Binary(_, left, right) => self.hint(left).or_else(|| self.hint(right)),
        }
    }

    fn constant(&mut self, ty: Type, bits: u64) -> Slot {
        let slot = self.slot(ty);
        self.ir.body.push(Inst::Const(slot, bits));
        slot
    }

    /// Test the magnitude before applying a sign so signed MIN always fits.
    /// Keep only the bits that belong to the declared type in the IR.
    fn integer(
        &mut self,
        n: u64,
        negative: bool,
        expected: Option<Type>,
        span: Span,
    ) -> Result<Slot> {
        let ty = expected
            .filter(|ty| ty.integer() && (!negative || ty.signed()))
            .unwrap_or(Type::I32);
        let width = 8 * ty.bytes();
        let mask = u64::MAX >> (64 - width);
        let limit = if ty.signed() {
            (mask >> 1) + u64::from(negative)
        } else {
            mask
        };
        if n > limit {
            let sign = if negative { "-" } else { "" };
            return Err(Diagnostic::new(
                span,
                format!("integer literal {sign}{n} does not fit in {ty}"),
            ));
        }
        Ok(self.constant(ty, if negative { n.wrapping_neg() & mask } else { n }))
    }

    fn call(&mut self, name: &str, args: &[Expr], span: Span) -> Result<Slot> {
        if let Some(function) = builtins::lookup(name) {
            let inputs = self.arguments(name, args, function.params.iter().copied(), span)?;
            let dst = self.slot(function.result);
            self.ir.body.push((function.lower)(dst, &inputs));
            return Ok(dst);
        }
        let Some(&callee) = self.functions.get(name) else {
            return Err(Diagnostic::new(span, format!("unknown function '{name}'")));
        };
        let params = callee.params.iter().map(|(_, ty)| *ty);
        let inputs = self.arguments(name, args, params, span)?;
        let dst = self.slot(callee.result);
        self.ir.body.push(Inst::Call(dst, name.to_owned(), inputs));
        Ok(dst)
    }

    fn arguments(
        &mut self,
        name: &str,
        args: &[Expr],
        params: impl ExactSizeIterator<Item = Type>,
        span: Span,
    ) -> Result<Vec<Slot>> {
        if args.len() != params.len() {
            let message = if name.starts_with("std.io.") {
                format!("'{name}' expects one byte slice")
            } else {
                format!(
                    "wrong number of arguments to '{name}': expected {}, found {}",
                    params.len(),
                    args.len()
                )
            };
            return Err(Diagnostic::new(span, message));
        }
        // A borrowed argument stays live while later arguments are checked.
        let base = self.loans.len();
        let mut inputs = Vec::with_capacity(args.len());
        for (arg, ty) in args.iter().zip(params) {
            let input = if ty.is_ref() {
                let slot = self.reference(arg, true)?;
                self.require(slot, Some(ty), arg.span)?;
                slot
            } else {
                self.expr(arg, Some(ty))?
            };
            inputs.push(input);
        }
        self.loans.truncate(base);
        Ok(inputs)
    }

    fn expr(&mut self, expr: &Expr, expected: Option<Type>) -> Result<Slot> {
        let span = expr.span;
        let slot = match &expr.kind {
            ExprKind::Int(n) => self.integer(*n, false, expected, span)?,
            ExprKind::Bool(value) => self.constant(Type::Bool, u64::from(*value)),
            ExprKind::Struct(..) => {
                return Err(Diagnostic::new(
                    span,
                    "a struct literal must initialize a binding",
                ))
            }
            ExprKind::Field(base, name) => {
                let (ptr, _) = self.field_address(base, name, false)?;
                self.load(ptr)
            }
            ExprKind::SizeOf(id) => self.constant(Type::I32, self.layouts[*id].size as u64),
            ExprKind::AlignOf(id) => self.constant(Type::I32, self.layouts[*id].align as u64),
            ExprKind::OffsetOf(id, name) => {
                let offset = self.layouts[*id].field(name)?.offset;
                self.constant(Type::I32, offset as u64)
            }
            ExprKind::Var(name) => match self.constants.get(name) {
                Some(value) => self.constant(value.ty, value.bits),
                None => self.read_binding(expr)?,
            },
            ExprKind::Cast(arg, target) => {
                let src = self.expr(arg, None)?;
                let ty = self.ir.slots[src];
                if !ty.integer() || !target.integer() {
                    return Err(Diagnostic::new(span, "a cast requires integer types"));
                }
                let dst = self.slot(*target);
                self.ir.body.push(Inst::Cast(dst, src));
                dst
            }
            ExprKind::Index(base, index) => {
                let (ptr, _) = self.index_address(base, index, false)?;
                self.load(ptr)
            }
            ExprKind::Len(base) => {
                let slot = self.sequence_base(base)?.0;
                self.access(slot, false, base.span)?;
                self.length(slot, span)?
            }
            ExprKind::Deref(ptr) => {
                let slot = self.deref(ptr, false)?;
                self.load(slot)
            }
            ExprKind::Range(..) => {
                return Err(Diagnostic::new(
                    span,
                    "borrow a range with & or &mut to create a slice",
                ))
            }
            ExprKind::Array(_) | ExprKind::Repeat(..) => {
                return Err(Diagnostic::new(
                    span,
                    "an array literal must initialize a binding",
                ))
            }
            ExprKind::Borrow(..) => {
                return Err(Diagnostic::new(
                    span,
                    "use a borrow in a reference binding or function argument",
                ))
            }
            ExprKind::Text(_) => {
                return Err(Diagnostic::new(span, "expected a scalar, found &[u8]"))
            }
            ExprKind::Call(name, args) => {
                let result = self.call(name, args, span)?;
                if self.ir.slots[result].is_ref() {
                    return Err(Diagnostic::new(span, "expected a scalar, found &[u8]"));
                }
                result
            }
            ExprKind::Unary(Unary::Neg, arg) if matches!(arg.kind, ExprKind::Int(_)) => {
                let ExprKind::Int(n) = arg.kind else {
                    unreachable!()
                };
                self.integer(n, true, expected, span)?
            }
            ExprKind::Unary(op, arg) => {
                let context = expected.filter(|t| t.integer()).or_else(|| self.hint(arg));
                let ty = match op {
                    Unary::Neg => context.filter(|t| t.signed()).unwrap_or(Type::I32),
                    Unary::BitNot => context.filter(|t| t.integer()).unwrap_or(Type::I32),
                    Unary::Not => Type::Bool,
                };
                let input = self.expr(arg, Some(ty))?;
                let slot = self.slot(ty);
                self.ir.body.push(Inst::Unary(slot, *op, input));
                slot
            }
            ExprKind::Binary(op, left, right) => {
                let context = expected.filter(|ty| !op.is_comparison() && ty.integer());
                let operand = context
                    .or_else(|| self.hint(left))
                    .or_else(|| self.hint(right))
                    .unwrap_or(Type::I32);
                if operand.scalar().is_none() {
                    return Err(Diagnostic::new(span, "operators require scalar values"));
                }
                if operand == Type::Bool && !matches!(op, Binary::Eq | Binary::Ne) {
                    return Err(Diagnostic::new(
                        span,
                        "this operator requires integer operands",
                    ));
                }
                let a = self.expr(left, Some(operand))?;
                let b = self.expr(right, Some(operand))?;
                let ty = if op.is_comparison() {
                    Type::Bool
                } else {
                    operand
                };
                let slot = self.slot(ty);
                self.ir.body.push(Inst::Binary(slot, *op, a, b));
                slot
            }
        };
        self.require(slot, expected, span)?;
        Ok(slot)
    }

    fn type_name(&self, ty: Type) -> String {
        match ty {
            Type::Struct(id) => self.layouts[id].name.clone(),
            Type::StructRef(id, mutable) => format!(
                "&{}{}",
                if mutable { "mut " } else { "" },
                self.layouts[id].name
            ),
            _ => ty.to_string(),
        }
    }

    fn require(&self, slot: Slot, expected: Option<Type>, span: Span) -> Result<()> {
        if let Some(ty) = expected {
            let actual = self.ir.slots[slot];
            if actual != ty {
                return Err(Diagnostic::new(
                    span,
                    format!(
                        "expected {}, found {}",
                        self.type_name(ty),
                        self.type_name(actual)
                    ),
                ));
            }
        }
        Ok(())
    }
}
