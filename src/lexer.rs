use crate::diagnostic::{Diagnostic, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Name,
    Text,
    Integer,
    Keyword,
    Symbol,
    Eof,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Token<'s> {
    pub kind: Kind,
    pub text: &'s str,
    pub span: Span,
}

pub(super) fn lex(source: &str) -> Result<Vec<Token<'_>>, Diagnostic> {
    let mut tokens = Vec::new();
    let bytes = source.as_bytes();
    let mut i = 0;
    while let Some(&byte) = bytes.get(i) {
        let start = i;
        i += 1;
        let kind = match byte {
            b if b.is_ascii_whitespace() => continue,
            b'"' => {
                let mut terminated = false;
                while i < bytes.len() {
                    match bytes[i] {
                        b'"' => {
                            i += 1;
                            terminated = true;
                            break;
                        }
                        b'\n' | b'\r' => break,
                        b'\\' => {
                            if !matches!(
                                bytes.get(i + 1),
                                Some(b'\\' | b'"' | b'n' | b't' | b'r' | b'0')
                            ) {
                                return Err(Diagnostic::new(
                                    Span::new(i, i + 1),
                                    "invalid escape in text literal",
                                ));
                            }
                            i += 2;
                        }
                        _ => i += 1,
                    }
                }
                if !terminated {
                    return Err(Diagnostic::new(
                        Span::new(start, i),
                        "unterminated text literal",
                    ));
                }
                Kind::Text
            }
            b'/' if bytes.get(i) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                match &source[start..i] {
                    "fn" | "let" | "var" | "mut" | "return" | "if" | "else" | "while" | "break"
                    | "continue" | "true" | "false" | "i32" | "u32" | "bool" => Kind::Keyword,
                    _ => Kind::Name,
                }
            }
            b'0'..=b'9' => {
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
                    return Err(Diagnostic::new(
                        Span::new(start, i + 1),
                        "expected a decimal integer without a suffix or separators",
                    ));
                }
                Kind::Integer
            }
            b'-' if bytes.get(i) == Some(&b'>') => {
                i += 1;
                Kind::Symbol
            }
            b'!' | b'=' | b'<' | b'>' => {
                if bytes.get(i) == Some(&b'=') {
                    i += 1;
                }
                Kind::Symbol
            }
            b'+' | b'-' | b'*' | b'/' | b'%' | b'(' | b')' | b'{' | b'}' | b':' | b',' | b'.'
            | b';' | b'[' | b']' | b'&' => Kind::Symbol,
            _ => {
                // Mark the entire character so diagnostics always use UTF-8 boundaries.
                let ch = source[start..].chars().next().unwrap();
                return Err(Diagnostic::new(
                    Span::new(start, start + ch.len_utf8()),
                    format!("unexpected character {ch:?}"),
                ));
            }
        };
        tokens.push(Token {
            kind,
            text: &source[start..i],
            span: Span::new(start, i),
        });
    }
    tokens.push(Token {
        kind: Kind::Eof,
        text: "",
        span: Span::new(i, i),
    });
    Ok(tokens)
}
