//! Rules for owned stack slots, array moves and lexically scoped references.
use super::{Binding, Checker, Loan, Result};
use crate::ast::{Binary, Expr, ExprKind, Name, Type};
use crate::builtins::BYTES;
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
            _ if matches!(value.kind, ExprKind::Borrow(..)) || self.is_byte_source(value) => {
                if mutable {
                    return Err(Diagnostic::new(
                        name.span,
                        "use let for reference bindings and &mut for writable access",
                    ));
                }
                self.reference(value, false)?
            }
            ExprKind::Array(elements) => self.array(elements, annotation, value.span)?,
            ExprKind::Repeat(item, n) => self.repeat(item, *n, annotation, value.span)?,
            ExprKind::Struct(id, fields) => self.init_struct(*id, fields, value.span)?,
            ExprKind::Var(_)
                if matches!(self.hint(value), Some(Type::Array(..) | Type::Struct(_))) =>
            {
                self.move_owned(value)?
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

    fn move_owned(&mut self, value: &'a Expr) -> Result<Slot> {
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
        Ok(owner.slot)
    }

    /// Array elements accept a fresh literal or an owned struct. An indexed
    /// read would leave a hole in the source array, so it is never a move.
    pub(super) fn struct_value(&mut self, value: &'a Expr, id: usize) -> Result<Slot> {
        let src = match &value.kind {
            ExprKind::Struct(kind, fields) => self.init_struct(*kind, fields, value.span)?,
            ExprKind::Var(_) if matches!(self.hint(value), Some(Type::Struct(_))) => {
                self.move_owned(value)?
            }
            ExprKind::Index(..) => {
                return Err(Diagnostic::new(
                    value.span,
                    "cannot move a struct out of an array or slice, borrow the element instead",
                ));
            }
            _ => {
                return Err(Diagnostic::new(
                    value.span,
                    format!(
                        "expected a {} struct literal or a named struct to move",
                        self.layouts[id].name
                    ),
                ))
            }
        };
        self.require(src, Some(Type::Struct(id)), value.span)?;
        Ok(src)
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
        // For records[i].field, the temporary element pointer supplies
        // the address, but loans still belong to the entire sequence.
        let (slot, owner, writable) = if let ExprKind::Index(sequence, index) = &base.kind {
            let (ptr, owner) = self.index_address(sequence, index, write)?;
            (ptr, owner, write)
        } else {
            let (_, binding) = self.place(base)?;
            let slot = binding.slot;
            let writable = match self.ir.slots[slot] {
                Type::StructRef(_, mutable) => mutable,
                _ => binding.mutable,
            };
            self.access(slot, write, base.span)?;
            (slot, slot, writable)
        };
        let id = self.ir.slots[slot].struct_id().ok_or_else(|| {
            Diagnostic::new(
                base.span,
                "field access requires a struct or struct reference",
            )
        })?;
        if write && !writable {
            return Err(Diagnostic::new(
                base.span,
                "cannot modify an immutable struct or shared struct reference",
            ));
        }
        let field = self.layouts[id].field(name)?;
        let ptr = self.slot(Type::Ref(field.ty, write));
        self.ir.body.push(Inst::FieldAddr(ptr, slot, field.offset));
        Ok((ptr, owner))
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

    pub(super) fn assign(
        &mut self,
        target: &Expr,
        update: Option<Binary>,
        value: &'a Expr,
    ) -> Result<()> {
        // Compute the destination once, including any calls in the index.
        let dst = match &target.kind {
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
                binding.slot
            }
            ExprKind::Field(base, field) => self.field_address(base, field, true)?.0,
            ExprKind::Index(base, index) => self.index_address(base, index, true)?.0,
            ExprKind::Deref(ptr) => self.deref(ptr, true)?,
            _ => return Err(Diagnostic::new(target.span, "invalid assignment target")),
        };
        let destination = self.ir.slots[dst];
        let ty = match destination {
            Type::StructRef(id, true) if update.is_none() => {
                let src = self.struct_value(value, id)?;
                self.ir.body.push(Inst::StoreStruct(dst, src));
                return Ok(());
            }
            Type::Ref(s, true) => s.into(),
            ty => ty,
        };
        let src = if let Some(op) = update {
            if !ty.integer() {
                return Err(Diagnostic::new(
                    target.span,
                    "compound assignment requires an integer target",
                ));
            }
            // A call in the right operand may mutate the same storage.
            // Capture the old value before evaluating that operand.
            let old = if destination.is_ref() {
                self.load(dst)
            } else {
                let snapshot = self.slot(ty);
                self.ir.body.push(Inst::Copy(snapshot, dst));
                snapshot
            };
            let rhs = self.expr(value, Some(ty))?;
            let result = self.slot(ty);
            self.ir.body.push(Inst::Binary(result, op, old, rhs));
            result
        } else {
            self.expr(value, Some(ty))?
        };
        self.ir.body.push(if destination.is_ref() {
            Inst::Store(dst, src)
        } else {
            Inst::Copy(dst, src)
        });
        Ok(())
    }

    // Literal bytes and the initial process arguments outlive all local
    // borrows. Only their read-only slice descriptors occupy local slots.
    pub(super) fn is_byte_source(&self, expr: &Expr) -> bool {
        matches!(expr.kind, ExprKind::Text(_) | ExprKind::Call(..))
            && self.hint(expr) == Some(BYTES)
    }

    /// A loan is attached to the owner, including for an individual element.
    /// An existing pointer can also be lent to a call for its duration.
    pub(super) fn reference(&mut self, expr: &Expr, argument: bool) -> Result<Slot> {
        if let ExprKind::Text(text) = &expr.kind {
            if text.len() > i32::MAX as usize {
                return Err(Diagnostic::new(
                    expr.span,
                    "text length exceeds the slice limit",
                ));
            }
            let dst = self.slot(BYTES);
            self.ir.body.push(Inst::Bytes(dst, text.clone()));
            return Ok(dst);
        }
        if let ExprKind::Call(name, args) = &expr.kind {
            if self.is_byte_source(expr) {
                return self.call(name, args, expr.span);
            }
        }
        let ExprKind::Borrow(exclusive, target) = &expr.kind else {
            if argument && matches!(expr.kind, ExprKind::Var(_)) {
                let (_, binding) = self.place(expr)?;
                let ty = self.ir.slots[binding.slot];
                if ty.is_ref() {
                    let exclusive = matches!(
                        ty,
                        Type::Ref(_, true)
                            | Type::ArrayRef(_, _, true)
                            | Type::StructRef(_, true)
                            | Type::Slice(_, true)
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
            ExprKind::Range(base, start, end) => {
                self.slice(base, start.as_deref(), end.as_deref(), exclusive)?
            }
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
}
