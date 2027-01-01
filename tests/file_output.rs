mod common;
#[path = "common/native.rs"]
pub mod native;

use common::TempDir;
use rakitc::compile;
use std::fs;
use std::process::Command;

// Keep both compilation and program output inside a fresh directory.
fn run(dir: &TempDir, body: &str) {
    let source = format!("import std.fs fn main() -> i32 {{ {body} }}");
    fs::write(dir.0.join("main.rakit"), &source).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .args(["main.rakit", "-o", "program"])
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}\n{source}");
    let output = Command::new(dir.0.join("program"))
        .current_dir(&dir.0)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}\n{source}");
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn exclusive_create_and_append_preserve_contents_and_restrict_permissions() {
    use std::os::unix::fs::PermissionsExt;
    if !native::can_run_native() {
        return;
    }
    let dir = TempDir::new();
    fs::write(dir.0.join("keep"), b"original").unwrap();
    run(
        &dir,
        r#"if fs.create("keep") != -17 { return 1 }
           let first = fs.create("log")
           if first < 0 { return 2 }
           {
               defer fs.close(first)
               if fs.write(first, "a\0b") != 3 { return 3 }
               defer fs.write_all(first, "!")
           }
           if fs.write(first, "closed") != -9 { return 4 }
           let more = fs.append("log")
           if more < 0 { return 5 }
           defer fs.close(more)
           if fs.write_all(more, "λ") != 2 { return 6 }
           let new = fs.append("fresh")
           if new < 0 { return 7 }
           defer fs.close(new)
           return 0"#,
    );
    assert_eq!(fs::read(dir.0.join("keep")).unwrap(), b"original");
    assert_eq!(fs::read(dir.0.join("log")).unwrap(), "a\0b!λ".as_bytes());
    for name in ["log", "fresh"] {
        let mode = fs::metadata(dir.0.join(name)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{name}");
    }
}

#[cfg(unix)]
#[test]
fn output_paths_reject_final_symlinks_embedded_nuls_and_excessive_lengths() {
    use std::os::unix::fs::symlink;
    if !native::can_run_native() {
        return;
    }
    let dir = TempDir::new();
    fs::write(dir.0.join("target"), b"untouched").unwrap();
    symlink("target", dir.0.join("link")).unwrap();
    run(
        &dir,
        r#"if fs.create("link") != -17 { return 1 }
           if fs.append("link") != -40 { return 2 }
           if fs.create("bad\0path") != -22 { return 3 }
           if fs.append("bad\0path") != -22 { return 4 }
           let long: [u8; 4096] = [120; 4096]
           if fs.create(&long[..]) != -36 { return 5 }
           if fs.append(&long[..]) != -36 { return 6 }
           return 0"#,
    );
    assert!(!dir.0.join("bad").exists());
    assert!(dir.0.join("link").is_symlink());
    assert_eq!(fs::read(dir.0.join("target")).unwrap(), b"untouched");
}

#[test]
fn copy_streams_multiple_chunks_and_leaves_both_descriptors_open() {
    if !native::can_run_native() {
        return;
    }
    let dir = TempDir::new();
    let input: Vec<u8> = (0..=255).cycle().take(5003).collect();
    fs::write(dir.0.join("src"), &input).unwrap();
    run(
        &dir,
        r#"let src = fs.open("src")
           let dst = fs.create("dst")
           defer fs.close(src)
           defer fs.close(dst)
           var scratch: [u8; 128] = [0; 128]
           if fs.copy(src, dst, &mut scratch[..]) != 0 { return 1 }
           if fs.read(src, &mut scratch[..]) != 0 { return 2 }
           if fs.write(dst, "!") != 1 { return 3 }
           return 0"#,
    );
    assert_eq!(fs::read(dir.0.join("src")).unwrap(), input);
    let mut expected = input;
    expected.push(b'!');
    assert_eq!(fs::read(dir.0.join("dst")).unwrap(), expected);
}

#[test]
fn write_and_copy_propagate_errors_and_handle_empty_buffers() {
    if !native::can_run_native() {
        return;
    }
    let dir = TempDir::new();
    fs::write(dir.0.join("data"), b"abc").unwrap();
    run(
        &dir,
        r#"let src = fs.open("data")
           defer fs.close(src)
           var buf: [u8; 2] = [0; 2]
           if fs.write(-1, "") != 0 { return 1 }
           if fs.write_all(-1, "") != 0 { return 2 }
           if fs.write(src, "x") != -9 { return 3 }
           if fs.write_all(src, "x") != -9 { return 4 }
           if fs.copy(src, -1, &mut buf[..0]) != -22 { return 5 }
           if fs.copy(-1, src, &mut buf[..]) != -9 { return 6 }
           if fs.copy(src, -1, &mut buf[..]) != -9 { return 7 }
           if fs.read(src, &mut buf[..]) != 1 { return 8 }
           if buf[0] != 99 { return 9 }
           return 0"#,
    );
    assert_eq!(fs::read(dir.0.join("data")).unwrap(), b"abc");
}

#[test]
fn output_operations_require_typed_descriptors_and_byte_slices() {
    for call in [
        "f.create(&buf)",
        "f.append(&mut buf[..])",
        "f.write(false, &buf[..])",
        "f.write_all(1, &mut buf[..])",
        "f.copy(0, 1, &buf[..])",
        "f.copy(0, 1, &mut buf)",
    ] {
        let source = format!(
            "import std.fs as f fn main() -> i32 {{ var buf: [u8; 2] = [1,2] return {call} }}"
        );
        let error = compile(&source).unwrap_err();
        assert!(error.message.contains("expected"), "{error}\n{call}");
    }
}
