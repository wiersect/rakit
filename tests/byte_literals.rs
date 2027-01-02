mod common;
#[path = "common/native.rs"]
mod native;

use common::TempDir;
use native::{expect_exit, expect_program};
use rakitc::{ast_file, compile, token_listing};
use std::fmt::Write;
use std::fs;

#[test]
fn listings_preserve_the_prefix_escapes_and_hex_case() {
    assert_eq!(
        token_listing(r#"b b'A' b'\x4a' "b'Z'" // b''"#).unwrap(),
        "0..1 name b\n2..6 byte b'A'\n7..14 byte b'\\x4a'\n15..21 text \"b'Z'\"\n"
    );
    let dir = TempDir::new();
    let file = dir.0.join("lib.rakit");
    fs::write(
        &file,
        r#"const TAB: u8 = b'\t'
           fn read() -> i32 { return (b'\xAf') as i32 }"#,
    )
    .unwrap();
    assert_eq!(
        ast_file(file).unwrap(),
        r#"const TAB: u8
  byte b'\t'
fn read() -> i32
  return
    cast i32
      byte b'\xAf'
"#
    );
}

#[test]
fn malformed_bytes_report_the_prefix_with_a_valid_utf8_span() {
    let prefix = "// π\nlet b = ";
    for literal in [
        "b'",
        "b''",
        "b'''",
        "b'a",
        "b'ab'",
        "b'\\",
        "b'\\'",
        "b'\\n",
        "b'\n'",
        "b'\r'",
        "b'\t'",
        "b'\0'",
        "b'\x1f'",
        "b'\x7f'",
        "b'é'",
        "b'🦀'",
        r"b'\a'",
        r"b'\01'",
        r"b'\XAf'",
        r"b'\x'",
        r"b'\x1'",
        r"b'\x001'",
        r"b'\xG1'",
        r"b'\x0G'",
        r"b'\xπ'",
        r"b'\u0041'",
    ] {
        let source = format!("{prefix}{literal}");
        let error = token_listing(&source).unwrap_err();
        assert!(error.message.contains("byte literal"), "{error}");
        assert_eq!(error.span.start, prefix.len(), "{literal:?}");
        assert!(error.span.end > error.span.start);
        assert!(source.get(error.span.start..error.span.end).is_some());
    }
    for source in ["'a'", "B'a'", "b 'a'", "ab'a'", r#""\x41""#, r#""\'""#] {
        assert!(token_listing(source).is_err(), "accepted {source:?}");
    }
}

#[test]
fn printable_ascii_and_all_hex_bytes_decode_to_their_numeric_values() {
    let mut literals = String::new();
    let mut expected = String::new();
    for byte in b' '..=b'~' {
        if byte != b'\'' && byte != b'\\' {
            write!(literals, "b'{}', ", char::from(byte)).unwrap();
            writeln!(expected, "{byte}").unwrap();
        }
    }
    for byte in 0..=u8::MAX {
        write!(literals, "b'\\x{byte:02X}', ").unwrap();
        writeln!(expected, "{byte}").unwrap();
    }
    let program = format!(
        "fn main() -> i32 {{
            let data = [{literals}]
            for i in 0..data.len {{ io.println(data[i]) }}
            return 0
        }}"
    );
    compile(&program).unwrap();
    expect_program(&program, 0, &expected);
}

#[test]
fn escaped_bytes_form_a_slice_without_text_decoding() {
    expect_program(
        r#"fn main() -> i32 {
            let data = [b'\\', b'\'', b'\"', b'\n', b'\r', b'\t', b'\0', b'\xc3', b'\xA9']
            io.write(&data[..])
            io.println(b'A')
            return 0
        }"#,
        0,
        "\\'\"\n\r\t\0é65\n",
    );
}

#[test]
fn byte_type_propagates_through_constants_expressions_ranges_and_arrays() {
    let program = r#"
        const NUL: u8 = add.wrap(b'\xff', 1)
        const WIDTH: i32 = (b'9' - b'0' + 1) as i32
        const CHECK: bool = 10 == b'\n' && b' ' == 32
        fn echo(b: u8) -> u8 { return b }
        fn main() -> i32 {
            let value = 1 + b'A'
            if echo(value) != b'B' || !CHECK || NUL != 0 { return 1 }
            let data = [65, b'B', 67]
            io.write(&data[..])
            let pad = [b'.'; 2]
            io.write(&pad[..])
            for digit in b'0'..58 {
                io.println(echo(digit) - b'0')
            }
            return WIDTH
        }"#;
    let ir = compile(program).unwrap().ir();
    assert!(ir.contains(": u8 = const 65"));
    assert!(ir.contains(": i32 = const 10"));
    expect_program(program, 10, "ABC..0\n1\n2\n3\n4\n5\n6\n7\n8\n9\n");
}

#[test]
fn a_byte_cannot_change_type_implicitly_or_supply_a_decimal_length() {
    for ty in ["i8", "i16", "i32", "i64", "u16", "u32", "u64", "bool"] {
        for program in [
            format!("const N: {ty} = b'A' fn main() -> i32 {{ return 0 }}"),
            format!("fn main() -> i32 {{ let n: {ty} = b'A' return 0 }}"),
        ] {
            let error = compile(&program).unwrap_err();
            assert!(
                error.message.contains(&format!("expected {ty}, found u8")),
                "{error}"
            );
        }
    }
    for body in [
        "return b'0'",
        "let n = -b'0' return 0",
        r"let bytes: [u8; b'\x01'] = [1] return 0",
        r"let bytes = [0; b'\x01'] return 0",
        r"let bytes = [7] return bytes[b'\0']",
        r"let bytes: [u8; 3] = [0; 3] io.write(&bytes[b'\0'..]) return 0",
        "let n = b'0' + 256 return 0",
        "let n = b'0' + (1 as i32) return 0",
        "io.write(b'A') return 0",
    ] {
        let program = format!("fn main() -> i32 {{ {body} }}");
        assert!(compile(&program).is_err(), "accepted {body}");
    }
}

#[test]
fn arithmetic_and_casts_keep_the_usual_compile_time_and_runtime_checks() {
    for (expr, ty, diagnostic, status) in [
        (r"b'\xff' + 1", "u8", "overflow", 101),
        (r"b'\x80' as i8", "i8", "does not fit", 106),
    ] {
        let invalid = format!("const N: {ty} = {expr} fn main() -> i32 {{ return 0 }}");
        let error = compile(&invalid).unwrap_err();
        assert!(error.message.contains(diagnostic), "{error}");
        expect_exit(
            &format!("fn main() -> i32 {{ io.println({expr}) return 0 }}"),
            status,
        );
    }
}
