//! Compute concrete byte offsets once, before lowering any function.
use crate::ast::{Name, Scalar, StructDef, Type};
use crate::diagnostic::Diagnostic;
use std::collections::HashMap;
use std::fmt;

#[derive(Debug)]
pub struct Field {
    pub name: String,
    pub ty: Scalar,
    pub offset: usize,
}

#[derive(Debug)]
pub struct Layout {
    pub name: String,
    pub size: usize,
    pub align: usize,
    pub fields: Vec<Field>,
    by_name: HashMap<String, usize>,
}

impl Layout {
    pub fn new(def: &StructDef) -> Result<Self, Diagnostic> {
        let mut size = 0usize;
        let mut align = 1;
        let mut fields = Vec::with_capacity(def.fields.len());
        let mut by_name = HashMap::new();
        for (field, ty) in &def.fields {
            let ty = *ty;
            let alignment = if def.packed { 1 } else { ty.bytes() };
            align = align.max(alignment);
            let offset = size.next_multiple_of(alignment);
            size = offset + ty.bytes();
            if size > 1024 * 1024 {
                return Err(Diagnostic::new(field.span, "struct size exceeds 1 MiB"));
            }
            by_name.insert(field.text.clone(), fields.len());
            fields.push(Field {
                name: field.text.clone(),
                ty,
                offset,
            });
        }
        Ok(Self {
            name: def.name.text.clone(),
            size: size.next_multiple_of(align),
            align,
            fields,
            by_name,
        })
    }

    pub fn field(&self, name: &Name) -> Result<&Field, Diagnostic> {
        self.by_name
            .get(&name.text)
            .map(|&i| &self.fields[i])
            .ok_or_else(|| {
                Diagnostic::new(
                    name.span,
                    format!("unknown field '{}' on '{}'", name.text, self.name),
                )
            })
    }
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} (size {}, align {})",
            self.name, self.size, self.align
        )?;
        for field in &self.fields {
            writeln!(
                f,
                "  +{}  {}: {}",
                field.offset,
                field.name,
                Type::from(field.ty)
            )?;
        }
        Ok(())
    }
}
