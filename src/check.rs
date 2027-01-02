//! Resolve names, check types and control flow, and lower into typed slots.
use crate::ast::{
    self, Binary, Element, Expr, ExprKind, Logical, Name, Stmt, StmtKind, Type, Unary,
};
use crate::builtins::{self, BYTES};
use crate::constants::Value;
use crate::diagnostic::{Diagnostic, Span};
use crate::ir::{Function, Inst, Label, Slot};
use crate::layout::Layout;
use calls::Deferred;
use std::collections::{HashMap, HashSet};

mod calls;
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

#[derive(Clone, Copy)]
struct Loop {
    continue_to: Label,
    end: Label,
    defer_base: usize,
}

struct Checker<'a> {
    functions: &'a Signatures<'a>,
    layouts: &'a [Layout],
    constants: &'a Constants,
    scopes: Vec<HashMap<&'a str, Binding>>,
    loans: Vec<Loan>,
    moved: HashSet<&'a str>,
    loops: Vec<Loop>,
    deferred: Vec<Deferred>,
    cleanup: Vec<Inst>,
    return_target: Option<(Slot, Label)>,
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
            deferred: Vec::new(),
            cleanup: Vec::new(),
            return_target: None,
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
        self.ir.body.append(&mut self.cleanup);
        if let Some((slot, label)) = self.return_target {
            self.ir.body.push(Inst::Mark(label));
            self.ir.body.push(Inst::Return(slot));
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
        let defer_base = self.deferred.len();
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
                StmtKind::Assign(target, value) => self.assign(target, None, value)?,
                StmtKind::Update(target, op, value) => self.assign(target, Some(*op), value)?,
                StmtKind::Call(_) | StmtKind::PrintText(_) | StmtKind::PrintValue(_) => {
                    self.call_statement(&stmt.kind, false)?;
                }
                StmtKind::Defer(action) => self.call_statement(action, true)?,
                StmtKind::Return(expr) => {
                    let result = self.expr(expr, Some(self.ir.result))?;
                    self.return_value(result);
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
                    self.loops.push(Loop {
                        continue_to: start,
                        end,
                        defer_base: self.deferred.len(),
                    });
                    if !self.block(body)? {
                        self.ir.body.push(Inst::Jump(start));
                    }
                    self.loops.pop();
                    self.ir.body.push(Inst::Mark(end));
                }
                StmtKind::For(name, low, high, body) => {
                    self.range_loop(name, low, high, body)?;
                }
                StmtKind::Break | StmtKind::Continue => {
                    let Some(&current) = self.loops.last() else {
                        return Err(Diagnostic::new(
                            stmt.span,
                            "break and continue require an enclosing loop",
                        ));
                    };
                    let target = if matches!(stmt.kind, StmtKind::Break) {
                        current.end
                    } else {
                        current.continue_to
                    };
                    self.exit_to(current.defer_base, target);
                    terminated = true;
                }
            }
        }
        self.finish_scope(defer_base, terminated);
        self.loans.truncate(base);
        for name in self.scopes.pop().unwrap().keys() {
            self.moved.remove(name);
        }
        Ok(terminated)
    }

    fn range_loop(
        &mut self,
        name: &'a Name,
        low: &Expr,
        high: &Expr,
        body: &'a [Stmt],
    ) -> Result<()> {
        let ty = self
            .hint(low)
            .or_else(|| self.hint(high))
            .unwrap_or(Type::I32);
        if !ty.integer() {
            return Err(Diagnostic::new(
                Span::new(low.span.start, high.span.end),
                "for loop bounds must be integers",
            ));
        }
        // Both endpoints run once before the first test. A bound may be
        // an immutable binding, so the counter always needs its own slot.
        let initial = self.expr(low, Some(ty))?;
        let index = self.slot(ty);
        self.ir.body.push(Inst::Copy(index, initial));
        let limit = self.expr(high, Some(ty))?;
        let one = self.constant(ty, 1);
        let more = self.slot(Type::Bool);
        let test = self.label();
        let advance = self.label();
        let end = self.label();
        self.ir.body.push(Inst::Mark(test));
        self.ir
            .body
            .push(Inst::Binary(more, Binary::Lt, index, limit));
        self.ir.body.push(Inst::JumpIfFalse(more, end));

        self.loops.push(Loop {
            continue_to: advance,
            end,
            defer_base: self.deferred.len(),
        });
        self.scopes.push(HashMap::new());
        self.bind(name, index, false)?;
        self.block(body)?;
        self.scopes.pop();
        self.loops.pop();

        // Both fallthrough and continue reach this point after cleanup.
        // The strict comparison guarantees index + 1 fits even at MAX.
        self.ir.body.push(Inst::Mark(advance));
        self.ir
            .body
            .push(Inst::Binary(index, Binary::Add, index, one));
        self.ir.body.push(Inst::Jump(test));
        self.ir.body.push(Inst::Mark(end));
        Ok(())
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
            ExprKind::Byte(_) => Some(Type::U8),
            ExprKind::Bool(_) | ExprKind::Unary(Unary::Not, _) | ExprKind::Logical(..) => {
                Some(Type::Bool)
            }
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

    fn logical(&mut self, op: Logical, left: &Expr, right: &Expr) -> Result<Slot> {
        let lhs = self.expr(left, Some(Type::Bool))?;
        // An immutable left operand can be a parameter or a named local.
        // Keep the result in its own slot so the right arm cannot overwrite it.
        let result = self.slot(Type::Bool);
        let end = self.label();
        self.ir.body.push(Inst::Copy(result, lhs));
        match op {
            Logical::And => self.ir.body.push(Inst::JumpIfFalse(lhs, end)),
            Logical::Or => {
                let evaluate_right = self.label();
                self.ir.body.push(Inst::JumpIfFalse(lhs, evaluate_right));
                self.ir.body.push(Inst::Jump(end));
                self.ir.body.push(Inst::Mark(evaluate_right));
            }
        }
        let rhs = self.expr(right, Some(Type::Bool))?;
        self.ir.body.push(Inst::Copy(result, rhs));
        self.ir.body.push(Inst::Mark(end));
        Ok(result)
    }

    fn expr(&mut self, expr: &Expr, expected: Option<Type>) -> Result<Slot> {
        let span = expr.span;
        let slot = match &expr.kind {
            ExprKind::Int(n) => self.integer(*n, false, expected, span)?,
            ExprKind::Byte(value) => self.constant(Type::U8, u64::from(*value)),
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
                if matches!(self.ir.slots[ptr], Type::StructRef(..)) {
                    return Err(Diagnostic::new(span, "cannot move a struct out of an array or slice, borrow the element or read a field"));
                }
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
            ExprKind::Logical(op, left, right) => self.logical(*op, left, right)?,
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
            Type::Array(Element::Struct(id), n) => format!("[{}; {n}]", self.layouts[id].name),
            Type::ArrayRef(Element::Struct(id), n, mutable) => format!(
                "&{}[{}; {n}]",
                if mutable { "mut " } else { "" },
                self.layouts[id].name
            ),
            Type::Slice(Element::Struct(id), mutable) => format!(
                "&{}[{}]",
                if mutable { "mut " } else { "" },
                self.layouts[id].name
            ),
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
