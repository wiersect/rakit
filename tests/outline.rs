mod common;

use common::TempDir;
use rakitc::outline_file;
use std::fs;
use std::process::{Command, Output};

// Run outside the entry directory and keep the native toolchain off PATH.
fn outline(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .env("PATH", &dir.0)
        .args(["--emit", "outline", "src/lib.rakit"])
        .args(args)
        .output()
        .unwrap()
}

fn library() -> TempDir {
    let dir = TempDir::new();
    fs::create_dir(dir.0.join("src")).unwrap();
    dir
}

#[test]
fn library_outline_lists_only_entry_declarations_in_byte_order() {
    let dir = library();
    fs::write(
        dir.0.join("src/wire.rakit"),
        "import std.ascii\npub struct Header { code: i32 }\npub const TAG: u8 = ascii.LF",
    )
    .unwrap();
    let entry = dir.0.join("src/lib.rakit");
    let source = concat!(
        "import wire as net\n",
        "// 🦀 fn ignored\n",
        "pub fn read(x: &net.Header) -> i32 { return x.code }\n",
        "const LIMIT: i32 = 42\n",
        "pub packed struct Field { tag: u8, id: i32 }\n",
        "fn log() -> i32 { io.println(\"é struct Ghost\") return 0 }\n",
        "struct Plain { value: i32 }\n",
        "pub const READY: bool = true\n",
    );
    fs::write(&entry, source).unwrap();
    let expected = concat!(
        "45..49 pub fn read\n",
        "97..102 const LIMIT\n",
        "131..136 pub packed struct Field\n",
        "161..164 fn log\n",
        "224..229 struct Plain\n",
        "255..260 pub const READY\n",
    );
    assert_eq!(outline_file(&entry).unwrap(), expected);
    let out = outline(&dir, &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, expected.as_bytes());
    assert!(out.stderr.is_empty());
    assert!(!entry.with_extension("").exists());
}

#[test]
fn empty_libraries_and_imports_alone_produce_no_entries() {
    let dir = library();
    let entry = dir.0.join("src/lib.rakit");
    for source in ["", "// pub fn ignored", "import std.bytes\nimport std.math"] {
        fs::write(&entry, source).unwrap();
        assert_eq!(outline_file(&entry).unwrap(), "");
        let out = outline(&dir, &[]);
        assert!(out.status.success(), "{out:?}");
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
    }
}

#[test]
fn outline_parses_bodies_without_type_checking_and_preserves_output_on_failure() {
    let dir = library();
    let entry = dir.0.join("src/lib.rakit");
    let output = dir.0.join("index.txt");
    let args = ["-o", "index.txt"];
    fs::write(&entry, "fn main() -> i32 { return false }").unwrap();
    let out = outline(&dir, &args);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
    assert_eq!(fs::read_to_string(&output).unwrap(), "3..7 fn main\n");

    fs::write(
        dir.0.join("src/broken.rakit"),
        "fn helper() -> i32 {\nreturn +\n}",
    )
    .unwrap();
    for (source, reason) in [
        ("import missing", "cannot import 'missing'"),
        ("import broken", "broken.rakit:2:"),
        (
            "const N: i32 = 5\nfn f() -> i32 { return N + }",
            "lib.rakit:2:",
        ),
    ] {
        fs::write(&entry, source).unwrap();
        let error = outline_file(&entry).unwrap_err();
        assert!(error.contains(reason), "{error}");
        let failed = outline(&dir, &args);
        assert!(!failed.status.success());
        assert!(failed.stdout.is_empty());
        let error = String::from_utf8(failed.stderr).unwrap();
        assert!(error.contains(reason), "{error}");
        assert_eq!(fs::read_to_string(&output).unwrap(), "3..7 fn main\n");
    }
}
