// Compare the native Rakit tools to the Rust lexer and parser.
mod common;
#[path = "common/native.rs"]
pub mod native;

use common::TempDir;
use rakitc::{ast_file, dependencies_file, outline_file, symbols_file, token_listing};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

struct Example {
    dir: TempDir,
}

impl Example {
    fn build(entry: &str) -> Self {
        let dir = TempDir::new();
        let result = Command::new(env!("CARGO_BIN_EXE_rakitc"))
            .arg(entry)
            .arg("-o")
            .arg(dir.0.join("program"))
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        Self { dir }
    }

    fn run(&self, input: &[u8]) -> Output {
        let dir = &self.dir.0;
        let path = dir.join("input");
        fs::write(&path, input).unwrap();
        Command::new(dir.join("program"))
            .stdin(fs::File::open(path).unwrap())
            .output()
            .unwrap()
    }

    fn compare(&self, name: &str, source: &str) {
        let expected = token_listing(source).unwrap_or_else(|error| panic!("{name}: {error}"));
        self.expect(name, source, &expected);
    }

    fn expect(&self, name: &str, source: &str, expected: &str) {
        let result = self.run(source.as_bytes());
        assert!(result.status.success(), "{name}: {result:?}");
        assert!(result.stderr.is_empty(), "{name}: {:?}", result.stderr);
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            expected,
            "{name}"
        );
    }

    fn reject(&self, input: &[u8], status: i32, message: &str) {
        let result = self.run(input);
        assert_eq!(result.status.code(), Some(status), "{message}");
        assert!(result.stdout.is_empty(), "Partial listing for {message}");
        assert_eq!(String::from_utf8(result.stderr).unwrap(), message);
    }
}

fn compare_tree(
    scanner: &Example,
    outline: &Example,
    ast: &Example,
    deps: &Example,
    symbols: &Example,
    root: &Path,
) {
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            compare_tree(scanner, outline, ast, deps, symbols, &path);
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rakit") {
            let source = fs::read_to_string(&path).unwrap();
            let name = path.to_string_lossy();
            scanner.compare(&name, &source);
            outline.expect(&name, &source, &outline_file(&path).unwrap());
            ast.expect(&name, &source, &ast_file(&path).unwrap());
            for (tool, expected) in [
                (deps, dependencies_file(&path).unwrap()),
                (symbols, symbols_file(&path).unwrap()),
            ] {
                let result = Command::new(tool.dir.0.join("program"))
                    .arg(&path)
                    .output()
                    .unwrap();
                assert!(
                    result.status.success() && result.stderr.is_empty(),
                    "{name}: {result:?}"
                );
                assert_eq!(result.stdout, expected.as_bytes(), "{name}");
            }
        }
    }
}

#[test]
fn scan_and_parse_all_examples_including_the_tools_and_standard_modules() {
    if !native::can_run_native() {
        return;
    }
    let scanner = Example::build("examples/lexer/main.rakit");
    let outline = Example::build("examples/lexer/outline.rakit");
    let ast = Example::build("examples/lexer/ast.rakit");
    let deps = Example::build("examples/lexer/deps.rakit");
    let symbols = Example::build("examples/lexer/symbols.rakit");
    compare_tree(
        &scanner,
        &outline,
        &ast,
        &deps,
        &symbols,
        Path::new("examples"),
    );
    compare_tree(&scanner, &outline, &ast, &deps, &symbols, Path::new("std"));
}

#[test]
fn match_each_token_kind_and_lexical_error_offset() {
    if !native::can_run_native() {
        return;
    }
    let scanner = Example::build("examples/lexer/main.rakit");
    for src in [
        "",
        "import pub const as fn struct let var mut defer return if else while for in break continue",
        "true false bool i8 u8 i16 u16 i32 u32 i64 u64 defer2 packed _i8 IF _ a_42",
        r#"b'A' b' ' b'\n' b'\\' b'\'' b'\"' b'\xAf' b'\0' b'.'..b'/'// b''"#,
        "0X09abcDEF 0x1..0X02 -42 00 18446744073709551616000000",
        "< > = ! + - * / % ( ) { } : , . ; [ ] & | ^ ~ << >> .. -> != == <= >= && || &&& |||",
        "+= -= *= /= %= &= |= ^= <<= >>= &&= ||= <<== /= // +=\n >> = << <",
        ". ... ->> =!= <<== ...== // comment\r\n \x0c\t/ // no final newline",
        r#""" "a//b" "escaped \" \\ \n \t \r \0" "水🌊" true"#,
        "\"\0\u{80}\u{7ff}\u{800}\u{d7ff}\u{e000}\u{10000}\u{10ffff}\" + x",
    ] {
        scanner.compare(src, src);
    }
    for src in [
        "x b''",
        "b'Ω'",
        "b'ab'",
        r"b'\x0'",
        r"b'\xGG'",
        "x b'\\",
        "b'\t'",
        "b 'a'",
        "0x",
        "x=0Xg",
        "0x1Z",
        "let x = 3u8",
        "1_0",
        "0x_1",
        "a @",
        "π",
        "\"α\" #",
        "\"unclosed",
        "a \"line\nbreak\"",
        "x \"\r\"",
        "\"ab\\z\"",
        "x \"a\\",
        "\x0b",
        "\0",
    ] {
        let offset = token_listing(src).unwrap_err().span.start;
        scanner.reject(
            src.as_bytes(),
            1,
            &format!("Invalid token at byte {offset}\n"),
        );
    }
}

#[test]
fn bound_the_token_table_and_validate_utf8_before_printing() {
    if !native::can_run_native() {
        return;
    }
    let scanner = Example::build("examples/lexer/main.rakit");
    scanner.compare("full input", &"a".repeat(65536));
    scanner.compare(
        "full table with a trailing comment",
        &("+".repeat(8192) + "// ok"),
    );
    scanner.reject(&[b' '; 65537], 2, "Input exceeds 65536 bytes\n");
    scanner.reject(&[b'+'; 8193], 2, "Input exceeds 8192 tokens\n");
    for bad in [
        &b"//\x80"[..],
        b"\"\xc0\xaf\"",
        b"//\xe0\x9f\xbf",
        b"//\xed\xa0\x80",
        b"//\xf0\x8f\xbf\xbf",
        b"//\xf4\x90\x80\x80",
        b"//\xf5\x80\x80\x80",
        b"x //\xc2",
        b"//\xe2\x82",
        b"//\xf0\x9f\x8c",
        b"//\xe2\x82x",
    ] {
        scanner.reject(bad, 1, "Invalid UTF-8 source\n");
    }
}

#[test]
fn parse_standalone_modules_and_reject_malformed_bodies_before_printing() {
    if !native::can_run_native() {
        return;
    }
    let parser = Example::build("examples/lexer/outline.rakit");
    parser.expect("empty", "", "");
    parser.expect(
        "unresolved import",
        "import missing as m\nfn f(x: &m.T) -> i32 { return x.n }",
        "23..24 fn f\n",
    );
    let path = parser.dir.0.join("module.rakit");
    let source = r#"
        // λ fn hidden
        pub packed struct Item { n: u8, }
        const N: i32 = 1 + 2 * 3
        pub fn packed(input: &mut [Item], p: &mut i32,) -> i32 {
            let xs = [Item { n: 3, }; 2]
            let y = &xs[..]
            *p = -4
            if input.len > 0 && (y[0].n as i32 & 1 == N || *p < 0) {
                input[0].n = y[0].n
            } else if !true {
                defer io.println("struct Ghost { }")
            } else { return 0 }
            return N
        }
    "#;
    fs::write(&path, source).unwrap();
    parser.expect("mixed declarations", source, &outline_file(&path).unwrap());
    let ast = Example::build("examples/lexer/ast.rakit");
    ast.expect("mixed declarations", source, &ast_file(&path).unwrap());

    for (src, offset) in [
        ("pub const A: bool = true\nfn f() -> i32 { let x = }", 49),
        ("fn f() -> i32 { return 0", 24),
        ("fn f() -> i32 { if x && {} }", 24),
        ("fn f(a: &[u8; 65537]) -> i32 {}", 14),
        ("fn f() -> i32 { defer x = 1 }", 24),
        ("fn f() -> i32 { let a = [1; 0] }", 28),
        ("fn f() -> i32 { let a = [1; b'2'] }", 28),
        ("// λ\nfn f() -> i32 { return ) }", 29),
        ("import foo as\n", 14),
        ("pub packed struct A {}", 21),
        ("fn f() -> i32 { let p = [0,1,] return p[0..3..2] }", 44),
        ("const A: i32 = 0 import foo", 17),
        ("fn f() -> i32 { var x = 0 if false {} else if {} }", 46),
    ] {
        fs::write(&path, src).unwrap();
        assert!(outline_file(&path).is_err(), "{src}");
        ast.reject(
            src.as_bytes(),
            1,
            &format!("Syntax error at byte {offset}\n"),
        );
        parser.reject(
            src.as_bytes(),
            1,
            &format!("Syntax error at byte {offset}\n"),
        );
    }
    parser.reject(b"const A: i32 = 0x", 1, "Invalid token at byte 15\n");
    parser.reject(b"//\xff", 1, "Invalid UTF-8 source\n");
    parser.reject(&[b'+'; 8193], 2, "Input exceeds 8192 tokens\n");
}

#[test]
fn enforce_both_expression_and_control_flow_depth_limits() {
    if !native::can_run_native() {
        return;
    }
    let parser = Example::build("examples/lexer/outline.rakit");
    let path = parser.dir.0.join("deep.rakit");
    let ast = Example::build("examples/lexer/ast.rakit");
    for n in [64, 65] {
        for body in [
            format!("return {}true", "!".repeat(n - 1)),
            format!("return {}true", "true && ".repeat(n - 1)),
            format!("{}{{ return true }}", "if false {} else ".repeat(n)),
            format!("{}return true{}", "{".repeat(n), "}".repeat(n)),
            format!(
                "{}return true{}",
                "for i in 0..1 {".repeat(n),
                "}".repeat(n)
            ),
        ] {
            let src = format!("fn f() -> bool {{ {body} }}");
            fs::write(&path, &src).unwrap();
            if n == 64 {
                parser.expect("at limit", &src, &outline_file(&path).unwrap());
                ast.expect("at limit", &src, &ast_file(&path).unwrap());
            } else {
                assert!(outline_file(&path).is_err());
                let output = parser.run(src.as_bytes());
                assert_eq!(output.status.code(), Some(1), "{body}");
                assert!(output.stdout.is_empty());
                assert!(output
                    .stderr
                    .starts_with(b"Nesting limit exceeded at byte "));
            }
        }
    }
}

#[test]
fn retained_tree_matches_grouping_updates_slices_and_raw_spellings() {
    if !native::can_run_native() {
        return;
    }
    let ast = Example::build("examples/lexer/ast.rakit");
    let path = ast.dir.0.join("module.rakit");
    for src in [
        "",
        "import std.math",
        r"const A: u8 = b'\x4a' fn bytes() -> u8 { let b = [b'\'', b'\\', b'\0'] return b[0] }",
        "fn loops(xs: &[u8]) -> i32 {
            var sum = 0
            for i in 1 + 1..xs.len - 1 {
                if xs[i] == 0 { continue }
                sum += xs[i] as i32
            }
            return sum
        }",
        "fn f(x: &mut [u32; 002]) -> u32 {
            var a = [(1); 002]
            let p = &mut a[0]
            *p += x[1] << 2
            x[0] -= 1 x[0] *= 2 x[0] /= 2 x[0] %= 3 x[0] &= 4
            x[0] |= 0Xff x[0] ^= 5 x[0] <<= 6 x[0] >>= 7
            return add.wrap((*p + 3) * 4, x[0])
        }",
        r#"import std.io as out
           pub fn f (xs : & mut [u8],) -> bool {
               defer out.println("α\n\"")
               accept(&xs[..], &xs[1..], &xs[..2], &xs[1..2])
               while true { if done {break} else if flag { continue } else {} }
               { xs[0] = (1 + 2 * 3) as u8 }
               return ok || !done && (a < b) == false
           }"#,
        "pub packed struct Record { flag: u8, n: i32 }
         const SIZE: i32 = size_of(Record)
         fn value() -> i32 {
             let x = Record { n: -2, flag: 0x7F }
             return x.n + offset_of(Record, n)
         }",
    ] {
        fs::write(&path, src).unwrap();
        ast.expect("tree", src, &ast_file(&path).unwrap());
    }
    // The last token itself can anchor a leaf. It must not collide with
    // the extra module slot. Wide sibling lists should not need recursion.
    let full = format!(
        "fn f() -> i32 {{ {} }} const N: i32 = 7",
        "break ".repeat(8178)
    );
    assert_eq!(token_listing(&full).unwrap().lines().count(), 8192);
    fs::write(&path, &full).unwrap();
    ast.expect("full table", &full, &ast_file(&path).unwrap());
    ast.reject(
        format!("{full};").as_bytes(),
        2,
        "Input exceeds 8192 tokens\n",
    );
}
