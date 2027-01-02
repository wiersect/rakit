//! Bind an imported name to its defining module. The checker sees one
//! program with distinct names even when two modules have identical helpers.
use super::{Exports, Result};
use crate::ast::{Element, Expr, ExprKind, Module, Name, Stmt, StmtKind};
use crate::diagnostic::{Diagnostic, Span};
use std::collections::{HashMap, HashSet};

type Dependencies<'a> = HashMap<&'a str, (&'a str, &'a Exports)>;

pub(super) fn qualify(
    module: &mut Module,
    path: &str,
    offset: usize,
    imports: Dependencies<'_>,
) -> Result<Exports> {
    let scope = Scope {
        path,
        imports,
        constants: module
            .constants
            .iter()
            .map(|c| c.name.text.clone())
            .collect(),
    };
    let mut exports = Exports::default();
    exports
        .functions
        .extend(crate::builtins::exports(path).map(str::to_owned));
    for (i, def) in module.structs.iter_mut().enumerate() {
        if def.public {
            exports.types.insert(def.name.text.clone(), offset + i);
        }
        scope.declaration(&mut def.name)?;
    }
    for def in &mut module.constants {
        if def.public {
            exports.constants.insert(def.name.text.clone());
        }
        scope.declaration(&mut def.name)?;
        scope.expression(&mut def.value)?;
    }
    for function in &mut module.functions {
        if function.public {
            exports.functions.insert(function.name.text.clone());
            for (param, ty) in &function.params {
                // A sequence in a public signature exposes its element type.
                let id = match ty.element() {
                    Some(Element::Struct(id)) => Some(id),
                    _ => ty.struct_id(),
                };
                if let Some(id) = id {
                    if id >= offset && !module.structs[id - offset].public {
                        return Err(Diagnostic::new(
                            param.span,
                            "a public signature cannot expose a private struct",
                        ));
                    }
                }
            }
        }
        scope.declaration(&mut function.name)?;
        for (name, _) in &mut function.params {
            scope.local(name)?;
        }
        scope.block(&mut function.body)?;
    }
    Ok(exports)
}

struct Scope<'a> {
    path: &'a str,
    imports: Dependencies<'a>,
    constants: HashSet<String>,
}

impl Scope<'_> {
    fn declaration(&self, name: &mut Name) -> Result<()> {
        if self.imports.contains_key(name.text.as_str()) {
            return Err(Diagnostic::new(
                name.span,
                format!("'{}' conflicts with a module alias", name.text),
            ));
        }
        self.prefix(&mut name.text);
        Ok(())
    }

    fn local(&self, name: &mut Name) -> Result<()> {
        if self.constants.contains(&name.text) {
            return Err(Diagnostic::new(
                name.span,
                format!("cannot shadow constant '{}'", name.text),
            ));
        }
        self.declaration(name)
    }

    fn prefix(&self, name: &mut String) {
        if !self.path.is_empty() {
            *name = format!("{}.{name}", self.path);
        }
    }

    fn reference(&self, name: &mut String, call: bool, span: Span) -> Result<()> {
        let Some((alias, member)) = name.split_once('.') else {
            self.prefix(name);
            return Ok(());
        };
        let &(path, exports) = self
            .imports
            .get(alias)
            .ok_or_else(|| Diagnostic::new(span, format!("unknown module '{alias}'")))?;
        let (kind, names) = if call {
            ("function", &exports.functions)
        } else {
            ("constant", &exports.constants)
        };
        if !names.contains(member) {
            return Err(Diagnostic::new(
                span,
                format!("module '{path}' has no public {kind} '{member}'"),
            ));
        }
        *name = format!("{path}.{member}");
        Ok(())
    }

    fn block(&self, body: &mut [Stmt]) -> Result<()> {
        for stmt in body {
            self.statement(&mut stmt.kind)?;
        }
        Ok(())
    }

    fn statement(&self, kind: &mut StmtKind) -> Result<()> {
        match kind {
            StmtKind::Defer(action) => self.statement(action)?,
            StmtKind::Let(name, _, value) | StmtKind::Var(name, _, value) => {
                self.local(name)?;
                self.expression(value)?;
            }
            StmtKind::If(cond, yes, no) => {
                self.expression(cond)?;
                self.block(yes)?;
                self.block(no)?;
            }
            StmtKind::While(cond, body) => {
                self.expression(cond)?;
                self.block(body)?;
            }
            StmtKind::For(name, low, high, body) => {
                self.expression(low)?;
                self.expression(high)?;
                self.local(name)?;
                self.block(body)?;
            }
            StmtKind::Block(body) => self.block(body)?,
            StmtKind::Assign(target, value) | StmtKind::Update(target, _, value) => {
                self.expression(target)?;
                self.expression(value)?;
            }
            StmtKind::Call(e) | StmtKind::PrintValue(e) | StmtKind::Return(e) => {
                self.expression(e)?
            }
            StmtKind::Break | StmtKind::Continue | StmtKind::PrintText(_) => {}
        }
        Ok(())
    }

    fn expression(&self, expr: &mut Expr) -> Result<()> {
        use ExprKind::*;
        match &mut expr.kind {
            Var(name) => self.reference(name, false, expr.span)?,
            Call(name, args) => {
                // The parser canonicalizes both the intrinsic io name and
                // explicit aliases of std.io before name resolution.
                if !name.starts_with("std.io.") {
                    self.reference(name, true, expr.span)?;
                }
                for arg in args {
                    self.expression(arg)?;
                }
            }
            Struct(_, fields) => {
                for (_, value) in fields {
                    self.expression(value)?;
                }
            }
            Array(items) => {
                for item in items {
                    self.expression(item)?;
                }
            }
            Range(base, start, end) => {
                self.expression(base)?;
                for bound in start.iter_mut().chain(end) {
                    self.expression(bound)?;
                }
            }
            Index(left, right) | Binary(_, left, right) | Logical(_, left, right) => {
                self.expression(left)?;
                self.expression(right)?;
            }
            Field(value, _)
            | Repeat(value, _)
            | Len(value)
            | Borrow(_, value)
            | Deref(value)
            | Unary(_, value)
            | Cast(value, _) => self.expression(value)?,
            SizeOf(_) | AlignOf(_) | OffsetOf(..) | Text(_) | Byte(_) | Int(_) | Bool(_) => {}
        }
        Ok(())
    }
}
