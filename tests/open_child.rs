mod common;
#[path = "common/native.rs"]
pub mod native;

use rakitc::compile;

#[test]
fn the_child_helper_is_typed_and_emitted_only_on_demand() {
    let plain = compile(r#"import std.fs fn main() -> i32 { return fs.open(".") }"#).unwrap();
    assert!(!plain.assembly().contains("rakit_open_child"));

    let source = r#"import std.fs as files
        fn main() -> i32 {
            let first = files.open_child(0, "a")
            return files.open_child(first, "b")
        }"#;
    let program = compile(source).unwrap();
    assert_eq!(program.ir().matches(" = fs.open_child %").count(), 2);
    let asm = program.assembly();
    assert_eq!(asm.matches("\nrakit_open_child:").count(), 1);
    assert_eq!(asm.matches("call rakit_open_child\n").count(), 2);
    assert!(!asm.contains("\nrakit_open:"));

    for (args, message) in [
        ("0", "wrong number of arguments"),
        (r#"0 as u32, "x""#, "expected i32"),
        ("0, &buf", "expected &[u8]"),
        ("0, &mut buf[..]", "expected &[u8]"),
    ] {
        let invalid = format!(
            "import std.fs fn main() -> i32 {{
                var buf: [u8; 1] = [0]
                return fs.open_child({args})
            }}"
        );
        let error = compile(&invalid).unwrap_err();
        assert!(error.message.contains(message), "{args}: {error}");
    }
}

#[test]
fn only_single_named_components_and_nonnegative_descriptors_are_allowed() {
    native::expect_exit(
        r#"import std.fs
        fn main() -> i32 {
            let root = fs.open(".")
            if root < 0 { return 1 }
            defer fs.close(root)
            if fs.open_child(root, "") != -22 { return 2 }
            if fs.open_child(root, ".") != -22 { return 3 }
            if fs.open_child(root, "..") != -22 { return 4 }
            if fs.open_child(root, "x/y") != -22 { return 5 }
            if fs.open_child(root, "/") != -22 { return 6 }
            if fs.open_child(root, "a\0b") != -22 { return 7 }
            if fs.open_child(-100, "main.rakit") != -9 { return 8 }
            let long: [u8; 4096] = [97; 4096]
            if fs.open_child(root, &long[..]) != -36 { return 9 }
            return 0
        }"#,
        0,
    );
}

#[cfg(unix)]
#[test]
fn walk_directory_descriptors_and_reject_symlinks_at_each_step() {
    use common::TempDir;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::{ffi::OsStrExt, fs::symlink};
    use std::process::Command;

    if !native::can_run_native() {
        return;
    }
    let dir = TempDir::new();
    let path = dir.0.join("parent/..child");
    fs::create_dir_all(&path).unwrap();
    let name = OsStr::from_bytes(b".bytes\xff");
    fs::write(path.join(name), b"ok\0\xff").unwrap();
    symlink("..child", dir.0.join("parent/alias")).unwrap();
    symlink(name, path.join("link")).unwrap();
    fs::write(
        dir.0.join("main.rakit"),
        r#"import std.fs
        import std.env
        fn main() -> i32 {
            let root = fs.open("parent")
            if root < 0 { return 1 }
            if fs.open_child(root, "alias") != -40 { return 2 }
            if fs.open_child(root, "missing") != -2 { return 8 }
            let dir = fs.open_child(root, &"..child/ignored"[..7])
            if dir < 0 || fs.close(root) != 0 { return 3 }
            if fs.open_child(dir, "link") != -40 { return 4 }
            let fd = fs.open_child(dir, env.arg(1))
            if fd < 0 || fs.close(dir) != 0 { return 5 }
            var data: [u8; 4] = [0; 4]
            if fs.open_child(fd, "name") != -20 { return 6 }
            if fs.read(fd, &mut data[..]) != 4 { return 7 }
            io.write(&data[..])
            return fs.close(fd)
        }"#,
    )
    .unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .args(["main.rakit", "-o", "program"])
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    let run = Command::new(dir.0.join("program"))
        .current_dir(&dir.0)
        .arg(name)
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    assert_eq!(run.stdout, b"ok\0\xff");
    assert!(run.stderr.is_empty());
}

#[test]
fn rejecting_a_device_releases_its_descriptor() {
    native::expect_exit(
        r#"import std.fs
        fn main() -> i32 {
            let dir = fs.open("/dev")
            if dir < 0 { return 1 }
            defer fs.close(dir)
            let free = fs.open(".")
            if free < 0 || fs.close(free) != 0 { return 2 }
            if fs.open_child(dir, "null") != -22 { return 3 }
            let next = fs.open(".")
            if next != free { return 4 }
            return fs.close(next)
        }"#,
        0,
    );
}
