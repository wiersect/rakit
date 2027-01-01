mod common;
#[path = "common/native.rs"]
pub mod native;

use common::TempDir;
use rakitc::compile;
use std::fs;
use std::process::Command;

#[test]
fn file_streaming_preserves_binary_bytes_and_handles_a_short_final_read() {
    if !native::can_run_native() {
        return;
    }
    let source = r#"import std.fs as files
        import std.env
        fn main() -> i32 {
            let fd: i32 = files.open(env.arg(1))
            if fd < 0 { return 1 }
            var buf: [u8; 6] = [0xFF; 6]
            var total = 0
            while true {
                let n: i32 = files.read(fd, &mut buf[1..5])
                if n < 0 { return 2 }
                if n == 0 { break }
                if buf[0] != 0xFF { return 3 }
                if buf[5] != 0xFF { return 4 }
                total = total + io.write(&buf[1..n + 1])
            }
            if files.read(fd, &mut buf[..]) != 0 { return 5 }
            if files.close(fd) != 0 { return 6 }
            if files.read(fd, &mut buf[..]) != -9 { return 7 }
            if files.close(fd) != -9 { return 8 }
            return total
        }"#;
    let dir = TempDir::new();
    let bytes = b"\xFF\0ab\n\x80z\r\n!";
    fs::write(dir.0.join("input λ.bin"), bytes).unwrap();
    fs::write(dir.0.join("main.rakit"), source).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .args(["main.rakit", "-o", "program"])
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");
    let run = Command::new(dir.0.join("program"))
        .current_dir(&dir.0)
        .arg("input λ.bin")
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(bytes.len() as i32), "{run:?}");
    assert_eq!(run.stdout, bytes);
    assert!(run.stderr.is_empty());
    assert_eq!(fs::read(dir.0.join("input λ.bin")).unwrap(), bytes);
}

#[test]
fn filesystem_errors_are_negative_values_and_empty_reads_do_no_io() {
    native::expect_program(
        r#"import std.fs
        fn main() -> i32 {
            var buf: [u8; 1] = [7]
            io.println(fs.open(""))
            io.println(fs.open(".\0ignored"))
            io.println(fs.read(-1, &mut buf[..]))
            io.println(fs.read(-1, &mut buf[..0]))
            io.println(fs.close(-1))
            return buf[0] as i32
        }"#,
        7,
        "-2\n-22\n-9\n0\n-9\n",
    );
}

#[test]
fn open_checks_the_byte_limit_and_uses_only_the_selected_path() {
    // Repeated slashes keep the path valid without a long filename component.
    native::expect_exit(
        r#"import std.fs
        fn main() -> i32 {
            var path: [u8; 4096] = [47; 4096]
            path[0] = 46
            let dir = fs.open(&path[..4095])
            if dir < 0 { return 1 }
            if fs.close(dir) != 0 { return 2 }
            if fs.open(&path[..]) != -36 { return 3 }
            let dot = fs.open(&".\0ignored"[..1])
            if dot < 0 { return 4 }
            return fs.close(dot)
        }"#,
        0,
    );
}

#[test]
fn file_operations_require_exact_descriptor_path_and_buffer_types() {
    for (call, reason) in [
        ("fs.open()", "wrong number of arguments"),
        ("fs.open(&buf)", "expected &[u8]"),
        ("fs.open(&mut buf[..])", "expected &[u8]"),
        ("fs.read(1)", "wrong number of arguments"),
        ("fs.read(1 as u32, &mut buf[..])", "expected i32"),
        ("fs.read(0, &buf[..])", "expected &mut [u8]"),
        ("fs.read(0, &mut buf)", "expected &mut [u8]"),
        ("fs.read(0, &mut words[..])", "expected &mut [u8]"),
        (r#"fs.read(0, "literal")"#, "expected &mut [u8]"),
        ("fs.close(false)", "expected i32"),
        ("fs.close(1, 2)", "wrong number of arguments"),
    ] {
        let source = format!(
            "import std.fs fn main() -> i32 {{
                var buf: [u8; 2] = [0; 2]
                var words: [i16; 2] = [0; 2]
                return {call}
            }}"
        );
        let error = compile(&source).unwrap_err();
        assert!(error.message.contains(reason), "{error}\n{call}");
    }
}
