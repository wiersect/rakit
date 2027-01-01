mod common;
#[path = "common/native.rs"]
pub mod native;

use common::TempDir;
use rakitc::compile;
use std::fs::{self, File};
use std::process::Command;

// The standard native helper checks UTF-8 output. These tests also need
// binary input and the ability to attach files with restricted access.
fn run(source: &str, input: &[u8], invalid_streams: bool, status: i32, stdout: &[u8]) {
    if !native::can_run_native() {
        return;
    }
    let dir = TempDir::new();
    fs::write(dir.0.join("main.rakit"), source).unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .args(["main.rakit", "-o", "program"])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "Failed to compile {source}\n{build:?}"
    );

    let mut command = Command::new(dir.0.join("program"));
    let path = dir.0.join("input");
    if invalid_streams {
        // Linux reports EBADF for reads from a write-only file or writes
        // to a read-only file, even if the requested byte count is zero.
        command.stdin(File::create(&path).unwrap());
        command.stdout(File::open(&path).unwrap());
    } else {
        fs::write(&path, input).unwrap();
        command.stdin(File::open(&path).unwrap());
    }
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(status), "{source}\n{output:?}");
    assert_eq!(output.stdout, stdout);
    assert!(output.stderr.is_empty());
}

#[test]
fn copying_binary_input_handles_short_reads_and_eof() {
    let source = "
        import std.io as stream
        fn main() -> i32 {
            var buf: [u8; 7] = [0xA5; 7]
            var total = 0
            while true {
                let count: i32 = stream.read(&mut buf[..])
                if count == 0 { break }
                let sent: i32 = stream.write(&buf[..count])
                if sent != count { return 1 }
                total = total + sent
            }
            if stream.read(&mut buf[..]) != 0 { return 2 }
            return total
        }";
    let data = b"\x00\xFF\x80\n\r\x7FHello\x00Rakit";
    run(source, data, false, data.len() as i32, data);
    run(source, b"", false, 0, b"");
}

#[test]
fn wc_example_counts_a_split_word_once_and_recognizes_the_next_word() {
    let source = include_str!("../examples/wc.rakit");
    // One word crosses the first 4096-byte boundary. The next starts
    // exactly at the second boundary and includes NUL and 0xFF.
    let mut input = vec![b'a'; 4097];
    input.push(b'\n');
    input.resize(8192, b' ');
    input.extend_from_slice(b"x\x00\xFF\r\ny z");
    run(source, &input, false, 0, b"2\n4\n8200\n");
    run(source, b"", false, 0, b"0\n0\n0\n");
}

#[test]
fn upper_example_changes_only_ascii_letters_across_multiple_reads() {
    let input: Vec<u8> = (0..=255).cycle().take(4096 + 153).collect();
    run(
        include_str!("../examples/upper.rakit"),
        &input,
        false,
        0,
        &input.to_ascii_uppercase(),
    );
}

#[test]
fn read_writes_only_the_requested_region_and_write_returns_its_length() {
    run(
        "fn fill(dst: &mut [u8]) -> i32 { return io.read(dst) }
         fn send(src: &[u8]) -> i32 { return io.write(src) }
         fn main() -> i32 {
             var packet: [u8; 6] = [0xFF; 6]
             let count = fill(&mut packet[1..5])
             if count != 3 { return 1 }
             if send(&packet[..]) != 6 { return 2 }
             return io.write(&packet[1..count + 1])
         }",
        b"\x00\x80\xFE",
        false,
        3,
        b"\xFF\x00\x80\xFE\xFF\xFF\x00\x80\xFE",
    );
}

#[test]
fn raw_and_line_output_keep_their_order_and_distinct_newline_behavior() {
    native::expect_program(
        r#"import std.io as stream
        fn main() -> i32 {
            let data: [u8; 3] = [65, 0, 66]
            io.println("start")
            stream.write(&data[..])
            stream.println(42)
            return 0
        }"#,
        0,
        "start\nA\0B42\n",
    );
}

#[test]
fn stream_errors_are_distinct_and_zero_length_requests_skip_system_calls() {
    for (body, status) in [
        ("return io.read(&mut buf[..])", 107),
        ("return io.write(&buf[..])", 104),
        ("return io.read(&mut buf[2..]) + io.write(&buf[..0])", 0),
    ] {
        run(
            &format!("fn main() -> i32 {{ var buf: [u8; 2] = [1, 2] {body} }}"),
            b"",
            true,
            status,
            b"",
        );
    }
}

#[test]
fn streams_require_one_byte_slice_with_the_correct_access() {
    for (call, reason) in [
        ("io.read()", "expects one byte slice"),
        ("io.write(&a[..], &a[..])", "expects one byte slice"),
        ("io.read(&a[..])", "expected &mut [u8], found &[u8]"),
        ("io.read(&mut a)", "expected &mut [u8], found &mut [u8; 2]"),
        ("io.write(&a)", "expected &[u8], found &[u8; 2]"),
        ("io.write(&mut a[..])", "expected &[u8], found &mut [u8]"),
        (
            "stream.read(&mut words[..])",
            "expected &mut [u8], found &mut [u16]",
        ),
        ("stream.write(&words[..])", "expected &[u8], found &[u16]"),
        (
            "stream.read(&mut a[0])",
            "expected &mut [u8], found &mut u8",
        ),
        ("stream.write(1)", "expected a reference argument"),
    ] {
        let source = format!(
            "import std.io as stream
             fn main() -> i32 {{
                var a: [u8; 2] = [1, 2]
                var words: [u16; 2] = [3, 4]
                return {call}
             }}"
        );
        let error = compile(&source).unwrap_err();
        assert!(
            error.message.contains(reason),
            "expected {reason:?}, got {error} for {call}"
        );
        assert!(source.get(error.span.start..error.span.end).is_some());
    }
}
