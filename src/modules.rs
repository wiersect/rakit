//! Load imports in dependency order. An import path is always relative to
//! the entry directory, so its spelling identifies one module in the build.
mod resolve;

use crate::ast::{Module, Name};
use crate::diagnostic::{Diagnostic, Span};
use crate::lexer::{self, Kind, Token};
use crate::{parser, tree, Program};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

type Result<T> = std::result::Result<T, Diagnostic>;
const MAX_MODULE_DEPTH: usize = 64;

#[derive(Default)]
struct Exports {
    // Count the longest chain through this module, including itself.
    depth: usize,
    constants: HashSet<String>,
    functions: HashSet<String>,
    types: HashMap<String, usize>,
}

struct Import {
    path: String,
    alias: Name,
    span: Span,
}

struct Source {
    base: usize,
    path: String,
    text: Rc<str>,
}

// Every file occupies a disjoint range, including its EOF token. The
// checker can pass spans around without keeping the source files alive.
#[derive(Default)]
struct Sources(Vec<Source>);

impl Sources {
    fn add(&mut self, path: String, text: Rc<str>) -> usize {
        let base = self.0.last().map_or(0, |s| s.base + s.text.len() + 1);
        self.0.push(Source { base, path, text });
        base
    }

    fn render(&self, mut error: Diagnostic) -> String {
        let source = self
            .0
            .iter()
            .rev()
            .find(|s| s.base <= error.span.start)
            .unwrap();
        error.span.start -= source.base;
        error.span.end -= source.base;
        error.render(&source.path, &source.text)
    }
}

#[derive(Default)]
enum Listing {
    #[default]
    None,
    Dependencies,
    Symbols,
}

#[derive(Default)]
struct Loader {
    root: Option<PathBuf>,
    entry: Option<PathBuf>,
    sources: Sources,
    stack: Vec<String>,
    loaded: HashMap<String, Exports>,
    program: Module,
    listing: Listing,
    output: String,
}

pub fn memory(source: &str) -> Result<Program> {
    let mut loader = Loader::default();
    loader.visit("", "<input>".into(), Rc::from(source))?;
    crate::compile_module(&loader.program)
}

pub fn file(path: &Path) -> std::result::Result<Program, String> {
    let loader = load_file(path, Listing::None)?;
    crate::compile_module(&loader.program).map_err(|error| loader.sources.render(error))
}

pub fn dependencies(path: &Path) -> std::result::Result<String, String> {
    Ok(load_file(path, Listing::Dependencies)?.output)
}

pub fn symbols(path: &Path) -> std::result::Result<String, String> {
    Ok(load_file(path, Listing::Symbols)?.output)
}

fn load_file(path: &Path, listing: Listing) -> std::result::Result<Loader, String> {
    let read_error = |e| format!("error: cannot read '{}': {e}", path.display());
    let source = std::fs::read_to_string(path).map_err(read_error)?;
    let entry = path.canonicalize().map_err(read_error)?;
    let mut loader = Loader {
        root: entry.parent().map(Path::to_path_buf),
        entry: Some(entry),
        listing,
        ..Loader::default()
    };
    loader
        .visit("", path.display().to_string(), Rc::from(source))
        .map_err(|error| loader.sources.render(error))?;
    Ok(loader)
}

pub fn outline(path: &Path) -> std::result::Result<String, String> {
    let loader = load_file(path, Listing::None)?;
    Ok(tree::outline(
        &loader.program,
        loader.sources.0[0].text.len(),
    ))
}

pub fn ast(path: &Path) -> std::result::Result<String, String> {
    let loader = load_file(path, Listing::None)?;
    let source = &loader.sources.0[0].text;
    let tokens = lexer::lex(source).map_err(|error| loader.sources.render(error))?;
    Ok(tree::render(&loader.program, source.len(), &tokens))
}

impl Loader {
    fn load(&mut self, import: &Import) -> Result<()> {
        let name = &import.path;
        // A cached subtree must obey the same limit as a newly loaded one.
        let cached = self.loaded.get(name);
        if self.stack.len() + cached.map_or(1, |module| module.depth) > MAX_MODULE_DEPTH {
            return Err(Diagnostic::new(
                import.span,
                format!("import nesting exceeds {MAX_MODULE_DEPTH} modules"),
            ));
        }
        if cached.is_some() {
            return Ok(());
        }
        if self.stack.iter().any(|s| s == name) {
            let mut cycle = self.stack[1..].to_vec();
            cycle.push(name.clone());
            return Err(Diagnostic::new(
                import.span,
                format!("import cycle: {}", cycle.join(" -> ")),
            ));
        }
        if name == "std" || name.starts_with("std.") {
            let text = match name.as_str() {
                "std.math" => include_str!("../std/math.rakit"),
                "std.ascii" => include_str!("../std/ascii.rakit"),
                "std.bits" => include_str!("../std/bits.rakit"),
                "std.bytes" => include_str!("../std/bytes.rakit"),
                "std.fs" => include_str!("../std/fs.rakit"),
                // Some modules consist entirely of compiler intrinsics.
                _ if crate::builtins::exports(name).next().is_some() => "",
                _ => {
                    return Err(Diagnostic::new(
                        import.span,
                        format!("unknown standard module '{name}'"),
                    ))
                }
            };
            return self.visit(name, format!("<{name}>"), Rc::from(text));
        }
        let Some(root) = &self.root else {
            return Err(Diagnostic::new(
                import.span,
                "local imports need a source path, use compile_file",
            ));
        };
        let mut path = root.clone();
        path.extend(name.split('.'));
        path.set_extension("rakit");
        let read_error = |e| {
            Diagnostic::new(
                import.span,
                format!("cannot import '{name}' from '{}': {e}", path.display()),
            )
        };
        let file = path.canonicalize().map_err(read_error)?;
        if !file.starts_with(root) {
            return Err(Diagnostic::new(
                import.span,
                "import resolves outside the entry directory",
            ));
        }
        if Some(&file) == self.entry.as_ref() {
            return Err(Diagnostic::new(
                import.span,
                "import cycle: cannot import the entry file",
            ));
        }
        if !file.is_file() {
            return Err(Diagnostic::new(
                import.span,
                "expected a regular module file",
            ));
        }
        let text = std::fs::read_to_string(&file).map_err(read_error)?;
        self.visit(name, path.display().to_string(), Rc::from(text))
    }

    fn visit(&mut self, name: &str, path: String, text: Rc<str>) -> Result<()> {
        let base = self.sources.add(path, text.clone());
        self.stack.push(name.to_owned());
        let mut tokens = lexer::lex(&text).map_err(|mut error| {
            error.span = shift(error.span, base);
            error
        })?;
        for token in &mut tokens {
            token.span = shift(token.span, base);
        }
        let imports = header(&mut tokens)?;
        let mut depth = 1;
        let mut aliases = HashMap::new();
        let mut external = HashMap::new();
        let mut dependencies = HashMap::new();
        for import in &imports {
            self.load(import)?;
        }
        for import in &imports {
            let alias = &import.alias.text;
            let exports = &self.loaded[&import.path];
            depth = depth.max(1 + exports.depth);
            for (ty, id) in &exports.types {
                external.insert(format!("{alias}.{ty}"), *id);
            }
            aliases.insert(alias.as_str(), import.path.as_str());
            dependencies.insert(alias.as_str(), (import.path.as_str(), exports));
        }
        let offset = self.program.structs.len();
        let mut module = parser::parse_tokens(tokens, offset, &external, &aliases)?;
        let mut exports = resolve::qualify(&mut module, name, offset, dependencies)?;
        exports.depth = depth;
        // Cached modules skip this step. Finish each listing before merging
        // declarations, while all spans belong to a single source file.
        match self.listing {
            Listing::Dependencies if !name.is_empty() => {
                if name.starts_with("std.") {
                    self.output.push_str(name);
                } else {
                    self.output.push_str(&name.replace('.', "/"));
                    self.output.push_str(".rakit");
                }
                self.output.push('\n');
            }
            Listing::Symbols if !name.starts_with("std.") => {
                tree::write_outline(&mut self.output, &module, base + text.len(), base);
            }
            _ => {}
        }
        self.program.structs.append(&mut module.structs);
        self.program.constants.append(&mut module.constants);
        self.program.functions.append(&mut module.functions);
        self.loaded.insert(name.to_owned(), exports);
        self.stack.pop();
        Ok(())
    }
}

fn shift(span: Span, base: usize) -> Span {
    Span::new(span.start + base, span.end + base)
}

fn header(tokens: &mut Vec<Token<'_>>) -> Result<Vec<Import>> {
    let mut imports = Vec::new();
    let mut paths = HashSet::new();
    let mut aliases = HashSet::new();
    let mut pos = 0;
    let identifier = |pos: &mut usize| -> Result<Name> {
        let token = tokens[*pos];
        if token.kind != Kind::Name {
            return Err(Diagnostic::new(token.span, "expected a module name"));
        }
        *pos += 1;
        Ok(Name {
            text: token.text.to_owned(),
            span: token.span,
        })
    };
    while tokens[pos].text == "import" {
        let start = tokens[pos].span.start;
        pos += 1;
        let mut alias = identifier(&mut pos)?;
        let mut path = alias.text.clone();
        while tokens[pos].text == "." {
            pos += 1;
            alias = identifier(&mut pos)?;
            path.push('.');
            path.push_str(&alias.text);
        }
        if tokens[pos].text == "as" {
            pos += 1;
            alias = identifier(&mut pos)?;
        }
        let span = Span::new(start, alias.span.end);
        if !paths.insert(path.clone()) {
            return Err(Diagnostic::new(span, format!("duplicate import '{path}'")));
        }
        if !aliases.insert(alias.text.clone()) {
            return Err(Diagnostic::new(
                alias.span,
                format!("duplicate module alias '{}'", alias.text),
            ));
        }
        if (alias.text == "io" && path != "std.io")
            || matches!(alias.text.as_str(), "add" | "sub" | "mul")
        {
            return Err(Diagnostic::new(
                alias.span,
                "module alias conflicts with a built-in name, use 'as'",
            ));
        }
        imports.push(Import { path, alias, span });
        if tokens[pos].text == ";" {
            pos += 1;
        }
    }
    if let Some(token) = tokens[pos..].iter().find(|t| t.text == "import") {
        return Err(Diagnostic::new(
            token.span,
            "imports must precede all declarations",
        ));
    }
    tokens.drain(..pos);
    Ok(imports)
}
