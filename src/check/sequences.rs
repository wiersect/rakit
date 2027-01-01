//! Type and bounds checks shared by fixed arrays and borrowed slices.
use super::{Checker, Result};
use crate::ast::{Element, Expr, ExprKind, Type, Unary};
use crate::diagnostic::{Diagnostic, Span};
use crate::ir::{Inst, Slot};

fn literal(expr: &Expr) -> Option<i128> {
    match &expr.kind {
        ExprKind::Int(n) => Some(i128::from(*n)),
        ExprKind::Unary(Unary::Neg, arg) => match arg.kind {
            ExprKind::Int(n) => Some(-i128::from(n)),
            _ => None,
        },
        _ => None,
    }
}

impl<'a> Checker<'a> {
    fn array_element(
        &self,
        items: &[Expr],
        n: usize,
        annotation: Option<Type>,
        span: Span,
    ) -> Result<Element> {
        if let Some(Type::Array(s, len)) = annotation {
            if len != n {
                return Err(Diagnostic::new(
                    span,
                    format!("expected {len} array elements, found {n}"),
                ));
            }
            return Ok(s);
        }
        let inferred = items
            .iter()
            .find_map(|item| self.hint(item))
            .unwrap_or(Type::I32);
        match inferred {
            Type::Struct(id) => Ok(Element::Struct(id)),
            ty => ty
                .scalar()
                .map(Element::Scalar)
                .ok_or_else(|| Diagnostic::new(span, "array elements must be scalars or structs")),
        }
    }

    fn element_value(&mut self, item: &'a Expr, element: Element) -> Result<Slot> {
        match element {
            Element::Scalar(s) => self.expr(item, Some(s.into())),
            Element::Struct(id) => self.struct_value(item, id),
        }
    }

    pub(super) fn array(
        &mut self,
        elements: &'a [Expr],
        annotation: Option<Type>,
        span: Span,
    ) -> Result<Slot> {
        let element = self.array_element(elements, elements.len(), annotation, span)?;
        let mut values = Vec::with_capacity(elements.len());
        for item in elements {
            values.push(self.element_value(item, element)?);
        }
        let dst = self.slot(Type::Array(element, elements.len()));
        self.ir.body.push(Inst::InitArray(dst, values));
        Ok(dst)
    }

    pub(super) fn repeat(
        &mut self,
        item: &'a Expr,
        n: usize,
        annotation: Option<Type>,
        span: Span,
    ) -> Result<Slot> {
        let element = self.array_element(std::slice::from_ref(item), n, annotation, span)?;
        // Evaluate once even when the initializer has side effects.
        let value = self.element_value(item, element)?;
        let dst = self.slot(Type::Array(element, n));
        self.ir.body.push(Inst::Repeat(dst, value));
        Ok(dst)
    }

    pub(super) fn length(&mut self, slot: Slot, span: Span) -> Result<Slot> {
        let ty = self.ir.slots[slot];
        if let Some(len) = ty.len() {
            return Ok(self.constant(Type::I32, len as u64));
        }
        if matches!(ty, Type::Slice(..)) {
            let dst = self.slot(Type::I32);
            self.ir.body.push(Inst::Len(dst, slot));
            return Ok(dst);
        }
        Err(Diagnostic::new(
            span,
            ".len requires an array, array reference or slice",
        ))
    }

    pub(super) fn sequence_base(&mut self, base: &Expr) -> Result<(Slot, bool)> {
        if self.is_byte_source(base) {
            return Ok((self.reference(base, false)?, false));
        }
        let (_, binding) = self.place(base)?;
        Ok((binding.slot, binding.mutable))
    }

    fn sequence(&mut self, base: &Expr, write: bool) -> Result<(Slot, Element)> {
        let (slot, mutable) = self.sequence_base(base)?;
        let (element, writable) = match self.ir.slots[slot] {
            Type::Array(s, _) => (s, mutable),
            Type::ArrayRef(s, _, mutable) | Type::Slice(s, mutable) => (s, mutable),
            _ => {
                return Err(Diagnostic::new(
                    base.span,
                    "indexing requires an array, array reference or slice",
                ))
            }
        };
        if write && !writable {
            return Err(Diagnostic::new(
                base.span,
                "cannot modify an immutable array, shared array reference or shared slice",
            ));
        }
        self.access(slot, write, base.span)?;
        Ok((slot, element))
    }

    fn subscript(&mut self, expr: &Expr, len: Option<usize>, endpoint: bool) -> Result<Slot> {
        let kind = if endpoint {
            "slice endpoint"
        } else {
            "array index"
        };
        if let Some(n) = literal(expr) {
            // The endpoint just past the final element is valid for a range.
            if n < 0 {
                return Err(Diagnostic::new(
                    expr.span,
                    format!("{kind} out of bounds: {n} is negative"),
                ));
            }
            if let Some(size) = len {
                if n > size as i128 || (!endpoint && n == size as i128) {
                    return Err(Diagnostic::new(
                        expr.span,
                        format!("{kind} out of bounds for array of length {size}"),
                    ));
                }
            }
        }
        let i = self.expr(expr, None)?;
        if !matches!(self.ir.slots[i], Type::I32 | Type::U32) {
            return Err(Diagnostic::new(
                expr.span,
                format!("{kind} must be i32 or u32"),
            ));
        }
        Ok(i)
    }

    pub(super) fn index_address(
        &mut self,
        base: &Expr,
        index: &Expr,
        write: bool,
    ) -> Result<(Slot, Slot)> {
        let (slot, element) = self.sequence(base, write)?;
        let i = self.subscript(index, self.ir.slots[slot].len(), false)?;
        let ptr = self.slot(match element {
            Element::Scalar(s) => Type::Ref(s, write),
            Element::Struct(id) => Type::StructRef(id, write),
        });
        self.ir.body.push(Inst::IndexAddr(ptr, slot, i));
        Ok((ptr, slot))
    }

    pub(super) fn slice(
        &mut self,
        base: &Expr,
        start: Option<&Expr>,
        end: Option<&Expr>,
        exclusive: bool,
    ) -> Result<(Slot, Slot)> {
        let (slot, element) = self.sequence(base, exclusive)?;
        let len = self.ir.slots[slot].len();
        if let (Some(lo), Some(hi)) = (start.and_then(literal), end.and_then(literal)) {
            if lo > hi {
                return Err(Diagnostic::new(base.span, "slice start exceeds its end"));
            }
        }
        // Bounds evaluate from left to right before the new loan starts.
        let lo = match start {
            Some(expr) => self.subscript(expr, len, true)?,
            None => self.constant(Type::I32, 0),
        };
        let hi = match end {
            Some(expr) => self.subscript(expr, len, true)?,
            None => self.length(slot, base.span)?,
        };
        let dst = self.slot(Type::Slice(element, exclusive));
        self.ir.body.push(Inst::Slice(dst, slot, lo, hi));
        Ok((dst, slot))
    }
}
