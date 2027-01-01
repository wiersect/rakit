mod common;

use common::TempDir;
use std::fs;
use std::process::{Command, Output};

const SOURCE: &str = include_str!("../examples/main.rakit");

// Removing PATH ensures that --check and text generation stay independent
// of the external assembler and linker, even on a full development machine.
fn invoke(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .args(args)
        .current_dir(&dir.0)
        .env("PATH", &dir.0)
        .output()
        .unwrap()
}

#[test]
fn text_modes_do_not_call_the_toolchain() {
    let dir = TempDir::new();
    fs::write(dir.0.join("main.rakit"), SOURCE).unwrap();
    let checked = invoke(&dir, &["--check", "main.rakit"]);
    assert!(checked.status.success());
    assert!(checked.stdout.is_empty());
    assert!(!dir.0.join("main").exists());
    let ir = invoke(&dir, &["--emit", "ir", "main.rakit"]);
    assert!(ir.status.success());
    assert!(String::from_utf8(ir.stdout).unwrap().contains("i32 = Add"));
    let asm = invoke(&dir, &["--emit", "asm", "main.rakit", "-o", "my file.asm"]);
    assert!(asm.status.success());
    assert!(fs::read_to_string(dir.0.join("my file.asm"))
        .unwrap()
        .contains("global _start"));
}

#[test]
fn errors_leave_previous_outputs_intact() {
    let dir = TempDir::new();
    let input = dir.0.join("main.rakit");
    let output = dir.0.join("main");
    fs::write(&output, "previous build").unwrap();
    for (source, reason) in [
        (
            "fn main() -> i32 { return false }",
            "expected i32, found bool",
        ),
        (SOURCE, "cannot run 'nasm'"),
    ] {
        fs::write(&input, source).unwrap();
        let result = invoke(&dir, &["main.rakit", "-o", "main"]);
        assert!(!result.status.success());
        assert!(String::from_utf8(result.stderr).unwrap().contains(reason));
        assert_eq!(fs::read_to_string(&output).unwrap(), "previous build");
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2);
    }
}

#[test]
fn source_files_are_never_replaced_by_their_own_output() {
    let dir = TempDir::new();
    fs::write(dir.0.join("input.rakit"), SOURCE).unwrap();
    let result = invoke(
        &dir,
        &["input.rakit", "--emit", "ir", "-o", "./input.rakit"],
    );
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("refusing to overwrite"));
    assert_eq!(
        fs::read_to_string(dir.0.join("input.rakit")).unwrap(),
        SOURCE
    );
}

#[test]
fn invalid_arguments_are_diagnosed() {
    let dir = TempDir::new();
    for argv in [
        &[][..],
        &["main.txt"],
        &["--bad"],
        &["--emit", "wat", "main.rakit"],
        &["--check", "--emit", "asm", "main.rakit"],
        &["--check", "main.rakit", "-o", "out"],
        &["main.rakit", "other.rakit"],
    ] {
        let result = invoke(&dir, argv);
        assert!(!result.status.success());
        assert!(String::from_utf8(result.stderr)
            .unwrap()
            .starts_with("error:"));
    }
}

#[test]
fn automatic_output_does_not_overwrite_another_source() {
    let dir = TempDir::new();
    fs::write(dir.0.join("input.rakit"), SOURCE).unwrap();
    fs::write(dir.0.join("input.rakit.rakit"), SOURCE).unwrap();
    let result = invoke(&dir, &["input.rakit.rakit"]);
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("refusing to overwrite"));
    assert_eq!(
        fs::read_to_string(dir.0.join("input.rakit")).unwrap(),
        SOURCE
    );
}

#[test]
fn a_default_binary_path_preserves_unrelated_text_files() {
    let dir = TempDir::new();
    fs::write(dir.0.join("notes.txt"), "keep me").unwrap();
    fs::write(dir.0.join("notes.txt.rakit"), SOURCE).unwrap();
    let result = invoke(&dir, &["notes.txt.rakit"]);
    assert!(!result.status.success());
    assert!(String::from_utf8(result.stderr)
        .unwrap()
        .contains("default output exists"));
    assert_eq!(
        fs::read_to_string(dir.0.join("notes.txt")).unwrap(),
        "keep me"
    );
}

#[test]
fn layout_is_reported_in_bytes_without_the_native_toolchain() {
    let dir = TempDir::new();
    fs::write(
        dir.0.join("layout.rakit"),
        include_str!("../examples/layout.rakit"),
    )
    .unwrap();
    let report = invoke(&dir, &["--emit", "layout", "layout.rakit"]);
    assert!(report.status.success());
    assert_eq!(String::from_utf8(report.stdout).unwrap(),
        "Header (size 12, align 4)\n  +0  flags: u8\n  +4  sequence: u32\n  +8  length: u16\nPackedHeader (size 7, align 1)\n  +0  flags: u8\n  +1  sequence: u32\n  +5  length: u16\n");
    assert!(!dir.0.join("layout").exists());
}

#[test]
fn tokens_preserve_source_spelling_and_byte_offsets_without_resolving_imports() {
    let dir = TempDir::new();
    let src = dir.0.join("part.rakit");
    fs::write(&src, "import missing // ignored\n\"é\\n\"..0Xf; let").unwrap();
    let expected = concat!(
        "0..6 keyword import\n",
        "7..14 name missing\n",
        "26..32 text \"é\\n\"\n",
        "32..34 symbol ..\n",
        "34..37 integer 0Xf\n",
        "37..38 symbol ;\n",
        "39..42 keyword let\n",
    );
    let out = invoke(&dir, &["--emit", "tokens", "part.rakit"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, expected.as_bytes());
    assert!(out.stderr.is_empty());

    let args = &["--emit", "tokens", "part.rakit", "-o", "tokens.txt"];
    let out = invoke(&dir, args);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty());
    fs::write(src, "let n = 0x").unwrap();
    let err = invoke(&dir, args);
    assert!(!err.status.success());
    assert!(err.stdout.is_empty());
    assert!(String::from_utf8(err.stderr)
        .unwrap()
        .contains("part.rakit:1:9: error: expected hexadecimal digits"));
    assert_eq!(
        fs::read_to_string(dir.0.join("tokens.txt")).unwrap(),
        expected
    );
}
