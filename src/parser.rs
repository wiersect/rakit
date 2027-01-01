use crate::ast::{Binary, Expr, ExprKind, Function, Name, Scalar, Stmt, StmtKind, Type, Unary};
use crate::diagnostic::{Diagnostic, Span};
use crate::lexer::{self, Kind, Token};

type Result<T> = std::result::Result<T, Diagnostic>;
const MAX_DEPTH: usize = 64;
const MAX_ARRAY_LENGTH: usize = 65_536;

pub fn parse(source: &str) -> Result<Vec<Function>> {
    let mut parser = Parser {
        tokens: lexer::lex(source)?,
        pos: 0,
    };
    let mut functions = Vec::new();
    while parser.current().kind != Kind::Eof {
        functions.push(parser.function()?);
    }
    Ok(functions)
}

struct Parser<'s> {
    tokens: Vec<Token<'s>>,
    pos: usize,
}

impl<'s> Parser<'s> {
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

    fn ty(&mut self) -> Result<Type> {
        let borrowed = self.take("&");
        let mutable = borrowed && self.take("mut");
        let array = self.take("[");
        let scalar = match self.current().text {
            "i32" => Scalar::I32,
            "u32" => Scalar::U32,
            "bool" => Scalar::Bool,
            _ => return Err(self.expected("a scalar type (`i32`, `u32`, or `bool`)")),
        };
        self.pos += 1;
        if array {
            self.expect(";")?;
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
            self.expect("]")?;
            Ok(if borrowed {
                Type::ArrayRef(scalar, len, mutable)
            } else {
                Type::Array(scalar, len)
            })
        } else if borrowed {
            Ok(Type::Ref(scalar, mutable))
        } else {
            Ok(scalar.into())
        }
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

    fn function(&mut self) -> Result<Function> {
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
            params,
            result,
            body,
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
            let kind = if self.take("if") {
                let condition = self.expression()?;
                let yes = self.block(depth + 1)?;
                let no = if self.take("else") {
                    self.block(depth + 1)?
                } else {
                    Vec::new()
                };
                StmtKind::If(condition, yes, no)
            } else if self.take("while") {
                let condition = self.expression()?;
                StmtKind::While(condition, self.block(depth + 1)?)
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

    fn simple_statement(&mut self) -> Result<StmtKind> {
        let token = self.current();
        if token.text == "io"
            && self.tokens[self.pos + 1].text == "."
            && self.tokens[self.pos + 2].text == "println"
        {
            self.pos += 3;
            self.expect("(")?;
            let argument = self.current();
            let statement = if argument.kind == Kind::Text {
                self.pos += 1;
                StmtKind::PrintText(decode_text(argument.text))
            } else {
                StmtKind::PrintValue(self.expression()?)
            };
            self.expect(")")?;
            return Ok(statement);
        }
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
        if token.kind != Kind::Name && !matches!(token.text, "*" | "(") {
            return Err(self.expected("a statement or `}`"));
        }
        let target = self.expression()?;
        if self.take("=") {
            if !matches!(
                target.kind,
                ExprKind::Var(_) | ExprKind::Index(_, _) | ExprKind::Deref(_)
            ) {
                return Err(Diagnostic::new(target.span, "invalid assignment target"));
            }
            Ok(StmtKind::Assign(target, self.expression()?))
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
                let (index, index_height) = self.expr(0, depth + 1)?;
                self.expect("]")?;
                height = height.max(index_height) + 1;
                kind = ExprKind::Index(base, Box::new(index));
            } else {
                self.expect(".")?;
                self.expect("len")?;
                height += 1;
                kind = ExprKind::Len(base);
            }
            if depth + height > MAX_DEPTH {
                return Err(expression_limit(self.span_from(start)));
            }
        }
        while let Some((op, prec)) = infix(self.current().text) {
            // A semicolon-free binding may be followed by `*p = value`.
            // A lone `*` or `* p ==` still belongs to this expression.
            let next_assignment = op == Binary::Mul
                && self.tokens[self.pos + 1].kind == Kind::Name
                && self.tokens[self.pos + 2].text == "=";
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
            let left = Expr { kind, span };
            kind = ExprKind::Binary(op, Box::new(left), Box::new(right));
        }
        Ok((
            Expr {
                kind,
                span: self.span_from(start),
            },
            height,
        ))
    }

    fn prefix(&mut self, depth: usize) -> Result<(ExprKind, usize)> {
        let token = self.current();
        if token.kind == Kind::Eof {
            return Err(self.expected("an expression"));
        }
        self.pos += 1;
        match token.text {
            "(" => {
                let (inner, height) = self.expr(0, depth + 1)?;
                self.expect(")")?;
                Ok((inner.kind, height + 1))
            }
            "[" => {
                let (items, height) = self.expr_list("]", depth)?;
                if !(1..=MAX_ARRAY_LENGTH).contains(&items.len()) {
                    return Err(Diagnostic::new(
                        self.span_from(token.span.start),
                        format!("an array literal must contain 1 to {MAX_ARRAY_LENGTH} elements"),
                    ));
                }
                Ok((ExprKind::Array(items), height))
            }
            "-" | "!" | "*" | "&" => {
                let mutable = token.text == "&" && self.take("mut");
                let (arg, height) = self.expr(5, depth + 1)?;
                let arg = Box::new(arg);
                let kind = match token.text {
                    "-" => ExprKind::Unary(Unary::Neg, arg),
                    "!" => ExprKind::Unary(Unary::Not, arg),
                    "*" => ExprKind::Deref(arg),
                    _ => ExprKind::Borrow(mutable, arg),
                };
                Ok((kind, height + 1))
            }
            "true" | "false" => Ok((ExprKind::Bool(token.text == "true"), 1)),
            _ if token.kind == Kind::Integer => {
                let value = token.text.parse().map_err(|_| {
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

    fn expr_list(&mut self, end: &str, depth: usize) -> Result<(Vec<Expr>, usize)> {
        let mut height = 1;
        let items = self.list(end, |p| {
            let (arg, h) = p.expr(0, depth + 1)?;
            height = height.max(h + 1);
            Ok(arg)
        })?;
        Ok((items, height))
    }

    fn named_expr(&mut self, name: Token<'s>, depth: usize) -> Result<(ExprKind, usize)> {
        let wrap = if self.current().text == "." && self.tokens[self.pos + 1].text == "wrap" {
            self.pos += 2;
            Some(match name.text {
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
            return Ok((ExprKind::Var(name.text.to_owned()), 1));
        } else {
            None
        };

        self.expect("(")?;
        let (args, height) = self.expr_list(")", depth)?;
        let kind = if let Some(op) = wrap {
            let [a, b] = args.try_into().map_err(|_: Vec<Expr>| {
                Diagnostic::new(
                    self.span_from(name.span.start),
                    format!("`{}.wrap` requires exactly two arguments", name.text),
                )
            })?;
            ExprKind::Binary(op, Box::new(a), Box::new(b))
        } else {
            ExprKind::Call(name.text.to_owned(), args)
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

fn infix(text: &str) -> Option<(Binary, u8)> {
    use Binary::*;
    Some(match text {
        "==" => (Eq, 1),
        "!=" => (Ne, 1),
        "<" => (Lt, 2),
        "<=" => (Le, 2),
        ">" => (Gt, 2),
        ">=" => (Ge, 2),
        "+" => (Add, 3),
        "-" => (Sub, 3),
        "*" => (Mul, 4),
        "/" => (Div, 4),
        "%" => (Rem, 4),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn returned(input: &str) -> Expr {
        let source = format!("fn f() -> i32 {{ return {input} }}");
        let mut functions = parse(&source).unwrap();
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
    fn functions_comments_and_branches() {
        let source = "// valid UTF-8: π\r\nfn clamp(x: u32, ok: bool,) -> u32 {
            let _value2: u32 = add.wrap(x, 1,);
            if ok { return _value2 } else { return 0; }
        }
        fn main() -> i32 { let n = clamp(12, true,) return 0 }";
        let functions = parse(source).unwrap();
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
    fn array_and_reference_syntax() {
        let functions = parse(
            "fn f(x: &i32, y: &mut u32, a: &[bool; 1], b: &mut [i32; 65536]) -> i32 {
                var values: [i32; 3] = [*x, 2, 3,]
                values[0] = b[values.len - 1]
                return values[0]
            }",
        )
        .unwrap();
        let f = &functions[0];
        assert_eq!(f.params[0].1, Type::Ref(Scalar::I32, false));
        assert_eq!(f.params[1].1, Type::Ref(Scalar::U32, true));
        assert_eq!(f.params[2].1, Type::ArrayRef(Scalar::Bool, 1, false));
        assert_eq!(
            f.params[3].1,
            Type::ArrayRef(Scalar::I32, MAX_ARRAY_LENGTH, true)
        );
        let StmtKind::Var(_, Some(Type::Array(Scalar::I32, 3)), expr) = &f.body[0].kind else {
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
        let body = &functions[0].body;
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
        let StmtKind::While(_, body) = &f[0].body[1].kind else {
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
            "let x = a.size",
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
            format!("{}0", "&".repeat(10_000)),
            format!("{}0", "[".repeat(10_000)),
            format!("a{}", "[0]".repeat(10_000)),
            format!("a{}", ".len".repeat(10_000)),
        ] {
            let source = format!("fn f() -> i32 {{ return {expr} }}");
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
