//! Evaluate call arguments and lower lexical cleanup paths into ordinary IR.
use super::{Checker, Result};
use crate::ast::{Expr, ExprKind, StmtKind, Type};
use crate::builtins::{self, BYTES};
use crate::diagnostic::{Diagnostic, Span};
use crate::ir::{Inst, Label, Slot};

pub(super) struct Deferred {
    action: Inst,
    // At most three destinations: return, break and continue.
    exits: Vec<(Label, Label)>,
}

impl Checker<'_> {
    pub(super) fn call(&mut self, name: &str, args: &[Expr], span: Span) -> Result<Slot> {
        let base = self.loans.len();
        let (dst, action) = self.prepare_call(name, args, span)?;
        self.ir.body.push(action);
        self.loans.truncate(base);
        Ok(dst)
    }

    pub(super) fn call_statement(&mut self, stmt: &StmtKind, deferred: bool) -> Result<()> {
        let base = self.loans.len();
        let action = match stmt {
            StmtKind::Call(Expr {
                kind: ExprKind::Call(name, args),
                span,
            }) => self.prepare_call(name, args, *span)?.1,
            StmtKind::PrintText(text) => Inst::PrintText(text.clone()),
            StmtKind::PrintValue(expr) => {
                if matches!(expr.kind, ExprKind::Borrow(..)) || self.hint(expr) == Some(BYTES) {
                    let bytes = self.reference(expr, true)?;
                    self.require(bytes, Some(BYTES), expr.span)?;
                    Inst::PrintBytes(bytes)
                } else {
                    Inst::PrintValue(self.expr(expr, None)?)
                }
            }
            _ => unreachable!("only calls and println can be deferred"),
        };
        if deferred {
            self.deferred.push(Deferred {
                action,
                exits: Vec::new(),
            });
        } else {
            self.ir.body.push(action);
            self.loans.truncate(base);
        }
        Ok(())
    }

    // Evaluate operands now, leaving the final call instruction and its
    // argument loans with the caller until it decides when to emit the call.
    fn prepare_call(&mut self, name: &str, args: &[Expr], span: Span) -> Result<(Slot, Inst)> {
        if let Some(function) = builtins::lookup(name) {
            let inputs = self.arguments(name, args, function.params.iter().copied(), span)?;
            let dst = self.slot(function.result);
            return Ok((dst, (function.lower)(dst, &inputs)));
        }
        let Some(&callee) = self.functions.get(name) else {
            return Err(Diagnostic::new(span, format!("unknown function '{name}'")));
        };
        let params = callee.params.iter().map(|(_, ty)| *ty);
        let inputs = self.arguments(name, args, params, span)?;
        let dst = self.slot(callee.result);
        Ok((dst, Inst::Call(dst, name.to_owned(), inputs)))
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
        Ok(inputs)
    }

    pub(super) fn finish_scope(&mut self, base: usize, terminated: bool) {
        // Early exits already branch to their own cleanup paths.
        if terminated {
            self.deferred.truncate(base);
        } else {
            self.ir
                .body
                .extend(self.deferred.drain(base..).rev().map(|d| d.action));
        }
    }

    pub(super) fn return_value(&mut self, value: Slot) {
        if self.deferred.is_empty() {
            self.ir.body.push(Inst::Return(value));
            return;
        }
        // Preserve the computed scalar across calls that clobber registers.
        let (saved, target) = match self.return_target {
            Some(pair) => pair,
            None => {
                let pair = (self.slot(self.ir.result), self.label());
                self.return_target = Some(pair);
                pair
            }
        };
        self.ir.body.push(Inst::Copy(saved, value));
        self.exit_to(0, target);
    }

    /// Emit only the new portion of a cleanup path. Sharing the suffix
    /// prevents quadratic IR growth across many successive early returns.
    pub(super) fn exit_to(&mut self, base: usize, mut target: Label) {
        let mut first = None;
        for i in (base..self.deferred.len()).rev() {
            if let Some(&(_, entry)) = self.deferred[i]
                .exits
                .iter()
                .find(|&&(dest, _)| dest == target)
            {
                target = entry;
                break;
            }
            let entry = self.label();
            first.get_or_insert(entry);
            self.deferred[i].exits.push((target, entry));
            self.cleanup.push(Inst::Mark(entry));
            self.cleanup.push(self.deferred[i].action.clone());
        }
        if let Some(entry) = first {
            self.cleanup.push(Inst::Jump(target));
            self.ir.body.push(Inst::Jump(entry));
        } else {
            self.ir.body.push(Inst::Jump(target));
        }
    }
}
