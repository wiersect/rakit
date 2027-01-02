use crate::diagnostic::{Diagnostic, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Name,
    Text,
    Byte(u8),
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

// The caller has matched the b' prefix. Keep the decoded byte alongside
// the original spelling so token and tree listings preserve escapes.
fn byte_literal(bytes: &[u8], start: usize) -> Result<(u8, usize), Diagnostic> {
    let error = |message| Diagnostic::new(Span::new(start, start + 2), message);
    let body = &bytes[start + 2..];
    let (value, width) = match body {
        [b'\\', b'x', ..] => {
            let digit = |i: usize| {
                body.get(i)
                    .and_then(|&b| char::from(b).to_digit(16))
                    .ok_or_else(|| error("expected two hexadecimal digits in byte literal"))
            };
            (((digit(2)? << 4) | digit(3)?) as u8, 4)
        }
        [b'\\', escape, ..] => {
            let value = match escape {
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                b'0' => 0,
                b'\\' | b'\'' | b'"' => *escape,
                _ => return Err(error("invalid escape in byte literal")),
            };
            (value, 2)
        }
        [b'\'', ..] => return Err(error("empty byte literal")),
        [] | [b'\\'] => return Err(error("unterminated byte literal")),
        [b @ b' '..=b'~', ..] => (*b, 1),
        _ => return Err(error("use printable ASCII or an escape in a byte literal")),
    };
    match body.get(width) {
        Some(b'\'') => Ok((value, start + 2 + width + 1)),
        None | Some(b'\n' | b'\r') => Err(error("unterminated byte literal")),
        _ => Err(error("a byte literal must contain exactly one byte")),
    }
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
            b'b' if bytes.get(i) == Some(&b'\'') => {
                let (value, end) = byte_literal(bytes, start)?;
                i = end;
                Kind::Byte(value)
            }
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
                    "import" | "pub" | "const" | "as" | "fn" | "struct" | "let" | "var" | "mut"
                    | "defer" | "return" | "if" | "else" | "while" | "for" | "in" | "break"
                    | "continue" | "true" | "false" | "bool" | "i8" | "u8" | "i16" | "u16"
                    | "i32" | "u32" | "i64" | "u64" => Kind::Keyword,
                    _ => Kind::Name,
                }
            }
            b'0'..=b'9' => {
                let hex = byte == b'0' && matches!(bytes.get(i), Some(b'x' | b'X'));
                if hex {
                    i += 1;
                    if !bytes.get(i).is_some_and(u8::is_ascii_hexdigit) {
                        return Err(Diagnostic::new(
                            Span::new(start, i),
                            "expected hexadecimal digits after the prefix",
                        ));
                    }
                    while i < bytes.len() && bytes[i].is_ascii_hexdigit() {
                        i += 1;
                    }
                } else {
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                if i < bytes.len() && (bytes[i].is_ascii_alphabetic() || bytes[i] == b'_') {
                    return Err(Diagnostic::new(
                        Span::new(start, i + 1),
                        "expected an integer without a suffix or separators",
                    ));
                }
                Kind::Integer
            }
            b'<' | b'>' | b'.' | b'&' | b'|' if bytes.get(i) == Some(&byte) => {
                i += 1;
                if matches!(byte, b'<' | b'>') && bytes.get(i) == Some(&b'=') {
                    i += 1;
                }
                Kind::Symbol
            }
            b'-' if bytes.get(i) == Some(&b'>') => {
                i += 1;
                Kind::Symbol
            }
            b'!' | b'=' | b'<' | b'>' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' => {
                if bytes.get(i) == Some(&b'=') {
                    i += 1;
                }
                Kind::Symbol
            }
            b'(' | b')' | b'{' | b'}' | b':' | b',' | b'.' | b';' | b'[' | b']' | b'~' => {
                Kind::Symbol
            }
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

/// List each token's half-open byte range, kind and original spelling.
/// This scans one source file without parsing it or following imports.
pub fn token_listing(source: &str) -> Result<String, Diagnostic> {
    use std::fmt::Write;
    let mut output = String::new();
    for token in lex(source)? {
        let label = match token.kind {
            Kind::Name => "name",
            Kind::Text => "text",
            Kind::Byte(_) => "byte",
            Kind::Integer => "integer",
            Kind::Keyword => "keyword",
            Kind::Symbol => "symbol",
            Kind::Eof => break,
        };
        writeln!(
            output,
            "{}..{} {label} {}",
            token.span.start, token.span.end, token.text
        )
        .expect("writing to a string cannot fail");
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defer_is_a_keyword_only_as_a_whole_name() {
        let tokens = lex("defer deferred _defer Defer \"defer\"").unwrap();
        assert_eq!(tokens[0].kind, Kind::Keyword);
        assert!(tokens[1..4].iter().all(|t| t.kind == Kind::Name));
        assert_eq!(tokens[4].kind, Kind::Text);
    }

    #[test]
    fn byte_literals_keep_punctuation_separate_from_ranges_and_comments() {
        let tokens = lex(r"b'.'..b'/'// trailing comment").unwrap();
        let kinds: Vec<_> = tokens.iter().map(|t| t.kind).collect();
        use Kind::*;
        assert_eq!(kinds, [Byte(b'.'), Symbol, Byte(b'/'), Eof]);
        assert_eq!(tokens[1].text, "..");
    }

    #[test]
    fn range_loop_keywords_do_not_split_names() {
        let tokens = lex("for index in before..inside").unwrap();
        let kinds: Vec<_> = tokens.iter().map(|t| t.kind).collect();
        use Kind::*;
        assert_eq!(kinds, [Keyword, Name, Keyword, Name, Symbol, Name, Eof]);
        assert_eq!(tokens[4].text, "..");
    }

    #[test]
    fn ranges_and_member_dots_are_distinct_tokens() {
        let source = "data[0x1..data.len] // ..\n[..]";
        let tokens = lex(source).unwrap();
        let spellings: Vec<_> = tokens.iter().map(|token| token.text).collect();
        assert_eq!(
            spellings,
            ["data", "[", "0x1", "..", "data", ".", "len", "]", "[", "..", "]", ""]
        );
        for token in tokens {
            assert_eq!(&source[token.span.start..token.span.end], token.text);
        }
    }

    #[test]
    fn compound_symbols_use_the_longest_valid_spelling() {
        let source = "x<<=2 >>= += -= *= /= %= &= |= ^= //= skip\n<< >> <= >= -> &&= ||= + =";
        let tokens = lex(source).unwrap();
        let spellings: Vec<_> = tokens.iter().map(|token| token.text).collect();
        assert_eq!(
            spellings,
            [
                "x", "<<=", "2", ">>=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>",
                "<=", ">=", "->", "&&", "=", "||", "=", "+", "=", ""
            ]
        );
        for token in &tokens[1..tokens.len() - 1] {
            assert_eq!(&source[token.span.start..token.span.end], token.text);
            if token.text != "2" {
                assert_eq!(token.kind, Kind::Symbol);
            }
        }
    }

    #[test]
    fn logical_operators_require_adjacent_symbols() {
        let source = "x&&y||z & &mut p | | q &&& |||";
        let tokens = lex(source).unwrap();
        let spellings: Vec<_> = tokens.iter().map(|token| token.text).collect();
        assert_eq!(
            spellings,
            [
                "x", "&&", "y", "||", "z", "&", "&", "mut", "p", "|", "|", "q", "&&", "&", "||",
                "|", ""
            ]
        );
        for token in tokens {
            assert_eq!(&source[token.span.start..token.span.end], token.text);
        }
    }
}
