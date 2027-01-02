//! Rakit's bootstrap compiler. Checking and text emission require no external tools.
//!
//! ```
//! let program = rakitc::compile("fn main() -> i32 { return 10 + 20 }").unwrap();
//! assert!(program.assembly().contains("add eax, ecx"));
//! ```
mod ast;
mod backend;
mod builtins;
mod check;
mod constants;
mod diagnostic;
mod ir;
mod layout;
mod lexer;
mod modules;
mod parser;
mod tree;

pub use diagnostic::{Diagnostic, Span};
pub use lexer::token_listing;

/// A type-checked program ready for the Linux x86-64 backend.
#[derive(Debug)]
pub struct Program {
    functions: Vec<ir::Function>,
    layouts: Vec<layout::Layout>,
}

/// Check in-memory source with access to embedded standard modules only.
pub fn compile(source: &str) -> Result<Program, Diagnostic> {
    modules::memory(source)
}

/// Load a program and its imports, reporting errors in the originating file.
pub fn compile_file(path: impl AsRef<std::path::Path>) -> Result<Program, String> {
    modules::file(path.as_ref())
}

/// List imports once in dependency order, excluding the entry file.
/// Local paths are relative to the entry directory. Standard modules
/// keep their dotted names. No type checking or main function is required.
pub fn dependencies_file(path: impl AsRef<std::path::Path>) -> Result<String, String> {
    modules::dependencies(path.as_ref())
}

/// List declarations in every local module, followed by the entry file.
/// Names use their defining module path. Byte offsets are local to each file.
pub fn symbols_file(path: impl AsRef<std::path::Path>) -> Result<String, String> {
    modules::symbols(path.as_ref())
}

/// List top-level declarations in source order after parsing and resolving
/// imports. A library file can be inspected without defining a main function.
pub fn outline_file(path: impl AsRef<std::path::Path>) -> Result<String, String> {
    modules::outline(path.as_ref())
}

/// Render the entry file's abstract syntax tree after resolving imports.
/// Preserves source spellings and requires neither type checking nor a main function.
pub fn ast_file(path: impl AsRef<std::path::Path>) -> Result<String, String> {
    modules::ast(path.as_ref())
}

fn compile_module(syntax: &ast::Module) -> Result<Program, Diagnostic> {
    let layouts = syntax
        .structs
        .iter()
        .map(layout::Layout::new)
        .collect::<Result<Vec<_>, _>>()?;
    let constants = constants::evaluate(&syntax.constants, &layouts)?;
    Ok(Program {
        functions: check::lower(&syntax.functions, &layouts, &constants)?,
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
