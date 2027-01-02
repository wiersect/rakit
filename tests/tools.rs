mod common;
#[path = "common/native.rs"]
pub mod native;

use common::TempDir;
use std::fmt::Write;
use std::fs::{self, File};
use std::process::{Command, Output};

fn build(name: &str) -> TempDir {
    let dir = TempDir::new();
    let output = Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .arg(format!("examples/{name}.rakit"))
        .arg("-o")
        .arg(dir.0.join("tool"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    dir
}

fn run(dir: &TempDir, args: &[&str], input: &[u8]) -> Output {
    let path = dir.0.join("stdin");
    fs::write(&path, input).unwrap();
    Command::new(dir.0.join("tool"))
        .current_dir(&dir.0)
        .args(args)
        .stdin(File::open(path).unwrap())
        .output()
        .unwrap()
}

#[test]
fn cat_preserves_input_order_and_continues_after_a_missing_file() {
    if !native::can_run_native() {
        return;
    }
    let dir = build("cat");
    let first = vec![0xFF; 8193];
    fs::write(dir.0.join("first file"), &first).unwrap();
    fs::write(dir.0.join("last"), b"tail").unwrap();
    let output = run(&dir, &["first file", "missing", "-", "last"], b"\0\n");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, [first.as_slice(), b"\0\ntail"].concat());
    assert_eq!(output.stderr, b"missing could not be opened\n");
    let output = run(&dir, &[], b"pipe only");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"pipe only");
    assert!(output.stderr.is_empty());
}

#[test]
fn head_handles_binary_data_chunk_boundaries_and_invalid_counts() {
    if !native::can_run_native() {
        return;
    }
    let dir = build("head");
    let mut data = vec![0; 4095];
    data.extend_from_slice(b"\n\xff\ntrailing");
    for (arg, n) in [
        ("0", 0),
        ("1", 4096),
        ("002", 4098),
        ("4294967295", data.len()),
    ] {
        let output = run(&dir, &[arg], &data);
        assert!(output.status.success());
        assert_eq!(output.stdout, data[..n]);
        assert!(output.stderr.is_empty());
    }
    let output = run(&dir, &[], &b"abc\n".repeat(12));
    assert_eq!(output.stdout, b"abc\n".repeat(10));
    for arg in ["", "-1", "3.5", "4294967296", "12 ", "0x2", "+4"] {
        let output = run(&dir, &[arg], &data);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn failed_decimal_parsing_does_not_change_the_destination() {
    native::expect_program(
        r#"import std.ascii
        fn main() -> i32 {
            var n: u32 = 7
            if ascii.parse_u32("123x", &mut n) { return 1 }
            if ascii.parse_u32("9999999999999999999999", &mut n) { return 2 }
            io.println(n)
            if !ascii.parse_u32("000042", &mut n) { return 3 }
            io.println(n)
            return 0
        }"#,
        0,
        "7\n42\n",
    );
}

#[test]
fn copy_streams_large_files_and_preserves_existing_destinations() {
    if !native::can_run_native() {
        return;
    }
    let dir = build("copy");
    let input = dir.0.join("source file");
    let destination = dir.0.join("copy.bin");
    let bytes = (0..=255u8).cycle().take(32771).collect::<Vec<_>>();
    fs::write(&input, &bytes).unwrap();
    let output = run(&dir, &["source file", "copy.bin"], &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    fs::write(&input, "new contents").unwrap();
    let repeat = run(&dir, &["source file", "copy.bin"], &[]);
    assert_eq!(repeat.status.code(), Some(1));
    assert_eq!(repeat.stderr, b"Destination already exists\n");
    assert_eq!(fs::read(&destination).unwrap(), bytes);
    let missing = run(&dir, &["missing", "absent"], &[]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(!dir.0.join("absent").exists());
    assert_eq!(run(&dir, &[], &[]).status.code(), Some(2));
}

#[test]
fn append_creates_then_extends_a_log() {
    if !native::can_run_native() {
        return;
    }
    let dir = build("append");
    for line in ["first entry", "", "λ"] {
        let output = run(&dir, &["events.log", line], &[]);
        assert!(output.status.success(), "{output:?}");
        assert!(output.stdout.is_empty() && output.stderr.is_empty());
    }
    let log = dir.0.join("events.log");
    assert_eq!(fs::read_to_string(log).unwrap(), "first entry\n\nλ\n");
    assert_eq!(run(&dir, &["invalid"], &[]).status.code(), Some(2));
    assert!(!dir.0.join("invalid").exists());
}

#[test]
fn frequency_counts_are_sorted_and_survive_chunk_boundaries() {
    if !native::can_run_native() {
        return;
    }
    let dir = build("freq");
    for (input, expected) in [
        (&b""[..], ""),
        (b"abracadabra", "61 5\n62 2\n63 1\n64 1\n72 2\n"),
        (b"\xff\0\n\xff", "00 1\n0A 1\nFF 2\n"),
    ] {
        let output = run(&dir, &[], input);
        assert!(output.status.success() && output.stderr.is_empty());
        assert_eq!(output.stdout, expected.as_bytes());
    }
    let bytes: Vec<u8> = (0..=255).rev().cycle().take(65537).collect();
    let mut expected = String::new();
    for i in 0..=255 {
        writeln!(expected, "{i:02X} {}", if i == 255 { 257 } else { 256 }).unwrap();
    }
    let output = run(&dir, &[], &bytes);
    assert!(output.status.success() && output.stderr.is_empty());
    assert_eq!(output.stdout, expected.as_bytes());
}

#[test]
fn hex_round_trips_binary_input_with_one_trailing_newline_on_encode() {
    if !native::can_run_native() {
        return;
    }
    let dir = build("hex");
    let bytes: Vec<u8> = (0..=255).cycle().take(65537).collect();
    for n in [0, 1, 4095, 4096, 4097, bytes.len()] {
        let mut expected = String::new();
        for byte in &bytes[..n] {
            write!(expected, "{byte:02X}").unwrap();
        }
        expected.push('\n');
        let encoded = run(&dir, &[], &bytes[..n]);
        assert!(encoded.status.success() && encoded.stderr.is_empty());
        assert_eq!(encoded.stdout, expected.as_bytes());
        let decoded = run(&dir, &["-d"], &encoded.stdout);
        assert!(decoded.status.success() && decoded.stderr.is_empty());
        assert_eq!(decoded.stdout, bytes[..n]);
    }
}

#[test]
fn hex_decoder_carries_a_digit_across_reads_and_ascii_whitespace() {
    if !native::can_run_native() {
        return;
    }
    let dir = build("hex");
    let mut data = vec![b' '; 4095];
    data.extend_from_slice(b"aBf\t \r\n\x0b\x0cF 0");
    data.extend_from_slice(&[b' '; 4096]);
    data.extend_from_slice(b"0CaFe");
    for (input, expected) in [
        (data.as_slice(), &b"\xab\xff\x00\xca\xfe"[..]),
        (b" \t\n", b""),
        (b"", b""),
    ] {
        let output = run(&dir, &["-d"], input);
        assert!(output.status.success() && output.stderr.is_empty());
        assert_eq!(output.stdout, expected);
    }
}

#[test]
fn hex_preserves_complete_pairs_before_an_error_and_rejects_extra_flags() {
    if !native::can_run_native() {
        return;
    }
    let dir = build("hex");
    for bad in ["Z", "0x", "1G", ":", "/", "\0", "_", "é"] {
        let input = format!("4100{bad}42");
        let output = run(&dir, &["-d"], input.as_bytes());
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(output.stdout, b"A\0");
        assert_eq!(output.stderr, b"Invalid hex digit\n");
    }
    let odd = run(&dir, &["-d"], b"fF 1\n");
    assert_eq!(odd.status.code(), Some(1));
    assert_eq!(odd.stdout, b"\xff");
    assert_eq!(odd.stderr, b"Incomplete hex pair\n");
    for args in [&["-x"][..], &["-d", "-d"], &["-d", "file"]] {
        let usage = run(&dir, args, b"41");
        assert_eq!(usage.status.code(), Some(2));
        assert!(usage.stdout.is_empty());
        assert_eq!(usage.stderr, b"Usage: hex [-d]\n");
    }
}
