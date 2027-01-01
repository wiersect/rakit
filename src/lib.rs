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
mod lexer;
mod parser;

pub use diagnostic::{Diagnostic, Span};

/// A type-checked program ready for the Linux x86-64 backend.
#[derive(Debug)]
pub struct Program {
    functions: Vec<ir::Function>,
}

/// Parse and check a complete single-file program.
pub fn compile(source: &str) -> Result<Program, Diagnostic> {
    let syntax = parser::parse(source)?;
    Ok(Program {
        functions: check::lower(&syntax)?,
    })
}

impl Program {
    /// Generate Intel-syntax assembly for NASM's ELF64 target.
    pub fn assembly(&self) -> String {
        backend::emit(&self.functions)
    }

    /// Render the typed intermediate representation for inspection.
    pub fn ir(&self) -> String {
        self.functions.iter().map(ToString::to_string).collect()
    }
}
