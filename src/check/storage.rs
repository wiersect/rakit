//! Rules for owned stack slots, array moves and lexically scoped references.
use super::{Binding, Checker, Loan, Result};
use crate::ast::{Expr, ExprKind, Name, Type, Unary};
use crate::diagnostic::{Diagnostic, Span};
use crate::ir::{Inst, Slot};
use std::collections::HashSet;

impl<'a> Checker<'a> {
    /// A place must refer to storage that will survive its entire borrow.
    pub(super) fn place<'b>(&self, expr: &'b Expr) -> Result<(&'b str, Binding)> {
        let ExprKind::Var(name) = &expr.kind else {
            return Err(Diagnostic::new(expr.span, "expected a named binding"));
        };
        if self.constants.contains_key(name) {
            return Err(Diagnostic::new(
                expr.span,
                format!("constant '{name}' has no writable or borrowable storage"),
            ));
        }
        let binding = self
            .lookup(name)
            .ok_or_else(|| Diagnostic::new(expr.span, format!("unknown binding '{name}'")))?;
        if self.moved.contains(name.as_str()) {
            let kind = if self.ir.slots[binding.slot].struct_id().is_some() {
                "struct"
            } else {
                "array"
            };
            return Err(Diagnostic::new(
                expr.span,
                format!("use of moved {kind} '{name}'"),
            ));
        }
        Ok((name, binding))
    }

    pub(super) fn access(&self, owner: Slot, write: bool, span: Span) -> Result<()> {
        for loan in self.loans.iter().rev().filter(|loan| loan.owner == owner) {
            if loan.exclusive {
                return Err(Diagnostic::new(
                    span,
                    "cannot access this binding during an exclusive borrow",
                ));
            }
            if write {
                return Err(Diagnostic::new(
                    span,
                    "cannot modify, move or exclusively borrow a shared binding",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn declare(
        &mut self,
        name: &'a Name,
        annotation: Option<Type>,
        value: &'a Expr,
        mutable: bool,
    ) -> Result<()> {
        let slot = match &value.kind {
            ExprKind::Borrow(..) => {
                if mutable {
                    return Err(Diagnostic::new(
                        name.span,
                        "use let for reference bindings and &mut for writable access",
                    ));
                }
                self.reference(value, false)?
            }
            ExprKind::Array(elements) => self.array(elements, annotation, value.span)?,
            ExprKind::Struct(id, fields) => self.init_struct(*id, fields, value.span)?,
            ExprKind::Var(_)
                if matches!(self.hint(value), Some(Type::Array(..) | Type::Struct(_))) =>
            {
                let (old, owner) = self.place(value)?;
                self.access(owner.slot, true, value.span)?;
                if owner.loop_depth < self.loops.len() {
                    let kind = if self.ir.slots[owner.slot].struct_id().is_some() {
                        "struct"
                    } else {
                        "array"
                    };
                    return Err(Diagnostic::new(
                        value.span,
                        format!("cannot move an outer {kind} inside a loop, borrow it instead"),
                    ));
                }
                self.moved.insert(old);
                owner.slot
            }
            _ => {
                let src = self.expr(value, annotation)?;
                // A mutable binding needs independent storage, even when its
                // initializer is an immutable parameter.
                if mutable {
                    let dst = self.slot(self.ir.slots[src]);
                    self.ir.body.push(Inst::Copy(dst, src));
                    dst
                } else {
                    src
                }
            }
        };
        self.require(slot, annotation, value.span)?;
        self.bind(name, slot, mutable)
    }

    fn init_struct(
        &mut self,
        id: usize,
        initializers: &[(Name, Expr)],
        span: Span,
    ) -> Result<Slot> {
        let layout = &self.layouts[id];
        let mut seen = HashSet::new();
        let mut values = Vec::with_capacity(initializers.len());
        // Evaluate in source order even when it differs from declaration order.
        for (name, expr) in initializers {
            let field = layout.field(name)?;
            if !seen.insert(name.text.as_str()) {
                return Err(Diagnostic::new(
                    name.span,
                    format!("duplicate initializer for '{}'", name.text),
                ));
            }
            let value = self.expr(expr, Some(field.ty.into()))?;
            values.push((field.offset, value));
        }
        for field in &layout.fields {
            if !seen.contains(field.name.as_str()) {
                return Err(Diagnostic::new(
                    span,
                    format!("missing field '{}' in '{}'", field.name, layout.name),
                ));
            }
        }
        let dst = self.slot(Type::Struct(id));
        self.ir.body.push(Inst::InitStruct(dst, values));
        Ok(dst)
    }

    pub(super) fn field_address(
        &mut self,
        base: &Expr,
        name: &Name,
        write: bool,
    ) -> Result<(Slot, Slot)> {
        let (_, binding) = self.place(base)?;
        let slot = binding.slot;
        let (id, writable) = match self.ir.slots[slot] {
            Type::Struct(id) => (id, binding.mutable),
            Type::StructRef(id, mutable) => (id, mutable),
            _ => {
                return Err(Diagnostic::new(
                    base.span,
                    "field access requires a struct or struct reference",
                ))
            }
        };
        if write && !writable {
            return Err(Diagnostic::new(
                base.span,
                "cannot modify an immutable struct or shared struct reference",
            ));
        }
        self.access(slot, write, base.span)?;
        let field = self.layouts[id].field(name)?;
        let ptr = self.slot(Type::Ref(field.ty, write));
        self.ir.body.push(Inst::FieldAddr(ptr, slot, field.offset));
        Ok((ptr, slot))
    }

    fn array(&mut self, elements: &[Expr], annotation: Option<Type>, span: Span) -> Result<Slot> {
        let element = if let Some(Type::Array(s, len)) = annotation {
            if len != elements.len() {
                return Err(Diagnostic::new(
                    span,
                    format!("expected {len} array elements, found {}", elements.len()),
                ));
            }
            Type::from(s)
        } else {
            elements
                .iter()
                .find_map(|item| self.hint(item))
                .unwrap_or(Type::I32)
        };
        let scalar = element
            .scalar()
            .ok_or_else(|| Diagnostic::new(span, "array elements must be scalars"))?;
        let mut values = Vec::with_capacity(elements.len());
        for item in elements {
            values.push(self.expr(item, Some(element))?);
        }
        let dst = self.slot(Type::Array(scalar, elements.len()));
        self.ir.body.push(Inst::InitArray(dst, values));
        Ok(dst)
    }

    pub(super) fn read_binding(&mut self, expr: &Expr) -> Result<Slot> {
        let (_, binding) = self.place(expr)?;
        self.access(binding.slot, false, expr.span)?;
        let ty = self.ir.slots[binding.slot];
        if ty.is_ref() {
            return Err(Diagnostic::new(
                expr.span,
                "references cannot be copied, dereference a scalar or index an array",
            ));
        }
        if ty.scalar().is_none() {
            return Err(Diagnostic::new(
                expr.span,
                format!("expected a scalar, found {}", self.type_name(ty)),
            ));
        }
        if !binding.mutable {
            return Ok(binding.slot);
        }
        // Later operands can mutate the binding through a call. Snapshot it now.
        let dst = self.slot(ty);
        self.ir.body.push(Inst::Copy(dst, binding.slot));
        Ok(dst)
    }

    pub(super) fn assign(&mut self, target: &Expr, value: &Expr) -> Result<()> {
        let ptr = match &target.kind {
            ExprKind::Var(_) => {
                let (name, binding) = self.place(target)?;
                if !binding.mutable {
                    return Err(Diagnostic::new(
                        target.span,
                        format!("cannot assign to immutable binding '{name}'"),
                    ));
                }
                self.access(binding.slot, true, target.span)?;
                let ty = self.ir.slots[binding.slot];
                if ty.scalar().is_none() {
                    return Err(Diagnostic::new(
                        target.span,
                        "assign to an individual array element or struct field",
                    ));
                }
                let src = self.expr(value, Some(ty))?;
                self.ir.body.push(Inst::Copy(binding.slot, src));
                return Ok(());
            }
            ExprKind::Field(base, field) => self.field_address(base, field, true)?.0,
            ExprKind::Index(base, index) => self.index_address(base, index, true)?.0,
            ExprKind::Deref(ptr) => self.deref(ptr, true)?,
            _ => return Err(Diagnostic::new(target.span, "invalid assignment target")),
        };
        let Type::Ref(s, true) = self.ir.slots[ptr] else {
            unreachable!()
        };
        let src = self.expr(value, Some(s.into()))?;
        self.ir.body.push(Inst::Store(ptr, src));
        Ok(())
    }

    /// A loan is attached to the owner, including for an individual element.
    /// An existing pointer can also be lent to a call for its duration.
    pub(super) fn reference(&mut self, expr: &Expr, argument: bool) -> Result<Slot> {
        let ExprKind::Borrow(exclusive, target) = &expr.kind else {
            if argument && matches!(expr.kind, ExprKind::Var(_)) {
                let (_, binding) = self.place(expr)?;
                let ty = self.ir.slots[binding.slot];
                if ty.is_ref() {
                    let exclusive = matches!(
                        ty,
                        Type::Ref(_, true) | Type::ArrayRef(_, _, true) | Type::StructRef(_, true)
                    );
                    self.access(binding.slot, exclusive, expr.span)?;
                    self.loans.push(Loan {
                        owner: binding.slot,
                        exclusive,
                    });
                    return Ok(binding.slot);
                }
            }
            return Err(Diagnostic::new(
                expr.span,
                "expected a reference argument using & or &mut",
            ));
        };
        let exclusive = *exclusive;
        let (ptr, owner) = match &target.kind {
            ExprKind::Field(base, name) => self.field_address(base, name, exclusive)?,
            ExprKind::Index(base, index) => self.index_address(base, index, exclusive)?,
            ExprKind::Var(_) => {
                let (name, binding) = self.place(target)?;
                let owner = binding.slot;
                if exclusive && !binding.mutable {
                    return Err(Diagnostic::new(
                        target.span,
                        format!("cannot mutably borrow immutable binding '{name}'"),
                    ));
                }
                self.access(owner, exclusive, target.span)?;
                let ty = match self.ir.slots[owner] {
                    Type::Array(s, n) => Type::ArrayRef(s, n, exclusive),
                    Type::Struct(id) => Type::StructRef(id, exclusive),
                    ty => Type::Ref(
                        ty.scalar().ok_or_else(|| {
                            Diagnostic::new(
                                target.span,
                                "a reference cannot point to another reference",
                            )
                        })?,
                        exclusive,
                    ),
                };
                let ptr = self.slot(ty);
                self.ir.body.push(Inst::Address(ptr, owner));
                (ptr, owner)
            }
            _ => {
                return Err(Diagnostic::new(
                    target.span,
                    "borrow a named binding, array element or struct field",
                ))
            }
        };
        self.loans.push(Loan { owner, exclusive });
        Ok(ptr)
    }

    pub(super) fn deref(&self, pointer: &Expr, write: bool) -> Result<Slot> {
        let (_, binding) = self.place(pointer)?;
        let Type::Ref(_, exclusive) = self.ir.slots[binding.slot] else {
            return Err(Diagnostic::new(
                pointer.span,
                "dereference requires a scalar reference",
            ));
        };
        if write && !exclusive {
            return Err(Diagnostic::new(
                pointer.span,
                "cannot write through a shared reference",
            ));
        }
        self.access(binding.slot, write, pointer.span)?;
        Ok(binding.slot)
    }

    pub(super) fn load(&mut self, ptr: Slot) -> Slot {
        let Type::Ref(s, _) = self.ir.slots[ptr] else {
            unreachable!()
        };
        let dst = self.slot(s.into());
        self.ir.body.push(Inst::Load(dst, ptr));
        dst
    }

    pub(super) fn index_address(
        &mut self,
        base: &Expr,
        index: &Expr,
        write: bool,
    ) -> Result<(Slot, Slot)> {
        let (_, binding) = self.place(base)?;
        let slot = binding.slot;
        let (element, len, writable) = match self.ir.slots[slot] {
            Type::Array(s, n) => (s, n, binding.mutable),
            Type::ArrayRef(s, n, mutable) => (s, n, mutable),
            _ => {
                return Err(Diagnostic::new(
                    base.span,
                    "indexing requires an array or array reference",
                ))
            }
        };
        if write && !writable {
            return Err(Diagnostic::new(
                base.span,
                "cannot modify an immutable array or a shared array reference",
            ));
        }
        self.access(slot, write, base.span)?;
        let outside = match &index.kind {
            ExprKind::Int(n) => *n >= len as u64,
            ExprKind::Unary(Unary::Neg, n) => matches!(n.kind, ExprKind::Int(m) if m != 0),
            _ => false,
        };
        if outside {
            return Err(Diagnostic::new(
                index.span,
                format!("index out of bounds for array of length {len}"),
            ));
        }
        let i = self.expr(index, None)?;
        if !matches!(self.ir.slots[i], Type::I32 | Type::U32) {
            return Err(Diagnostic::new(
                index.span,
                "array index must be i32 or u32",
            ));
        }
        let ptr = self.slot(Type::Ref(element, write));
        self.ir.body.push(Inst::IndexAddr(ptr, slot, i));
        Ok((ptr, slot))
    }
}
