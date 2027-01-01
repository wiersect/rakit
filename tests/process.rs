mod common;
#[path = "common/native.rs"]
mod native;

use rakitc::compile;

#[test]
fn literals_are_utf8_byte_slices_including_embedded_nuls() {
    native::expect_program(
        r#"fn show(bytes: &[u8]) -> i32 {
            io.println(bytes)
            return bytes.len
        }
        fn main() -> i32 {
            let text: &[u8] = "Aλ\0B"
            if "λ".len != 2 { return 1 }
            if "λ"[1] != 0xBB { return 2 }
            if text[3] != 0 { return 3 }
            if show(text) != 5 { return 4 }
            show("end")
            show(&"aλb"[1..3])
            io.println("")
            return io.write("ok")
        }"#,
        2,
        "Aλ\0B\nend\nλ\n\nok",
    );
}

#[cfg(unix)]
#[test]
fn argument_zero_empty_and_non_utf8_arguments_survive_calls_and_output() {
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    if !native::can_run_native() {
        return;
    }
    let source = r#"import std.env as args
        import std.io as out
        fn show(s: &[u8]) -> i32 { out.println(s) return s.len }
        fn main() -> i32 {
            let count: i32 = args.arg_count()
            if count != 4 { return 1 }
            let program: &[u8] = args.arg(0)
            show(program)
            if show(args.arg(1)) != 0 { return 2 }
            if args.arg(2).len != 3 { return 3 }
            if args.arg(2)[1] != 0xFF { return 4 }
            out.println(args.arg(2))
            out.write(&args.arg(2)[1..])
            if out.write_err("note: ") != 6 { return 5 }
            if out.write_err(args.arg(count - 1)) != 3 { return 6 }
            return io.write_err("")
        }"#;
    let dir = common::TempDir::new();
    fs::write(dir.0.join("main.rakit"), source).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .args(["main.rakit", "-o", "program"])
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    let output = Command::new(dir.0.join("program"))
        .arg0("tool name")
        .arg("")
        .arg(OsStr::from_bytes(b"a\xFFb"))
        .arg("λ!")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"tool name\n\na\xFFb\n\xFFb");
    assert_eq!(output.stderr, "note: λ!".as_bytes());
}

#[test]
fn invalid_argument_and_byte_indices_trap() {
    for expr in [
        "env.arg(-1).len",
        "env.arg(env.arg_count()).len",
        r#""ab"[2] as i32"#,
    ] {
        native::expect_exit(
            &format!("import std.env fn main() -> i32 {{ return {expr} }}"),
            103,
        );
    }
}

#[test]
fn immutable_sources_cannot_be_modified_copied_or_returned() {
    for value in [r#""abc""#, "env.arg(0)"] {
        for (body, reason) in [
            (format!("var s = {value}"), "use let"),
            (format!("let s = {value} s[0] = 1"), "shared slice"),
            (
                format!("let s = {value} let copy = s"),
                "references cannot be copied",
            ),
            (format!("let p = &mut {value}[0]"), "shared slice"),
            (format!("let s = &mut {value}[..]"), "shared slice"),
            (format!("io.read({value})"), "expected &mut [u8]"),
            (format!("let s: &mut [u8] = {value}"), "expected &mut [u8]"),
        ] {
            let src = format!("import std.env fn main() -> i32 {{ {body} return 0 }}");
            let error = compile(&src).unwrap_err();
            assert!(error.message.contains(reason), "{error}\n{src}");
        }
        let src = format!(
            "import std.env fn leak() -> &[u8] {{ return {value} }} fn main() -> i32 {{ return 0 }}"
        );
        assert!(compile(&src).unwrap_err().message.contains("cannot escape"));
    }
}

#[test]
fn process_calls_check_arity_and_argument_types() {
    for (call, reason) in [
        ("env.arg_count(1)", "wrong number of arguments"),
        ("env.arg()", "wrong number of arguments"),
        ("env.arg(1 as u32)", "expected i32, found u32"),
        ("env.arg(false)", "expected i32, found bool"),
        ("io.write_err()", "expects one byte slice"),
        ("io.write_err(123)", "expected a reference argument"),
        ("io.write_err(&words[..])", "expected &[u8]"),
        ("io.println(&words[..])", "expected &[u8]"),
    ] {
        let src = format!(
            "import std.env fn main() -> i32 {{ let words: [u16; 1] = [1] {call} return 0 }}"
        );
        let error = compile(&src).unwrap_err();
        assert!(error.message.contains(reason), "{error}\n{call}");
    }
}
