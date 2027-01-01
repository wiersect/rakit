// Compare the native Rakit scanner to the same Rust lexer that feeds the parser.
mod common;
#[path = "common/native.rs"]
pub mod native;

use common::TempDir;
use rakitc::token_listing;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

struct Scanner {
    dir: TempDir,
}

impl Scanner {
    fn build() -> Self {
        let dir = TempDir::new();
        let result = Command::new(env!("CARGO_BIN_EXE_rakitc"))
            .args(["examples/lexer/main.rakit", "-o"])
            .arg(dir.0.join("tokens"))
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        Self { dir }
    }

    fn run(&self, input: &[u8]) -> Output {
        let dir = &self.dir.0;
        let path = dir.join("input");
        fs::write(&path, input).unwrap();
        Command::new(dir.join("tokens"))
            .stdin(fs::File::open(path).unwrap())
            .output()
            .unwrap()
    }

    fn compare(&self, name: &str, source: &str) {
        let expected = token_listing(source).unwrap_or_else(|error| panic!("{name}: {error}"));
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

fn compare_tree(scanner: &Scanner, root: &Path) {
    for entry in fs::read_dir(root).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            compare_tree(scanner, &path);
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rakit") {
            scanner.compare(&path.to_string_lossy(), &fs::read_to_string(&path).unwrap());
        }
    }
}

#[test]
fn scan_all_examples_including_the_scanner_and_standard_modules() {
    if !native::can_run_native() {
        return;
    }
    let scanner = Scanner::build();
    compare_tree(&scanner, Path::new("examples"));
    compare_tree(&scanner, Path::new("std"));
}

#[test]
fn match_each_token_kind_and_lexical_error_offset() {
    if !native::can_run_native() {
        return;
    }
    let scanner = Scanner::build();
    for src in [
        "",
        "import pub const as fn struct let var mut defer return if else while break continue",
        "true false bool i8 u8 i16 u16 i32 u32 i64 u64 defer2 packed _i8 IF _ a_42",
        "0X09abcDEF 0x1..0X02 -42 00 18446744073709551616000000",
        "< > = ! + - * / % ( ) { } : , . ; [ ] & | ^ ~ << >> .. -> != == <= >=",
        ". ... ->> =!= <<== ...== // comment\r\n \x0c\t/ // no final newline",
        r#""" "a//b" "escaped \" \\ \n \t \r \0" "水🌊" true"#,
        "\"\0\u{80}\u{7ff}\u{800}\u{d7ff}\u{e000}\u{10000}\u{10ffff}\" + x",
    ] {
        scanner.compare(src, src);
    }
    for src in [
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
    let scanner = Scanner::build();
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
