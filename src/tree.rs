//! Source-oriented views of resolved modules. The AST determines
//! the tree shape. Tokens recover aliases and literal spellings that the
//! parser and name resolver otherwise normalize.
use crate::ast::{
    Binary::{WrapAdd, WrapMul, WrapSub},
    Constant, Expr, ExprKind, Function, Module, Name, Stmt, StmtKind, StructDef,
};
use crate::lexer::Token;
use crate::Span;
use std::fmt::{Display, Write};

enum Declaration<'a> {
    Constant(&'a Constant),
    Struct(&'a StructDef),
    Function(&'a Function),
}

impl<'a> Declaration<'a> {
    fn header(&self) -> (&'a Name, &'static str, &'static str) {
        let (name, public, kind) = match self {
            Self::Constant(c) => (&c.name, c.public, "const"),
            Self::Struct(s) if s.packed => (&s.name, s.public, "packed struct"),
            Self::Struct(s) => (&s.name, s.public, "struct"),
            Self::Function(f) => (&f.name, f.public, "fn"),
        };
        (name, if public { "pub " } else { "" }, kind)
    }
}

// The entry file starts at byte zero. Imported declarations have larger
// offsets even when their modules were parsed before the entry.
fn declarations(module: &Module, end: usize) -> Vec<Declaration<'_>> {
    let mut entries: Vec<_> = module
        .constants
        .iter()
        .map(Declaration::Constant)
        .chain(module.structs.iter().map(Declaration::Struct))
        .chain(module.functions.iter().map(Declaration::Function))
        .filter(|item| item.header().0.span.start < end)
        .collect();
    entries.sort_unstable_by_key(|item| item.header().0.span.start);
    entries
}

pub fn outline(module: &Module, end: usize) -> String {
    let mut output = String::new();
    write_outline(&mut output, module, end, 0);
    output
}

// A freshly resolved module has fully qualified names and global spans.
// Subtract its source base to report file-local byte positions.
pub fn write_outline(output: &mut String, module: &Module, end: usize, base: usize) {
    for entry in declarations(module, end) {
        let (name, visibility, kind) = entry.header();
        writeln!(
            output,
            "{}..{} {visibility}{kind} {}",
            name.span.start - base,
            name.span.end - base,
            name.text
        )
        .unwrap();
    }
}

pub fn render(module: &Module, end: usize, tokens: &[Token<'_>]) -> String {
    let mut tree = Tree {
        tokens,
        output: String::new(),
    };
    for entry in declarations(module, end) {
        let (name, visibility, kind) = entry.header();
        let signature = header(tree.from(name.span.start));
        tree.line(0, format_args!("{visibility}{kind} {signature}"));
        match entry {
            Declaration::Constant(c) => tree.expression(1, &c.value),
            Declaration::Function(f) => tree.body(1, &f.body),
            Declaration::Struct(s) => {
                for (field, ty) in &s.fields {
                    tree.line(
                        1,
                        format_args!("field {}: {}", field.text, crate::ast::Type::from(*ty)),
                    );
                }
            }
        }
    }
    tree.output
}

// A declaration ends its header at the opening brace or initializer.
// Keeping the type tokens also preserves imported names and array counts.
fn header(tokens: &[Token<'_>]) -> String {
    let mut output = String::new();
    let mut previous = "";
    for token in tokens {
        let word = token.text;
        if matches!(word, "{" | "=") {
            break;
        }
        if !matches!(previous, "" | "(" | "[" | "." | "&")
            && !matches!(word, "(" | ")" | "]" | ":" | "," | ";" | ".")
        {
            output.push(' ');
        }
        output.push_str(word);
        previous = word;
    }
    output
}

fn qualified(tokens: &[Token<'_>]) -> String {
    match tokens {
        [base, dot, member, ..] if dot.text == "." => format!("{}.{}", base.text, member.text),
        _ => tokens[0].text.to_owned(),
    }
}

struct Tree<'a> {
    tokens: &'a [Token<'a>],
    output: String,
}

impl<'a> Tree<'a> {
    fn line(&mut self, depth: usize, label: impl Display) {
        writeln!(self.output, "{:width$}{label}", "", width = depth * 2).unwrap();
    }

    fn from(&self, start: usize) -> &'a [Token<'a>] {
        let first = self.tokens.partition_point(|t| t.span.start < start);
        &self.tokens[first..]
    }

    // Parentheses affect the parsed shape but have no node of their own.
    fn spelling(&self, span: Span) -> &'a [Token<'a>] {
        let tokens = self.from(span.start);
        let end = tokens.partition_point(|t| t.span.start < span.end);
        let mut tokens = &tokens[..end];
        while tokens.first().is_some_and(|t| t.text == "(") {
            tokens = &tokens[1..];
        }
        tokens
    }

    fn body(&mut self, depth: usize, statements: &[Stmt]) {
        for statement in statements {
            self.statement(depth, &statement.kind, self.from(statement.span.start));
        }
    }

    fn statement(&mut self, depth: usize, kind: &StmtKind, tokens: &[Token<'_>]) {
        use StmtKind::*;
        let child = depth + 1;
        match kind {
            Let(_, _, value) | Var(_, _, value) => {
                self.line(depth, header(tokens));
                self.expression(child, value);
            }
            While(condition, body) => {
                self.line(depth, "while");
                self.expression(child, condition);
                self.body(child, body);
            }
            For(name, low, high, body) => {
                self.line(depth, format_args!("for {}", name.text));
                self.expression(child, low);
                self.expression(child, high);
                self.body(child, body);
            }
            If(condition, yes, no) => {
                self.line(depth, "if");
                self.expression(child, condition);
                self.line(child, "then");
                self.body(child + 1, yes);
                if !no.is_empty() {
                    self.line(child, "else");
                    self.body(child + 1, no);
                }
            }
            Block(body) => {
                self.line(depth, "block");
                self.body(child, body);
            }
            Assign(target, value) | Update(target, _, value) => {
                let op = self.from(target.span.end)[0].text;
                self.line(depth, format_args!("assign {op}"));
                self.expression(child, target);
                self.expression(child, value);
            }
            Call(call) => self.expression(depth, call),
            Defer(action) => {
                self.line(depth, "defer");
                self.statement(child, action, &tokens[1..]);
            }
            PrintText(_) | PrintValue(_) => {
                self.line(depth, format_args!("call {}", qualified(tokens)));
                if let PrintValue(value) = kind {
                    self.expression(child, value);
                } else {
                    // The parser specializes receiver.println(<text>).
                    self.line(child, format_args!("text {}", tokens[4].text));
                }
            }
            Return(value) => {
                self.line(depth, "return");
                self.expression(child, value);
            }
            Break => self.line(depth, "break"),
            Continue => self.line(depth, "continue"),
        }
    }

    fn name(&mut self, depth: usize, tokens: &[Token<'_>]) {
        let qualified = matches!(tokens, [_, dot, _, ..] if dot.text == ".");
        if qualified {
            self.line(depth, format_args!("field {}", tokens[2].text));
        }
        self.line(
            depth + usize::from(qualified),
            format_args!("name {}", tokens[0].text),
        );
    }

    fn expression(&mut self, depth: usize, expr: &Expr) {
        use ExprKind::*;
        let tokens = self.spelling(expr.span);
        let first = tokens[0].text;
        let child = depth + 1;
        match &expr.kind {
            Int(_) => self.line(depth, format_args!("integer {first}")),
            Byte(_) => self.line(depth, format_args!("byte {first}")),
            Bool(_) => self.line(depth, format_args!("bool {first}")),
            Text(_) => self.line(depth, format_args!("text {first}")),
            Var(_) => self.name(depth, tokens),
            Cast(value, ty) => {
                self.line(depth, format_args!("cast {ty}"));
                self.expression(child, value);
            }
            Struct(_, fields) => {
                self.line(depth, format_args!("struct {}", qualified(tokens)));
                for (name, value) in fields {
                    self.line(child, format_args!("init {}", name.text));
                    self.expression(child + 1, value);
                }
            }
            Field(base, name) => {
                self.line(depth, format_args!("field {}", name.text));
                self.expression(child, base);
            }
            Len(base) => {
                self.line(depth, "field len");
                self.expression(child, base);
            }
            SizeOf(_) | AlignOf(_) | OffsetOf(..) => {
                self.line(depth, format_args!("call {first}"));
                self.name(child, &tokens[2..]);
                if let OffsetOf(_, field) = &expr.kind {
                    self.line(child, format_args!("name {}", field.text));
                }
            }
            Array(values) | Call(_, values) => {
                if let Call(..) = expr.kind {
                    self.line(depth, format_args!("call {}", qualified(tokens)));
                } else {
                    self.line(depth, "array");
                }
                for item in values {
                    self.expression(child, item);
                }
            }
            Repeat(value, _) => {
                self.line(depth, "repeat");
                self.expression(child, value);
                let count = self.from(value.span.end)[1].text;
                self.line(child, format_args!("integer {count}"));
            }
            Range(base, low, high) => {
                let lo = if low.is_some() { "lo" } else { "" };
                let hi = if high.is_some() { "hi" } else { "" };
                self.line(depth, format_args!("slice {lo}..{hi}"));
                self.expression(child, base);
                for bound in low.iter().chain(high) {
                    self.expression(child, bound);
                }
            }
            Index(base, index) => {
                self.line(depth, "index");
                self.expression(child, base);
                self.expression(child, index);
            }
            Borrow(_, value) | Deref(value) | Unary(_, value) => {
                let op = if matches!(expr.kind, Borrow(true, _)) {
                    "&mut"
                } else {
                    first
                };
                self.line(depth, format_args!("unary {op}"));
                self.expression(child, value);
            }
            Binary(WrapAdd | WrapSub | WrapMul, left, right) => {
                self.line(depth, format_args!("call {}", qualified(tokens)));
                self.expression(child, left);
                self.expression(child, right);
            }
            Binary(_, left, right) | Logical(_, left, right) => {
                let op = self.from(left.span.end)[0].text;
                self.line(depth, format_args!("binary {op}"));
                self.expression(child, left);
                self.expression(child, right);
            }
        }
    }
}
