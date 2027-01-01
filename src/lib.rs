//! Rakit's bootstrap compiler. Checking and text emission require no external tools.
//!
//! ```
//! let program = rakitc::compile("fn main() -> i32 { return 10 + 20 }").unwrap();
//! assert!(program.assembly().contains("add eax, ecx"));
//! ```
mod ast;
mod backend;
mod check;
mod diagnostic;
mod ir;
mod layout;
mod lexer;
mod parser;

pub use diagnostic::{Diagnostic, Span};

/// A type-checked program ready for the Linux x86-64 backend.
#[derive(Debug)]
pub struct Program {
    functions: Vec<ir::Function>,
    layouts: Vec<layout::Layout>,
}

/// Parse and check a complete single-file program.
pub fn compile(source: &str) -> Result<Program, Diagnostic> {
    let syntax = parser::parse(source)?;
    let layouts = syntax
        .structs
        .iter()
        .map(layout::Layout::new)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Program {
        functions: check::lower(&syntax.functions, &layouts)?,
        layouts,
    })
}

impl Program {
    /// Generate Intel-syntax assembly for NASM's ELF64 target.
    pub fn assembly(&self) -> String {
        backend::emit(&self.functions, &self.layouts)
    }

    /// Render the typed intermediate representation for inspection.
    pub fn ir(&self) -> String {
        let mut text = String::new();
        for (id, layout) in self.layouts.iter().enumerate() {
            text.push_str(&format!("struct#{id} = {}\n", layout.name));
        }
        for function in &self.functions {
            text.push_str(&function.to_string());
        }
        text
    }

    /// Inspect struct sizes, alignment and field offsets in bytes.
    pub fn layout(&self) -> String {
        self.layouts.iter().map(ToString::to_string).collect()
    }
}
