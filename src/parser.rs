use std::collections::{HashMap, HashSet};

use crate::ast::{
    Binary, Constant, Element, Expr, ExprKind, Function, Logical, Module, Name, Scalar, Stmt,
    StmtKind, StructDef, Type, Unary,
};
use crate::diagnostic::{Diagnostic, Span};
use crate::lexer::{Kind, Token};

type Result<T> = std::result::Result<T, Diagnostic>;
const MAX_DEPTH: usize = 64;
const MAX_ARRAY_LENGTH: usize = 65_536;
const CAST_PRECEDENCE: u8 = 11;

#[cfg(test)]
pub fn parse(source: &str) -> Result<Module> {
    parse_tokens(
        crate::lexer::lex(source)?,
        0,
        &HashMap::new(),
        &HashMap::new(),
    )
}

/// Parse a module after the loader has removed its imports. The loader
/// supplies global source spans, an EOF token and the first local type ID.
pub fn parse_tokens(
    tokens: Vec<Token<'_>>,
    offset: usize,
    external: &HashMap<String, usize>,
    aliases: &HashMap<&str, &str>,
) -> Result<Module> {
    // Collect struct names in source order so signatures and literals can use
    // types declared later. Comments and text literals never produce keywords.
    let mut types = HashMap::new();
    let mut layout_functions = HashSet::new();
    for pair in tokens.windows(2) {
        let name = pair[1];
        if pair[0].text == "fn" && matches!(name.text, "size_of" | "align_of" | "offset_of") {
            layout_functions.insert(name.text);
        }
        if pair[0].text == "struct" && name.kind == Kind::Name {
            let index = offset + types.len();
            if types.insert(name.text, index).is_some() {
                return Err(Diagnostic::new(
                    name.span,
                    format!("duplicate struct '{}'", name.text),
                ));
            }
        }
    }
    let mut parser = Parser {
        tokens,
        types,
        external,
        aliases,
        layout_functions,
        pos: 0,
    };
    let mut functions = Vec::new();
    let mut structs = Vec::new();
    let mut constants = Vec::new();
    while parser.current().kind != Kind::Eof {
        let public = parser.take("pub");
        match parser.current().text {
            "fn" => functions.push(parser.function(public)?),
            "const" => constants.push(parser.constant(public)?),
            "packed" | "struct" => {
                let def = parser.structure(public)?;
                if parser.types.get(def.name.text.as_str()) != Some(&(offset + structs.len())) {
                    return Err(Diagnostic::new(
                        def.name.span,
                        "invalid struct declaration order",
                    ));
                }
                structs.push(def);
            }
            _ => return Err(parser.expected("a function, struct or constant declaration")),
        }
    }
    if parser.types.len() != structs.len() {
        return Err(parser.expected("a top-level struct definition"));
    }
    Ok(Module {
        structs,
        functions,
        constants,
    })
}

struct Parser<'s, 'm> {
    tokens: Vec<Token<'s>>,
    types: HashMap<&'s str, usize>,
    external: &'m HashMap<String, usize>,
    aliases: &'m HashMap<&'m str, &'m str>,
    layout_functions: HashSet<&'s str>,
    pos: usize,
}

impl<'s> Parser<'s, '_> {
    fn current(&self) -> Token<'s> {
        self.tokens[self.pos]
    }

    fn span_from(&self, start: usize) -> Span {
        Span::new(start, self.tokens[self.pos - 1].span.end)
    }

    fn take(&mut self, text: &str) -> bool {
        if self.current().text == text {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expected(&self, what: &str) -> Diagnostic {
        let token = self.current();
        let found = match token.kind {
            Kind::Eof => "end of file".to_owned(),
            _ => format!("`{}`", token.text),
        };
        Diagnostic::new(token.span, format!("expected {what}, found {found}"))
    }

    fn expect(&mut self, text: &str) -> Result<()> {
        if self.take(text) {
            Ok(())
        } else {
            Err(self.expected(&format!("`{text}`")))
        }
    }

    fn name(&mut self) -> Result<Name> {
        let token = self.current();
        if token.kind != Kind::Name {
            return Err(self.expected("an identifier"));
        }
        self.pos += 1;
        Ok(Name {
            text: token.text.to_owned(),
            span: token.span,
        })
    }

    fn qualified(&mut self, alias: Token<'s>) -> Result<Name> {
        self.expect(".")?;
        if !self.aliases.contains_key(alias.text) {
            return Err(Diagnostic::new(
                alias.span,
                format!("unknown module alias '{}'", alias.text),
            ));
        }
        let member = self.name()?;
        Ok(Name {
            text: format!("{}.{}", alias.text, member.text),
            span: self.span_from(alias.span.start),
        })
    }

    fn struct_id(&self, name: &Name) -> Result<usize> {
        self.types
            .get(name.text.as_str())
            .or_else(|| self.external.get(&name.text))
            .copied()
            .ok_or_else(|| {
                Diagnostic::new(name.span, format!("unknown struct type '{}'", name.text))
            })
    }

    fn scalar(&mut self) -> Result<Scalar> {
        let scalar = match self.current().text {
            "i8" => Scalar::I8,
            "u8" => Scalar::U8,
            "i16" => Scalar::I16,
            "u16" => Scalar::U16,
            "i32" => Scalar::I32,
            "u32" => Scalar::U32,
            "i64" => Scalar::I64,
            "u64" => Scalar::U64,
            "bool" => Scalar::Bool,
            _ => return Err(self.expected("a scalar type (an integer or `bool`)")),
        };
        self.pos += 1;
        Ok(scalar)
    }

    fn element(&mut self) -> Result<Element> {
        let token = self.current();
        if token.kind != Kind::Name {
            return self
                .scalar()
                .map(Element::Scalar)
                .map_err(|_| self.expected("a scalar or struct type"));
        }
        let name = if self.tokens[self.pos + 1].text == "." {
            self.pos += 1;
            self.qualified(token)?
        } else {
            self.name()?
        };
        self.struct_id(&name).map(Element::Struct)
    }

    fn ty(&mut self) -> Result<Type> {
        let borrowed = self.take("&");
        let mutable = borrowed && self.take("mut");
        let array = self.take("[");
        let element = self.element()?;
        if array {
            if self.current().text == "]" {
                if !borrowed {
                    return Err(Diagnostic::new(
                        self.current().span,
                        "a slice requires `&[T]` or `&mut [T]`, use `[T; N]` for a fixed array",
                    ));
                }
                self.pos += 1;
                return Ok(Type::Slice(element, mutable));
            }
            self.expect(";")?;
            let len = self.array_length()?;
            self.expect("]")?;
            Ok(if borrowed {
                Type::ArrayRef(element, len, mutable)
            } else {
                Type::Array(element, len)
            })
        } else if borrowed {
            Ok(match element {
                Element::Scalar(s) => Type::Ref(s, mutable),
                Element::Struct(id) => Type::StructRef(id, mutable),
            })
        } else {
            Ok(element.into())
        }
    }

    fn array_length(&mut self) -> Result<usize> {
        let size = self.current();
        let len = size
            .text
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MAX_ARRAY_LENGTH).contains(n))
            .ok_or_else(|| {
                Diagnostic::new(
                    size.span,
                    format!("expected an array length from 1 to {MAX_ARRAY_LENGTH}"),
                )
            })?;
        self.pos += 1;
        Ok(len)
    }

    // The caller consumes the opening delimiter. All lists allow a trailing comma.
    fn list<T>(
        &mut self,
        end: &str,
        mut item: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut items = Vec::new();
        while !self.take(end) {
            items.push(item(self)?);
            if self.take(end) {
                break;
            }
            self.expect(",")?;
        }
        Ok(items)
    }

    fn constant(&mut self, public: bool) -> Result<Constant> {
        self.expect("const")?;
        let name = self.name()?;
        self.expect(":")?;
        let ty = self.scalar()?.into();
        self.expect("=")?;
        let value = self.expression()?;
        self.take(";");
        Ok(Constant {
            name,
            public,
            ty,
            value,
        })
    }

    fn function(&mut self, public: bool) -> Result<Function> {
        self.expect("fn")?;
        let name = self.name()?;
        self.expect("(")?;
        let params = self.list(")", |p| {
            let name = p.name()?;
            p.expect(":")?;
            Ok((name, p.ty()?))
        })?;
        self.expect("->")?;
        let result = self.ty()?;
        let body = self.block(0)?;
        Ok(Function {
            name,
            public,
            params,
            result,
            body,
        })
    }

    fn structure(&mut self, public: bool) -> Result<StructDef> {
        let packed = self.take("packed");
        self.expect("struct")?;
        let name = self.name()?;
        self.expect("{")?;
        if self.current().text == "}" {
            return Err(self.expected("at least one struct field"));
        }
        let mut seen = HashSet::new();
        let fields = self.list("}", |p| {
            let token = p.current();
            let field = p.name()?;
            if token.text == "len" {
                return Err(Diagnostic::new(
                    token.span,
                    "field name 'len' is reserved for array lengths",
                ));
            }
            if !seen.insert(token.text) {
                return Err(Diagnostic::new(
                    token.span,
                    format!("duplicate field '{}'", token.text),
                ));
            }
            p.expect(":")?;
            Ok((field, p.scalar()?))
        })?;
        Ok(StructDef {
            name,
            public,
            packed,
            fields,
        })
    }

    fn block(&mut self, depth: usize) -> Result<Vec<Stmt>> {
        if depth > MAX_DEPTH {
            return Err(Diagnostic::new(
                self.current().span,
                format!("block nesting exceeds {MAX_DEPTH} levels"),
            ));
        }
        self.expect("{")?;
        let mut body = Vec::new();
        while !self.take("}") {
            let start = self.current().span.start;
            if self.current().text == "if" {
                body.push(self.conditional(depth)?);
                continue;
            }
            let kind = if self.take("while") {
                let condition = self.expression()?;
                StmtKind::While(condition, self.block(depth + 1)?)
            } else if self.take("for") {
                let name = self.name()?;
                self.expect("in")?;
                let low = self.expression()?;
                self.expect("..")?;
                let high = self.expression()?;
                StmtKind::For(name, low, high, self.block(depth + 1)?)
            } else if self.current().text == "{" {
                StmtKind::Block(self.block(depth + 1)?)
            } else if self.current().kind == Kind::Eof {
                return Err(self.expected("`}`"));
            } else {
                let stmt = self.simple_statement()?;
                self.take(";");
                stmt
            };
            body.push(Stmt {
                kind,
                span: self.span_from(start),
            });
        }
        Ok(body)
    }

    // An else-if branch is a single nested statement in the else block.
    // Each recursive step parses a block first, enforcing the depth limit.
    fn conditional(&mut self, depth: usize) -> Result<Stmt> {
        let start = self.current().span.start;
        self.expect("if")?;
        let condition = self.expression()?;
        let yes = self.block(depth + 1)?;
        let no = if !self.take("else") {
            Vec::new()
        } else if self.current().text == "if" {
            vec![self.conditional(depth + 1)?]
        } else {
            self.block(depth + 1)?
        };
        Ok(Stmt {
            kind: StmtKind::If(condition, yes, no),
            span: self.span_from(start),
        })
    }

    fn is_io(&self, name: &str) -> bool {
        name == "io" || self.aliases.get(name) == Some(&"std.io")
    }

    fn simple_statement(&mut self) -> Result<StmtKind> {
        let token = self.current();
        if self.take("let") || self.take("var") {
            let name = self.name()?;
            let ty = if self.take(":") {
                Some(self.ty()?)
            } else {
                None
            };
            self.expect("=")?;
            let value = self.expression()?;
            return Ok(if token.text == "var" {
                StmtKind::Var(name, ty, value)
            } else {
                StmtKind::Let(name, ty, value)
            });
        }
        if self.take("return") {
            return Ok(StmtKind::Return(self.expression()?));
        }
        if self.take("break") {
            return Ok(StmtKind::Break);
        }
        if self.take("continue") {
            return Ok(StmtKind::Continue);
        }
        let deferred = self.take("defer");
        let statement = self.call_or_assignment(deferred)?;
        Ok(if deferred {
            StmtKind::Defer(Box::new(statement))
        } else {
            statement
        })
    }

    fn call_or_assignment(&mut self, deferred: bool) -> Result<StmtKind> {
        let token = self.current();
        if deferred && token.kind != Kind::Name {
            return Err(self.expected("a function call after `defer`"));
        }
        if self.is_io(token.text)
            && self.tokens[self.pos + 1].text == "."
            && self.tokens[self.pos + 2].text == "println"
            && self.tokens[self.pos + 3].text == "("
        {
            self.pos += 3;
            self.expect("(")?;
            let argument = self.current();
            let statement = if argument.kind == Kind::Text && self.tokens[self.pos + 1].text == ")"
            {
                self.pos += 1;
                StmtKind::PrintText(decode_text(argument.text))
            } else {
                StmtKind::PrintValue(self.expression()?)
            };
            self.expect(")")?;
            return Ok(statement);
        }
        if token.kind != Kind::Name && !matches!(token.text, "*" | "(") {
            return Err(self.expected("a statement or `}`"));
        }
        let target = self.expression()?;
        if deferred && !matches!(target.kind, ExprKind::Call(..)) {
            return Err(Diagnostic::new(
                target.span,
                "expected a function call after `defer`",
            ));
        }
        if let Some(op) = assignment(self.current().text) {
            self.pos += 1;
            if !matches!(
                target.kind,
                ExprKind::Var(_) | ExprKind::Index(_, _) | ExprKind::Deref(_) | ExprKind::Field(..)
            ) {
                return Err(Diagnostic::new(target.span, "invalid assignment target"));
            }
            let value = self.expression()?;
            Ok(match op {
                Assignment::Set => StmtKind::Assign(target, value),
                Assignment::Update(op) => StmtKind::Update(target, op, value),
            })
        } else if matches!(target.kind, ExprKind::Call(_, _)) {
            Ok(StmtKind::Call(target))
        } else {
            Err(Diagnostic::new(
                target.span,
                "expected an assignment or a function call",
            ))
        }
    }

    fn expression(&mut self) -> Result<Expr> {
        self.expr(0, 0).map(|(expr, _)| expr)
    }

    // Check descent and tree height separately. Left-associative chains grow
    // the tree even when the parser itself only recurses by one level.
    fn expr(&mut self, min_prec: u8, depth: usize) -> Result<(Expr, usize)> {
        let start = self.current().span.start;
        if depth >= MAX_DEPTH {
            return Err(expression_limit(self.current().span));
        }
        let (mut kind, mut height) = self.prefix(depth)?;
        while matches!(self.current().text, "[" | ".") {
            let base = Box::new(Expr {
                kind,
                span: self.span_from(start),
            });
            if self.take("[") {
                (kind, height) = self.subscript(base, depth, height)?;
            } else {
                self.expect(".")?;
                height += 1;
                kind = if self.take("len") {
                    ExprKind::Len(base)
                } else {
                    ExprKind::Field(base, self.name()?)
                };
            }
            if depth + height > MAX_DEPTH {
                return Err(expression_limit(self.span_from(start)));
            }
        }
        // Casts apply to the complete prefix expression. Each additional
        // cast consumes the previous result before any binary operation.
        while min_prec <= CAST_PRECEDENCE && self.current().text == "as" {
            let value = Expr {
                kind,
                span: self.span_from(start),
            };
            self.pos += 1;
            let token = self.current();
            let ty = Type::from(self.scalar()?);
            if !ty.integer() {
                return Err(Diagnostic::new(
                    token.span,
                    "a cast requires an integer destination type",
                ));
            }
            height += 1;
            if depth + height > MAX_DEPTH {
                return Err(expression_limit(self.span_from(start)));
            }
            kind = ExprKind::Cast(Box::new(value), ty);
        }
        while let Some((op, prec)) = infix(self.current().text) {
            // A semicolon-free binding may be followed by `*p += value`.
            // A lone `*` or `* p ==` still belongs to this expression.
            let next_assignment = matches!(op, Infix::Eager(Binary::Mul))
                && self.tokens[self.pos + 1].kind == Kind::Name
                && assignment(self.tokens[self.pos + 2].text).is_some();
            if prec < min_prec || next_assignment {
                break;
            }
            let span = self.span_from(start);
            self.pos += 1;
            let (right, right_height) = self.expr(prec + 1, depth + 1)?;
            height = height.max(right_height) + 1;
            if depth + height > MAX_DEPTH {
                return Err(expression_limit(span));
            }
            let left = Box::new(Expr { kind, span });
            let right = Box::new(right);
            kind = match op {
                Infix::Eager(op) => ExprKind::Binary(op, left, right),
                Infix::ShortCircuit(op) => ExprKind::Logical(op, left, right),
            };
        }
        Ok((
            Expr {
                kind,
                span: self.span_from(start),
            },
            height,
        ))
    }

    // The opening bracket is consumed. A single expression denotes an
    // index, while either endpoint can be omitted around a range token.
    fn subscript(
        &mut self,
        base: Box<Expr>,
        depth: usize,
        mut height: usize,
    ) -> Result<(ExprKind, usize)> {
        let low = if self.current().text == ".." {
            None
        } else {
            let (index, h) = self.expr(0, depth + 1)?;
            height = height.max(h);
            if self.take("]") {
                return Ok((ExprKind::Index(base, Box::new(index)), height + 1));
            }
            Some(Box::new(index))
        };
        self.expect("..")?;
        let high = if self.current().text == "]" {
            None
        } else {
            let (end, h) = self.expr(0, depth + 1)?;
            height = height.max(h);
            Some(Box::new(end))
        };
        self.expect("]")?;
        Ok((ExprKind::Range(base, low, high), height + 1))
    }

    fn array_literal(&mut self, depth: usize) -> Result<(ExprKind, usize)> {
        if self.current().text == "]" {
            return Err(self.expected("at least one array element"));
        }
        let (first, mut height) = self.expr(0, depth + 1)?;
        if self.take(";") {
            let len = self.array_length()?;
            self.expect("]")?;
            return Ok((ExprKind::Repeat(Box::new(first), len), height + 1));
        }
        let mut items = vec![first];
        while self.take(",") && self.current().text != "]" {
            if items.len() == MAX_ARRAY_LENGTH {
                return Err(Diagnostic::new(
                    self.current().span,
                    format!("an array literal must contain 1 to {MAX_ARRAY_LENGTH} elements"),
                ));
            }
            let (item, h) = self.expr(0, depth + 1)?;
            height = height.max(h);
            items.push(item);
        }
        self.expect("]")?;
        Ok((ExprKind::Array(items), height + 1))
    }

    fn prefix(&mut self, depth: usize) -> Result<(ExprKind, usize)> {
        let token = self.current();
        if token.kind == Kind::Eof {
            return Err(self.expected("an expression"));
        }
        self.pos += 1;
        if let Kind::Byte(value) = token.kind {
            return Ok((ExprKind::Byte(value), 1));
        }
        match token.text {
            "(" => {
                let (inner, height) = self.expr(0, depth + 1)?;
                self.expect(")")?;
                Ok((inner.kind, height + 1))
            }
            "[" => self.array_literal(depth),
            "-" | "!" | "~" | "*" | "&" => {
                let mutable = token.text == "&" && self.take("mut");
                let (arg, height) = self.expr(CAST_PRECEDENCE + 1, depth + 1)?;
                let arg = Box::new(arg);
                let kind = match token.text {
                    "-" => ExprKind::Unary(Unary::Neg, arg),
                    "!" => ExprKind::Unary(Unary::Not, arg),
                    "~" => ExprKind::Unary(Unary::BitNot, arg),
                    "*" => ExprKind::Deref(arg),
                    _ => ExprKind::Borrow(mutable, arg),
                };
                Ok((kind, height + 1))
            }
            "true" | "false" => Ok((ExprKind::Bool(token.text == "true"), 1)),
            _ if token.kind == Kind::Text => Ok((ExprKind::Text(decode_text(token.text)), 1)),
            _ if token.kind == Kind::Integer => {
                let value = if let Some(hex) = token
                    .text
                    .strip_prefix("0x")
                    .or_else(|| token.text.strip_prefix("0X"))
                {
                    u64::from_str_radix(hex, 16)
                } else {
                    token.text.parse()
                }
                .map_err(|_| {
                    Diagnostic::new(
                        token.span,
                        "integer literal exceeds the 64-bit unsigned range",
                    )
                })?;
                Ok((ExprKind::Int(value), 1))
            }
            _ if token.kind == Kind::Name => self.named_expr(token, depth),
            _ => {
                self.pos -= 1;
                Err(self.expected("an expression"))
            }
        }
    }

    fn arguments(&mut self, depth: usize) -> Result<(Vec<Expr>, usize)> {
        let mut height = 1;
        let items = self.list(")", |p| {
            let (arg, h) = p.expr(0, depth + 1)?;
            height = height.max(h + 1);
            Ok(arg)
        })?;
        Ok((items, height))
    }

    // Layout queries remain ordinary calls unless the first argument denotes
    // a struct type. Imported types use the loader's global type IDs.
    fn layout_id(&mut self, function: &str) -> Result<Option<usize>> {
        let start = self.pos;
        let first = self.tokens[start + 1];
        if self.aliases.contains_key(first.text) && self.tokens[start + 2].text == "." {
            self.pos += 2;
            let name = self.qualified(first)?;
            if matches!(self.current().text, "," | ")") {
                let id = self.struct_id(&name);
                if id.is_ok() || !self.layout_functions.contains(function) {
                    return id.map(Some);
                }
            }
            // A user-defined function may accept a qualified value or call.
            self.pos = start;
        } else if let Some(&id) = self.types.get(first.text) {
            if matches!(self.tokens[start + 2].text, "," | ")") {
                self.pos += 2;
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    fn named_expr(&mut self, token: Token<'s>, depth: usize) -> Result<(ExprKind, usize)> {
        let dotted = self.current().text == ".";
        if dotted
            && self.is_io(token.text)
            && matches!(
                self.tokens[self.pos + 1].text,
                "read" | "write" | "write_err"
            )
            && self.tokens[self.pos + 2].text == "("
        {
            let name = format!("std.io.{}", self.tokens[self.pos + 1].text);
            self.pos += 3;
            let (args, height) = self.arguments(depth)?;
            return Ok((ExprKind::Call(name, args), height));
        }
        let builtin = dotted
            && matches!(
                (token.text, self.tokens[self.pos + 1].text),
                ("add" | "sub" | "mul", "wrap") | ("io", "println")
            )
            && self.tokens[self.pos + 2].text == "(";
        let name = if dotted && !builtin && self.aliases.contains_key(token.text) {
            self.qualified(token)?
        } else {
            Name {
                text: token.text.to_owned(),
                span: token.span,
            }
        };
        // A field followed by a colon disambiguates literals from conditionals
        // such as `if flag { work() }` and ordinary following blocks.
        if self.current().text == "{"
            && self.tokens[self.pos + 1].kind == Kind::Name
            && self.tokens[self.pos + 2].text == ":"
        {
            let id = self.struct_id(&name)?;
            self.pos += 1;
            let mut height = 1;
            let fields = self.list("}", |p| {
                let field = p.name()?;
                p.expect(":")?;
                let (value, h) = p.expr(0, depth + 1)?;
                height = height.max(h + 1);
                Ok((field, value))
            })?;
            return Ok((ExprKind::Struct(id, fields), height));
        }
        if matches!(name.text.as_str(), "size_of" | "align_of" | "offset_of")
            && self.current().text == "("
        {
            if let Some(id) = self.layout_id(&name.text)? {
                let kind = match name.text.as_str() {
                    "size_of" => ExprKind::SizeOf(id),
                    "align_of" => ExprKind::AlignOf(id),
                    _ => {
                        self.expect(",")?;
                        ExprKind::OffsetOf(id, self.name()?)
                    }
                };
                self.take(",");
                self.expect(")")?;
                return Ok((kind, 1));
            }
        }
        let wrap = if self.current().text == "."
            && self.tokens[self.pos + 1].text == "wrap"
            && self.tokens[self.pos + 2].text == "("
        {
            self.pos += 2;
            Some(match name.text.as_str() {
                "add" => Binary::WrapAdd,
                "sub" => Binary::WrapSub,
                "mul" => Binary::WrapMul,
                _ => {
                    return Err(Diagnostic::new(
                        self.span_from(name.span.start),
                        "expected `add.wrap`, `sub.wrap`, or `mul.wrap`",
                    ))
                }
            })
        } else if self.current().text != "(" {
            return Ok((ExprKind::Var(name.text), 1));
        } else {
            None
        };

        self.expect("(")?;
        let (args, height) = self.arguments(depth)?;
        let kind = if let Some(op) = wrap {
            let [a, b] = args.try_into().map_err(|_: Vec<Expr>| {
                Diagnostic::new(
                    self.span_from(name.span.start),
                    format!("`{}.wrap` requires exactly two arguments", name.text),
                )
            })?;
            ExprKind::Binary(op, Box::new(a), Box::new(b))
        } else {
            ExprKind::Call(name.text, args)
        };
        Ok((kind, height))
    }
}

// The lexer already checked the delimiters and all escape sequences.
fn decode_text(token: &str) -> String {
    let mut chars = token[1..token.len() - 1].chars();
    let mut decoded = String::new();
    while let Some(ch) = chars.next() {
        decoded.push(if ch == '\\' {
            match chars.next().unwrap() {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                '0' => '\0',
                escaped => escaped,
            }
        } else {
            ch
        });
    }
    decoded
}

fn expression_limit(span: Span) -> Diagnostic {
    Diagnostic::new(
        span,
        format!("expression nesting exceeds {MAX_DEPTH} levels"),
    )
}

enum Assignment {
    Set,
    Update(Binary),
}

fn assignment(text: &str) -> Option<Assignment> {
    use Assignment::*;
    use Binary::*;
    Some(match text {
        "=" => Set,
        "+=" => Update(Add),
        "-=" => Update(Sub),
        "*=" => Update(Mul),
        "/=" => Update(Div),
        "%=" => Update(Rem),
        "&=" => Update(BitAnd),
        "|=" => Update(BitOr),
        "^=" => Update(BitXor),
        "<<=" => Update(Shl),
        ">>=" => Update(Shr),
        _ => return None,
    })
}

enum Infix {
    Eager(Binary),
    ShortCircuit(Logical),
}

fn infix(text: &str) -> Option<(Infix, u8)> {
    use Binary::*;
    use Infix::*;
    Some(match text {
        "||" => (ShortCircuit(Logical::Or), 1),
        "&&" => (ShortCircuit(Logical::And), 2),
        "==" => (Eager(Eq), 3),
        "!=" => (Eager(Ne), 3),
        "<" => (Eager(Lt), 4),
        "<=" => (Eager(Le), 4),
        ">" => (Eager(Gt), 4),
        ">=" => (Eager(Ge), 4),
        "|" => (Eager(BitOr), 5),
        "^" => (Eager(BitXor), 6),
        "&" => (Eager(BitAnd), 7),
        "<<" => (Eager(Shl), 8),
        ">>" => (Eager(Shr), 8),
        "+" => (Eager(Add), 9),
        "-" => (Eager(Sub), 9),
        "*" => (Eager(Mul), 10),
        "/" => (Eager(Div), 10),
        "%" => (Eager(Rem), 10),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn returned(input: &str) -> Expr {
        let source = format!("fn f() -> i32 {{ return {input} }}");
        let mut functions = parse(&source).unwrap().functions;
        let stmt = functions[0].body.pop().unwrap();
        let StmtKind::Return(expr) = stmt.kind else {
            panic!("expected a return statement")
        };
        expr
    }

    fn binary(expr: Expr, expected: Binary) -> (Expr, Expr) {
        let ExprKind::Binary(op, left, right) = expr.kind else {
            panic!("expected a binary expression")
        };
        assert_eq!(op, expected);
        (*left, *right)
    }

    fn logical(expr: Expr, expected: Logical) -> (Expr, Expr) {
        let ExprKind::Logical(op, left, right) = expr.kind else {
            panic!("expected a logical expression")
        };
        assert_eq!(op, expected);
        (*left, *right)
    }

    #[test]
    fn byte_values_stay_distinct_from_untyped_integer_literals() {
        let (left, right) = binary(returned(r"(b'\x41') + 0x41"), Binary::Add);
        assert!(matches!(left.kind, ExprKind::Byte(b'A')));
        assert!(matches!(right.kind, ExprKind::Int(65)));
    }

    #[test]
    fn logical_operators_bind_after_equality_and_group_left_to_right() {
        let tree = returned("a||b||x & mask != 0 && !y && z == flag");
        let (left, right) = logical(tree, Logical::Or);
        logical(left, Logical::Or);
        let (left, right) = logical(right, Logical::And);
        binary(right, Binary::Eq);
        let (left, right) = logical(left, Logical::And);
        assert!(matches!(right.kind, ExprKind::Unary(Unary::Not, _)));
        let (masked, _) = binary(left, Binary::Ne);
        binary(masked, Binary::BitAnd);
        let (group, _) = logical(returned("(ok || done) && ready"), Logical::And);
        logical(group, Logical::Or);
    }

    #[test]
    fn precedence_and_associativity() {
        let (comparison, _) = binary(returned("8 - 5 - 2 * -3 < 9 == !false"), Binary::Eq);
        let (sum, _) = binary(comparison, Binary::Lt);
        let (left, right) = binary(sum, Binary::Sub);
        binary(left, Binary::Sub);
        let (_, negative) = binary(right, Binary::Mul);
        assert!(matches!(negative.kind, ExprKind::Unary(Unary::Neg, _)));

        let (grouped, _) = binary(returned("(1 + 2) * 3"), Binary::Mul);
        binary(grouped, Binary::Add);
    }

    #[test]
    fn casts_apply_after_unary_and_before_binary_operations() {
        let (left, product) = binary(returned("-1 as i64 as u8 + x * p.tag as u8"), Binary::Add);
        let ExprKind::Cast(first, Type::U8) = left.kind else {
            panic!("expected the final cast")
        };
        let ExprKind::Cast(negative, Type::I64) = first.kind else {
            panic!("expected the initial cast")
        };
        assert!(matches!(negative.kind, ExprKind::Unary(Unary::Neg, _)));
        let (_, right) = binary(product, Binary::Mul);
        assert!(matches!(right.kind, ExprKind::Cast(field, Type::U8)
            if matches!(field.kind, ExprKind::Field(..))));
        let ExprKind::Cast(value, Type::U16) = returned("*p as u16").kind else {
            panic!("expected cast")
        };
        assert!(matches!(value.kind, ExprKind::Deref(_)));
    }

    #[test]
    fn top_level_visibility_constants_and_reserved_words() {
        let module = parse(
            "pub const MASK: u8 = 0xff;
             const ENABLED: bool = MASK != 0
             pub packed struct Packet { tag: u8 }
             struct Local { data: u16 }
             pub fn read(p: &Packet) -> u8 { return p.tag & MASK }
             fn main() -> i32 { return 0 }",
        )
        .unwrap();
        assert!(module.constants[0].public);
        assert_eq!(module.constants[0].name.text, "MASK");
        assert_eq!(module.constants[0].ty, Type::U8);
        assert!(!module.constants[1].public);
        assert_eq!(module.constants[1].ty, Type::Bool);
        assert!(matches!(
            module.constants[1].value.kind,
            ExprKind::Binary(Binary::Ne, _, _)
        ));
        assert!(module.structs[0].public && module.structs[0].packed);
        assert!(!module.structs[1].public);
        assert!(module.functions[0].public);
        assert!(!module.functions[1].public);
        for keyword in ["import", "pub", "const", "as"] {
            assert!(parse(&format!("fn {keyword}() -> i32 {{ return 0 }}")).is_err());
        }
        for invalid in [
            "const M = 1",
            "const M: [i32; 1] = [1]",
            "const R: &i32 = &x",
            "pub pub fn f() -> i32 { return 0 }",
            "fn f() -> i32 { return 0 as bool }",
            "fn f() -> i32 { return 0 as &i32 }",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }

    fn imported(source: &str) -> Result<Module> {
        let mut tokens = crate::lexer::lex(source)?;
        for token in &mut tokens {
            token.span.start += 100;
            token.span.end += 100;
        }
        parse_tokens(
            tokens,
            7,
            &HashMap::from([("wire.Packet".to_owned(), 3)]),
            &HashMap::from([("wire", "wire"), ("io", "std.io"), ("add", "add")]),
        )
    }

    #[test]
    fn global_type_ids_and_qualified_names_use_the_import_tables() {
        let source = "pub const LEN: i32 = size_of(wire.Packet)
            fn read(p: &wire.Packet, q: &mut Local) -> i32 {
                var local: Local = Local { x: 1 }
                var a: wire.Packet = wire.Packet { tag: wire.TAG }
                io.println(align_of(wire.Packet))
                wire.wrap(add.wrap(1, 2))
                return wire.read(&a) + offset_of(wire.Packet, tag)
            }
            struct Local { x: i32 }";
        let module = imported(source).unwrap();
        let item = &module.constants[0];
        assert_eq!(item.name.span.start, 100 + source.find("LEN").unwrap());
        assert!(matches!(item.value.kind, ExprKind::SizeOf(3)));
        let f = &module.functions[0];
        assert_eq!(f.params[0].1, Type::StructRef(3, false));
        assert_eq!(f.params[1].1, Type::StructRef(7, true));
        let StmtKind::Var(_, Some(Type::Struct(7)), local) = &f.body[0].kind else {
            panic!()
        };
        assert!(matches!(local.kind, ExprKind::Struct(7, _)));
        let StmtKind::Var(_, Some(Type::Struct(3)), value) = &f.body[1].kind else {
            panic!()
        };
        let ExprKind::Struct(3, fields) = &value.kind else {
            panic!()
        };
        assert!(matches!(&fields[0].1.kind, ExprKind::Var(name) if name == "wire.TAG"));
        assert!(matches!(
            f.body[2].kind,
            StmtKind::PrintValue(Expr {
                kind: ExprKind::AlignOf(3),
                ..
            })
        ));
        let StmtKind::Call(expr) = &f.body[3].kind else {
            panic!()
        };
        assert!(
            matches!(&expr.kind, ExprKind::Call(name, args) if name == "wire.wrap"
            && matches!(args[0].kind, ExprKind::Binary(Binary::WrapAdd, _, _)))
        );
        let StmtKind::Return(value) = &f.body[4].kind else {
            panic!()
        };
        let ExprKind::Binary(Binary::Add, call, offset) = &value.kind else {
            panic!()
        };
        assert!(matches!(&call.kind, ExprKind::Call(name, _) if name == "wire.read"));
        assert!(matches!(offset.kind, ExprKind::OffsetOf(3, _)));
    }

    #[test]
    fn sequences_resolve_forward_and_imported_struct_element_types() {
        let module = imported(
            "fn fill(dst: &mut [wire.Packet], fixed: &[Local; 3], src: &[Local]) -> i32 {
                let local: [Local; 3] = [Local { x: 0 }; 3]
                var data: [wire.Packet; 1] = [wire.Packet { tag: 7 }]
                let all: &mut [wire.Packet; 1] = &mut data
                dst[0] = wire.Packet { tag: 1 }
                dst[0].tag = fixed[1].x
                let p = &mut dst[0].tag
                return src.len
            }
            packed struct Local { x: u8 }",
        )
        .unwrap();
        let f = &module.functions[0];
        let imported = Element::Struct(3);
        let local = Element::Struct(7);
        assert_eq!(f.params[0].1, Type::Slice(imported, true));
        assert_eq!(f.params[1].1, Type::ArrayRef(local, 3, false));
        assert_eq!(f.params[2].1, Type::Slice(local, false));
        assert!(matches!(&f.body[0].kind, StmtKind::Let(_, Some(ty), expr)
            if *ty == Type::Array(local, 3) && matches!(expr.kind, ExprKind::Repeat(_, 3))));
        assert!(matches!(&f.body[1].kind, StmtKind::Var(_, Some(ty), expr)
            if *ty == Type::Array(imported, 1) && matches!(expr.kind, ExprKind::Array(_))));
        assert!(matches!(&f.body[2].kind, StmtKind::Let(_, Some(ty), _)
            if *ty == Type::ArrayRef(imported, 1, true)));
        assert!(matches!(&f.body[3].kind, StmtKind::Assign(target, value)
            if matches!(target.kind, ExprKind::Index(..)) && matches!(value.kind, ExprKind::Struct(3, _))));
        assert!(matches!(&f.body[4].kind, StmtKind::Assign(target, _)
            if matches!(&target.kind, ExprKind::Field(base, field)
                if matches!(base.kind, ExprKind::Index(..)) && field.text == "tag")));
        assert!(matches!(&f.body[5].kind, StmtKind::Let(_, _, value)
            if matches!(&value.kind, ExprKind::Borrow(true, arg)
                if matches!(arg.kind, ExprKind::Field(..)))));
    }

    #[test]
    fn sequences_reject_nested_arrays_references_and_bare_slices() {
        for ty in [
            "[wire.Packet]",
            "[&wire.Packet; 2]",
            "&mut [&wire.Packet]",
            "[[wire.Packet; 2]; 2]",
            "&[[wire.Packet; 2]]",
            "&mut [wire.Packet; 0]",
        ] {
            let source = format!("fn f(x: {ty}) -> i32 {{ return 0 }}");
            assert!(imported(&source).is_err(), "{ty}");
        }
        assert!(imported("struct Bad { items: [wire.Packet; 1] }").is_err());
    }

    #[test]
    fn inaccessible_qualified_structs_are_rejected() {
        for input in [
            "fn f(x: &unknown.Packet) -> i32 {}",
            "fn f(x: &wire.Hidden) -> i32 {}",
            "fn f(x: &mut [unknown.Packet]) -> i32 {}",
            "fn f(x: &[wire.Hidden; 3]) -> i32 {}",
            "fn f() -> i32 { let x: [Missing; 1] = [0] return 0 }",
            "fn f() -> i32 { let x = wire.Hidden { tag: 0 } return 0 }",
            "const N: i32 = size_of(wire.Hidden)",
        ] {
            let err = imported(input).unwrap_err();
            assert!(err.span.start >= 100 && err.span.end <= 100 + input.len());
            assert!(err.message.contains("unknown"));
        }
    }

    #[test]
    fn bitwise_precedence_distinguishes_binary_and_unary_operators() {
        let (ordered, _) = binary(returned("a | b ^ c & d << e + ~f * g < h == i"), Binary::Eq);
        let (bits, _) = binary(ordered, Binary::Lt);
        let (_, xor) = binary(bits, Binary::BitOr);
        let (_, and) = binary(xor, Binary::BitXor);
        let (_, shift) = binary(and, Binary::BitAnd);
        let (_, sum) = binary(shift, Binary::Shl);
        let (_, product) = binary(sum, Binary::Add);
        let (inverted, _) = binary(product, Binary::Mul);
        assert!(matches!(inverted.kind, ExprKind::Unary(Unary::BitNot, _)));
        let (left, _) = binary(returned("a << b >> c"), Binary::Shr);
        binary(left, Binary::Shl);
        let (call, _) = binary(returned("read(&x) & 0xff"), Binary::BitAnd);
        assert!(matches!(call.kind, ExprKind::Call(_, args)
            if matches!(args[0].kind, ExprKind::Borrow(false, _))));
    }

    #[test]
    fn hex_integers_validate_digits_prefix_and_range() {
        assert!(matches!(returned("0XfF").kind, ExprKind::Int(255)));
        assert!(matches!(
            returned("0xffffffffffffffff").kind,
            ExprKind::Int(u64::MAX)
        ));
        for input in [
            "0x",
            "0Xg",
            "0x12t",
            "0x_1",
            "0xf_u8",
            "0x10u8",
            "0x10000000000000000",
        ] {
            assert!(
                parse(&format!("fn f() -> u64 {{ return {input} }}")).is_err(),
                "{input}"
            );
        }
        assert!(parse("fn f(a: &[u8; 0x10]) -> i32 { return 0 }").is_err());
    }

    #[test]
    fn struct_types_and_layout_queries_resolve_in_declaration_order() {
        let source = r#"
            // struct Comment does not occupy a type index.
            fn inspect(p: &Header, q: &mut Packet) -> i32 {
                io.println("struct Text")
                var value: Packet = Packet { tag: 0x10, delta: -2, }
                q.tag = value.tag
                let ptr = &mut value.delta
                io.println(size_of(Packet))
                io.println(align_of(Header))
                return offset_of(Packet, delta)
            }
            struct Header { small: i8, count: u16, flag: bool, }
            packed struct Packet { tag: u8, delta: i16 }
            fn wide(a: i64, b: u64) -> i64 { return a }
        "#;
        let module = parse(source).unwrap();
        assert_eq!(module.structs.len(), 2);
        assert!(!module.structs[0].packed);
        assert_eq!(module.structs[0].fields[1].1, Scalar::U16);
        assert!(module.structs[1].packed);
        assert_eq!(module.structs[1].name.text, "Packet");
        assert_eq!(module.structs[1].fields[1].1, Scalar::I16);
        let f = &module.functions[0];
        assert_eq!(f.params[0].1, Type::StructRef(0, false));
        assert_eq!(f.params[1].1, Type::StructRef(1, true));
        let StmtKind::Var(_, Some(Type::Struct(1)), value) = &f.body[1].kind else {
            panic!()
        };
        assert!(matches!(&value.kind, ExprKind::Struct(1, fields) if fields[0].0.text == "tag"));
        let StmtKind::Assign(lhs, rhs) = &f.body[2].kind else {
            panic!()
        };
        assert!(matches!(&lhs.kind, ExprKind::Field(_, field) if field.text == "tag"));
        assert!(matches!(&rhs.kind, ExprKind::Field(_, field) if field.text == "tag"));
        let StmtKind::Let(_, _, borrow) = &f.body[3].kind else {
            panic!()
        };
        assert!(matches!(&borrow.kind, ExprKind::Borrow(true, arg)
            if matches!(arg.kind, ExprKind::Field(..))));
        assert!(matches!(
            &f.body[4].kind,
            StmtKind::PrintValue(Expr {
                kind: ExprKind::SizeOf(1),
                ..
            })
        ));
        assert!(matches!(
            &f.body[5].kind,
            StmtKind::PrintValue(Expr {
                kind: ExprKind::AlignOf(0),
                ..
            })
        ));
        assert!(
            matches!(&f.body[6].kind, StmtKind::Return(Expr {kind: ExprKind::OffsetOf(1, field), ..})
            if field.text == "delta")
        );
        assert_eq!(module.functions[1].params[0].1, Type::I64);
        assert_eq!(module.functions[1].params[1].1, Type::U64);
    }

    #[test]
    fn contextual_names_preserve_calls_fields_and_blocks() {
        let module = parse(
            "struct flag { wrap: u8, println: i32 }
             fn packed(flag: bool, x: i32) -> i32 {
                if flag { size_of(x) }
                while flag { break }
                var io = flag { wrap: 0, println: 0 }
                io.println = 1
                io.wrap = 2
                return io.println
             }",
        )
        .unwrap();
        let body = &module.functions[0].body;
        let StmtKind::If(_, yes, _) = &body[0].kind else {
            panic!()
        };
        assert!(matches!(yes[0].kind, StmtKind::Call(_)));
        assert!(matches!(body[3].kind, StmtKind::Assign(..)));
        assert!(matches!(body[4].kind, StmtKind::Assign(..)));
    }

    #[test]
    fn rejects_invalid_struct_definitions_and_unknown_types() {
        for source in [
            "struct A {}",
            "struct A { len: u8 }",
            "struct A { x: u8, x: u32 }",
            "struct A { x: u8 } packed struct A { y: i64 }",
            "struct A { x: &u32 }",
            "struct A { x: [i32; 2] }",
            "struct A { x: A }",
            "fn f(x: &Missing) -> i32 { return 0 }",
            "fn f() -> i32 { let x = Unknown { field: 1 } return 0 }",
            "struct A { x: u8 } fn f() -> i32 { return offset_of(A) }",
        ] {
            assert!(parse(source).is_err(), "{source}");
        }
    }

    #[test]
    fn functions_comments_and_branches() {
        let source = "// valid UTF-8: π\r\nfn clamp(x: u32, ok: bool,) -> u32 {
            let _value2: u32 = add.wrap(x, 1,);
            if ok { return _value2 } else { return 0; }
        }
        fn main() -> i32 { let n = clamp(12, true,) return 0 }";
        let functions = parse(source).unwrap().functions;
        assert_eq!(functions.len(), 2);
        let f = &functions[0];
        assert_eq!(&source[f.name.span.start..f.name.span.end], "clamp");
        assert_eq!(f.params[1].1, Type::Bool);
        assert_eq!(f.result, Type::U32);
        let StmtKind::Let(_, Some(Type::U32), expr) = &f.body[0].kind else {
            panic!()
        };
        assert!(matches!(expr.kind, ExprKind::Binary(Binary::WrapAdd, _, _)));
        assert_eq!(&source[expr.span.start..expr.span.end], "add.wrap(x, 1,)");
        assert!(matches!(f.body[1].kind, StmtKind::If(_, _, _)));
        let StmtKind::Let(_, None, expr) = &functions[1].body[0].kind else {
            panic!()
        };
        assert!(matches!(&expr.kind, ExprKind::Call(name, args)
            if name == "clamp" && args.len() == 2));
    }

    #[test]
    fn each_else_if_is_a_nested_if_with_its_own_source_span() {
        let source = "fn f() -> i32 {
            if a {} else if b { return 2 } else if c {} else { return 4 }
            if d {} else if e {}
        }";
        let module = parse(source).unwrap();
        let body = &module.functions[0].body;
        assert_eq!(body.len(), 2);
        fn otherwise(stmt: &Stmt) -> &[Stmt] {
            let StmtKind::If(_, _, no) = &stmt.kind else {
                panic!("expected an if statement")
            };
            no
        }
        let second = &otherwise(&body[0])[0];
        assert_eq!(
            &source[second.span.start..second.span.end],
            "if b { return 2 } else if c {} else { return 4 }"
        );
        let third = &otherwise(second)[0];
        assert!(matches!(otherwise(third)[0].kind, StmtKind::Return(_)));
        assert!(otherwise(&otherwise(&body[1])[0]).is_empty());
    }

    #[test]
    fn else_if_chains_count_toward_the_block_depth_limit() {
        let chain = |n| {
            format!(
                "fn f() -> i32 {{ if true {{}} {} }}",
                "else if true {} ".repeat(n)
            )
        };
        parse(&chain(MAX_DEPTH - 1)).unwrap();
        for n in [MAX_DEPTH, 10_000] {
            let error = parse(&chain(n)).unwrap_err();
            assert!(error.message.contains("block nesting"));
        }
        for stmt in [
            "if x {} else if {}",
            "if x {} else if y",
            "if x {} else y {}",
        ] {
            assert!(parse(&format!("fn f() -> i32 {{ {stmt} }}")).is_err());
        }
    }

    #[test]
    fn wrap_intrinsics_require_two_arguments() {
        binary(returned("sub.wrap(x, y)"), Binary::WrapSub);
        binary(returned("mul.wrap(x, y)"), Binary::WrapMul);
        for expr in ["add.wrap()", "mul.wrap(1)", "sub.wrap(1, 2, 3)"] {
            let source = format!("fn f() -> i32 {{ return {expr} }}");
            let error = parse(&source).unwrap_err();
            assert_eq!(&source[error.span.start..error.span.end], expr);
            assert!(error.message.contains("two arguments"));
        }
    }

    #[test]
    fn slices_and_fixed_array_references_are_distinct() {
        let module = parse(
            "fn copy(src: &[u8], dst: &mut [i16], fixed: &[bool; 4]) -> i32 {
                let prefix: &[u8] = &src[..2]
                let suffix: &mut [i16] = &mut dst[1..]
                return prefix.len
            }",
        )
        .unwrap();
        let f = &module.functions[0];
        assert_eq!(
            f.params[0].1,
            Type::Slice(Element::Scalar(Scalar::U8), false)
        );
        assert_eq!(
            f.params[1].1,
            Type::Slice(Element::Scalar(Scalar::I16), true)
        );
        assert_eq!(
            f.params[2].1,
            Type::ArrayRef(Element::Scalar(Scalar::Bool), 4, false)
        );
        assert!(matches!(
            f.body[0].kind,
            StmtKind::Let(_, Some(Type::Slice(Element::Scalar(Scalar::U8), false)), _)
        ));
        assert!(matches!(
            f.body[1].kind,
            StmtKind::Let(_, Some(Type::Slice(Element::Scalar(Scalar::I16), true)), _)
        ));
        for ty in ["[u8]", "mut [i16]", "&[]", "&[&u8]", "&[u8;]", "&[[i8; 2]]"] {
            assert!(
                parse(&format!("fn f(a: {ty}) -> i32 {{ return 0 }}")).is_err(),
                "{ty}"
            );
        }
    }

    #[test]
    fn range_endpoints_are_optional_and_bind_before_borrow() {
        for (range, low, high) in [
            ("[..]", false, false),
            ("[i..]", true, false),
            ("[..a.len]", false, true),
            ("[i + 1..a.len - 1]", true, true),
        ] {
            let value = returned(&format!("&mut a{range}"));
            let ExprKind::Borrow(true, target) = value.kind else {
                panic!("expected an exclusive borrow")
            };
            let ExprKind::Range(base, start, end) = target.kind else {
                panic!("expected a range")
            };
            assert!(matches!(base.kind, ExprKind::Var(name) if name == "a"));
            assert_eq!(start.is_some(), low);
            assert_eq!(end.is_some(), high);
        }
        assert!(matches!(returned("a[i + 1]").kind, ExprKind::Index(..)));
        assert!(matches!(returned("a.len").kind, ExprKind::Len(_)));
        for range in [
            "[]",
            "[.]",
            "[...]",
            "[0..=1]",
            "[..1..]",
            "[1..2..3]",
            "[..,]",
        ] {
            assert!(
                parse(&format!("fn f() -> i32 {{ let s = &a{range} }}")).is_err(),
                "{range}"
            );
        }
    }

    #[test]
    fn repeated_literals_preserve_one_initializer_and_a_decimal_count() {
        let ExprKind::Repeat(init, 65_536) = returned("[next(1) + 2; 65536]").kind else {
            panic!("expected a repeated initializer");
        };
        binary(*init, Binary::Add);
        assert!(matches!(returned("[true; 1]").kind, ExprKind::Repeat(_, 1)));
        assert!(matches!(returned("[1,]").kind, ExprKind::Array(items) if items.len() == 1));
        for count in [
            "",
            "0",
            "65537",
            "0x10",
            "size",
            "-1",
            "1 + 1",
            "3,",
            "18446744073709551616",
        ] {
            assert!(
                parse(&format!("fn f() -> i32 {{ let a = [0; {count}] }}")).is_err(),
                "{count}"
            );
        }
    }

    #[test]
    fn quoted_bytes_are_expressions_and_direct_println_keeps_its_fast_path() {
        let module = parse(
            r#"
            fn main() -> i32 {
                let hi: &[u8] = "A\0β\n"
                io.println("A\0β\n")
                io.println("β".len)
                io.println("Hi"[0])
                io.println(("nested"))
                io.write(&"hello"[1..3])
                return 0
            }
        "#,
        )
        .unwrap();
        let body = &module.functions[0].body;
        let StmtKind::Let(_, Some(Type::Slice(Element::Scalar(Scalar::U8), false)), value) =
            &body[0].kind
        else {
            panic!()
        };
        assert!(matches!(&value.kind, ExprKind::Text(s) if s == "A\0β\n"));
        assert!(matches!(&body[1].kind, StmtKind::PrintText(s) if s == "A\0β\n"));
        assert!(matches!(
            &body[2].kind,
            StmtKind::PrintValue(Expr {
                kind: ExprKind::Len(_),
                ..
            })
        ));
        assert!(matches!(
            &body[3].kind,
            StmtKind::PrintValue(Expr {
                kind: ExprKind::Index(..),
                ..
            })
        ));
        assert!(matches!(
            &body[4].kind,
            StmtKind::PrintValue(Expr {
                kind: ExprKind::Text(_),
                ..
            })
        ));
        let StmtKind::Call(write) = &body[5].kind else {
            panic!()
        };
        let ExprKind::Call(_, args) = &write.kind else {
            panic!()
        };
        assert!(matches!(&args[0].kind, ExprKind::Borrow(false, range)
            if matches!(range.kind, ExprKind::Range(..))));
        assert!(matches!(returned(r#""""#).kind, ExprKind::Text(s) if s.is_empty()));
    }

    #[test]
    fn error_output_and_module_aliases_preserve_call_names() {
        let source = r#"
            fn main() -> i32 {
                stream.write_err("invalid path\n")
                io.write_err("missing\n")
                let file = files.open(args.arg(1))
                return files.close(file)
            }
        "#;
        let aliases = HashMap::from([
            ("stream", "std.io"),
            ("files", "std.fs"),
            ("args", "std.env"),
        ]);
        let module = parse_tokens(
            crate::lexer::lex(source).unwrap(),
            0,
            &HashMap::new(),
            &aliases,
        )
        .unwrap();
        let body = &module.functions[0].body;
        for statement in &body[..2] {
            let StmtKind::Call(write) = &statement.kind else {
                panic!()
            };
            assert!(matches!(&write.kind, ExprKind::Call(name, args)
                if name == "std.io.write_err" && matches!(args[0].kind, ExprKind::Text(_))));
        }
        let StmtKind::Let(_, _, open) = &body[2].kind else {
            panic!()
        };
        let ExprKind::Call(name, args) = &open.kind else {
            panic!()
        };
        assert_eq!(name, "files.open");
        assert!(matches!(&args[0].kind, ExprKind::Call(name, _) if name == "args.arg"));
        assert!(
            matches!(returned("io.write_err").kind, ExprKind::Field(_, field) if field.text == "write_err")
        );
    }

    #[test]
    fn byte_io_calls_use_canonical_names_and_preserve_fields() {
        let tokens = crate::lexer::lex(
            "fn f() -> i32 {
                var bytes: [u8; 12] = [0; 12]
                let n = stream.read(&mut bytes[..])
                io.write(&bytes[..n])
                stream.println(n)
                return n
            }",
        )
        .unwrap();
        let module = parse_tokens(
            tokens,
            0,
            &HashMap::new(),
            &HashMap::from([("stream", "std.io")]),
        )
        .unwrap();
        let body = &module.functions[0].body;
        let StmtKind::Let(_, _, read) = &body[1].kind else {
            panic!()
        };
        assert!(matches!(&read.kind, ExprKind::Call(name, args)
            if name == "std.io.read" && args.len() == 1));
        let StmtKind::Call(write) = &body[2].kind else {
            panic!()
        };
        assert!(matches!(&write.kind, ExprKind::Call(name, args)
            if name == "std.io.write" && args.len() == 1));
        assert!(matches!(body[3].kind, StmtKind::PrintValue(_)));
        assert!(
            matches!(returned("io.read").kind, ExprKind::Field(_, field) if field.text == "read")
        );
        assert!(
            matches!(returned("io.write").kind, ExprKind::Field(_, field) if field.text == "write")
        );
    }

    #[test]
    fn array_and_reference_syntax() {
        let functions = parse(
            "fn f(x: &i32, y: &mut u32, a: &[bool; 1], b: &mut [i32; 65536]) -> i32 {
                var values: [i32; 3] = [*x, 2, 3,]
                values[0] = b[values.len - 1]
                return values[0]
            }",
        )
        .unwrap();
        let f = &functions.functions[0];
        assert_eq!(f.params[0].1, Type::Ref(Scalar::I32, false));
        assert_eq!(f.params[1].1, Type::Ref(Scalar::U32, true));
        assert_eq!(
            f.params[2].1,
            Type::ArrayRef(Element::Scalar(Scalar::Bool), 1, false)
        );
        assert_eq!(
            f.params[3].1,
            Type::ArrayRef(Element::Scalar(Scalar::I32), MAX_ARRAY_LENGTH, true)
        );
        let StmtKind::Var(_, Some(Type::Array(Element::Scalar(Scalar::I32), 3)), expr) =
            &f.body[0].kind
        else {
            panic!("expected a mutable fixed array")
        };
        assert!(matches!(&expr.kind, ExprKind::Array(values) if values.len() == 3));
        let StmtKind::Assign(target, rhs) = &f.body[1].kind else {
            panic!("expected assignment");
        };
        assert!(matches!(target.kind, ExprKind::Index(..)));
        assert!(matches!(rhs.kind, ExprKind::Index(..)));
    }

    #[test]
    fn postfix_operators_bind_before_borrow_and_arithmetic() {
        let ExprKind::Borrow(false, item) = returned("&items[i + 1]").kind else {
            panic!("expected a shared borrow");
        };
        let ExprKind::Index(_, index) = item.kind else {
            panic!("expected an index")
        };
        binary(*index, Binary::Add);
        let (len, wrapped) = binary(returned("add.len + add.wrap(x, y)"), Binary::Add);
        assert!(matches!(len.kind, ExprKind::Len(_)));
        binary(wrapped, Binary::WrapAdd);
        let (deref, _) = binary(returned("*p * 2"), Binary::Mul);
        assert!(matches!(deref.kind, ExprKind::Deref(_)));
    }

    #[test]
    fn distinguishes_dereference_assignment_from_multiplication() {
        let functions = parse(
            "fn f(scale: i32) -> i32 {
                var x = 1
                {
                    let p = &mut x
                    *p = *p + 1
                    *p = *p
                         * scale
                    bump(p);
                }
                if x
                   * x == 9 { return x }
                return 0
            }",
        )
        .unwrap();
        let body = &functions.functions[0].body;
        let StmtKind::Block(inner) = &body[1].kind else {
            panic!("expected a scoped block")
        };
        let StmtKind::Let(_, None, borrow) = &inner[0].kind else {
            panic!("expected a binding")
        };
        assert!(matches!(borrow.kind, ExprKind::Borrow(true, _)));
        let StmtKind::Assign(target, rhs) = &inner[2].kind else {
            panic!("expected assignment")
        };
        assert!(matches!(target.kind, ExprKind::Deref(_)));
        assert!(matches!(rhs.kind, ExprKind::Binary(Binary::Mul, _, _)));
        assert!(matches!(inner[3].kind, StmtKind::Call(_)));
        assert!(matches!(body[2].kind, StmtKind::If(..)));
    }

    #[test]
    fn compound_assignments_keep_one_target_and_a_complete_right_operand() {
        use Binary::*;
        for (symbol, expected) in [
            ("+=", Add),
            ("-=", Sub),
            ("*=", Mul),
            ("/=", Div),
            ("%=", Rem),
            ("&=", BitAnd),
            ("|=", BitOr),
            ("^=", BitXor),
            ("<<=", Shl),
            (">>=", Shr),
        ] {
            let source =
                format!("fn f() -> i32 {{ items[next()].n {symbol} x + 1 * y *p {symbol} 3 }}");
            let module = parse(&source).unwrap();
            let body = &module.functions[0].body;
            assert_eq!(body.len(), 2);
            let StmtKind::Update(place, op, rhs) = &body[0].kind else {
                panic!("expected update with {symbol}")
            };
            assert_eq!(*op, expected);
            assert_eq!(&source[place.span.start..place.span.end], "items[next()].n");
            assert_eq!(&source[rhs.span.start..rhs.span.end], "x + 1 * y");
            assert!(matches!(body[1].kind, StmtKind::Update(ref target, op, _)
                if matches!(target.kind, ExprKind::Deref(_)) && op == expected));
        }
    }

    #[test]
    fn compound_assignments_require_a_place_and_stand_alone() {
        for statement in [
            "f() += 1",
            "(x + 1) -= 2",
            "xs[..] &= mask",
            "x *= y += 2",
            "let y = x %= 2",
            "defer x |= 1",
            "x &&= true",
            "x + = 1",
            "x <<= ",
        ] {
            let source = format!("fn f() -> i32 {{ {statement} }}");
            assert!(parse(&source).is_err(), "{statement}");
        }
    }

    #[test]
    fn defer_accepts_direct_calls_qualified_calls_and_both_print_forms() {
        let source = r#"
            fn f(fd: i32) -> i32 {
                defer release();
                defer files.close(fd)
                defer io.println("done\n")
                defer out.println(step(fd));
                defer out.write_err("bye")
                return 0
            }
        "#;
        let aliases = HashMap::from([("files", "std.fs"), ("out", "std.io")]);
        let module = parse_tokens(
            crate::lexer::lex(source).unwrap(),
            0,
            &HashMap::new(),
            &aliases,
        )
        .unwrap();
        let body = &module.functions[0].body;
        let deferred = |i: usize| {
            let StmtKind::Defer(statement) = &body[i].kind else {
                panic!("expected a deferred call")
            };
            statement.as_ref()
        };
        let span = body[0].span;
        assert_eq!(&source[span.start..span.end], "defer release();");
        for (i, expected, count) in [
            (0, "release", 0),
            (1, "files.close", 1),
            (4, "std.io.write_err", 1),
        ] {
            let StmtKind::Call(call) = deferred(i) else {
                panic!("expected a function call")
            };
            assert!(matches!(&call.kind, ExprKind::Call(name, args)
                if name == expected && args.len() == count));
        }
        assert!(matches!(deferred(2), StmtKind::PrintText(s) if s == "done\n"));
        assert!(matches!(deferred(3), StmtKind::PrintValue(expr)
            if matches!(&expr.kind, ExprKind::Call(name, _) if name == "step")));
        assert!(matches!(body[5].kind, StmtKind::Return(_)));
    }

    #[test]
    fn defer_rejects_non_calls_and_nested_defer_without_recursion() {
        for target in [
            "",
            "x",
            "x = 1",
            "let x = f()",
            "return f()",
            "break",
            "{ f() }",
            "f() + 1",
            "add.wrap(1, 2)",
            "io.println()",
            "io.println(1, 2)",
        ] {
            let source = format!("fn f() -> i32 {{ defer {target} }}");
            assert!(parse(&source).is_err(), "{target}");
        }
        let source = format!("fn f() -> i32 {{ {}f() }}", "defer ".repeat(10_000));
        let err = parse(&source).unwrap_err();
        assert!(err.message.contains("a function call after `defer`"));
        assert_eq!(err.span.start, "fn f() -> i32 { defer ".len());
    }

    #[test]
    fn for_loop_bounds_are_separate_expressions_with_source_spans() {
        let src =
            "fn f() -> i32 { for index in low + 1..size(&xs[1..]) - 1 { continue } return 0 }";
        let module = parse(src).unwrap();
        let stmt = &module.functions[0].body[0];
        let StmtKind::For(name, low, high, body) = &stmt.kind else {
            panic!("expected a range loop")
        };
        assert_eq!(name.text, "index");
        assert_eq!(&src[low.span.start..low.span.end], "low + 1");
        assert_eq!(&src[high.span.start..high.span.end], "size(&xs[1..]) - 1");
        assert!(matches!(body[0].kind, StmtKind::Continue));
        assert_eq!(
            &src[stmt.span.start..stmt.span.end],
            "for index in low + 1..size(&xs[1..]) - 1 { continue }"
        );
    }

    #[test]
    fn for_loop_requires_a_name_two_endpoints_and_a_block() {
        for stmt in [
            "for in 1..2 {}",
            "for var i in 1..2 {}",
            "for i = 1..2 {}",
            "for i in ..2 {}",
            "for i in 1.. {}",
            "for i in 1..=2 {}",
            "for i in 1..2..3 {}",
            "for i in xs {}",
            "for i in 0..3 break",
        ] {
            let source = format!("fn f() -> i32 {{ {stmt} return 0 }}");
            assert!(parse(&source).is_err(), "{stmt}");
        }
    }

    #[test]
    fn loop_statements_allow_optional_semicolons() {
        let f = parse(
            "fn f() -> i32 {
                var i = 0;
                while i < 3 {
                    i = i + 1;
                    if i == 2 { continue; }
                    break
                }
                return i
            }",
        )
        .unwrap();
        let StmtKind::While(_, body) = &f.functions[0].body[1].kind else {
            panic!("expected a loop")
        };
        assert!(matches!(body[0].kind, StmtKind::Assign(..)));
        let StmtKind::If(_, then_body, _) = &body[1].kind else {
            panic!("expected a branch")
        };
        assert!(matches!(then_body[0].kind, StmtKind::Continue));
        assert!(matches!(body[2].kind, StmtKind::Break));
    }

    #[test]
    fn rejects_invalid_array_types_literals_and_assignments() {
        for stmt in [
            "var a: [u32; 0] = [1]",
            "let a: [i32; 65537] = [1]",
            "let a: [i32; size] = [1]",
            "let a: [[bool; 2]; 1] = [[true, false]]",
            "let a: [&i32; 1] = [&x]",
            "let a: &&i32 = x",
            "let a = []",
            "let a = [1,,2]",
            "let x = a[]",
            "let x = a.",
            "a.len = 2",
            "a + b = 2",
            "f() = 3",
            "x + 1",
            "x *",
        ] {
            assert!(
                parse(&format!("fn f() -> i32 {{ {stmt} }}")).is_err(),
                "{stmt}"
            );
        }
    }

    #[test]
    fn rejects_invalid_tokens_and_syntax_at_byte_boundaries() {
        for (source, culprit) in [
            ("fn f() -> i32 { return 1 + π }", "π"),
            (
                "fn f() -> i32 { return 18446744073709551616 }",
                "18446744073709551616",
            ),
            ("fn let() -> i32 {}", "let"),
            ("fn f() -> byte {}", "byte"),
            ("fn f() -> i32 { return (1 + ) }", ")"),
            ("fn f() -> i32 { return a && || b }", "||"),
            ("fn f() -> i32 { return &&a }", "&&"),
            ("fn f() -> i32 { return x || }", "}"),
            ("fn f() -> i32 { return foo(1 2) }", "2"),
            ("fn f() -> i32 { return", ""),
            ("fn f() -> i32 { return 0", ""),
        ] {
            let err = parse(source).unwrap_err();
            assert_eq!(&source[err.span.start..err.span.end], culprit);
            if culprit.is_empty() {
                assert_eq!(err.span.start, source.len());
            }
        }
    }

    #[test]
    fn rejects_deep_recursion_and_left_associative_chains() {
        for expr in [
            format!("{}0", "-".repeat(10_000)),
            format!("{}0", "f(".repeat(10_000)),
            format!("{}0", "1+".repeat(10_000)),
            format!("{}0", "& ".repeat(10_000)),
            format!("{}false", "true&&".repeat(10_000)),
            format!("{}false", "true||".repeat(10_000)),
            format!("{}0", "[".repeat(10_000)),
            format!("a{}", "[0]".repeat(10_000)),
            format!("a{}", "[..]".repeat(10_000)),
            format!("{}0", "a[..".repeat(10_000)),
            format!("{}0", "io.read(".repeat(10_000)),
            format!("a{}", ".len".repeat(10_000)),
            format!("a{}", ".field".repeat(10_000)),
            format!("a{}", " as i32".repeat(10_000)),
            format!("{}0", "S { x:".repeat(10_000)),
        ] {
            let source = format!("struct S {{ x: u8 }} fn f() -> i32 {{ return {expr} }}");
            assert!(parse(&source)
                .unwrap_err()
                .message
                .contains("expression nesting"));
        }
        for opener in ["if true {", "while true {", "{"] {
            let source = format!("fn f() -> i32 {{ {}", opener.repeat(10_000));
            assert!(parse(&source)
                .unwrap_err()
                .message
                .contains("block nesting"));
        }
    }

    #[test]
    fn accepts_nesting_at_the_limit() {
        let source = format!(
            "fn f() -> i32 {{ {}return {}0{}{} }}",
            "if true {".repeat(MAX_DEPTH),
            "f(".repeat(MAX_DEPTH - 1),
            ")".repeat(MAX_DEPTH - 1),
            "}".repeat(MAX_DEPTH),
        );
        parse(&source).unwrap();
    }
}
