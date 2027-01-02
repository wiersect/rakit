mod common;
#[path = "common/native.rs"]
pub mod native;

use common::TempDir;
use rakitc::symbols_file;
use std::fmt::Write;
use std::fs;
use std::process::{Command, Output};

const ENTRY: &str = "source tree/lib.rakit";

// The first import reaches shared through right. Left also imports it,
// but must not emit it a second time. Each file has its own byte offsets.
const LIBRARY: &str = "\
import pkg . right as r
import pkg.left as l
import std.ascii
// α
pub fn read() -> i32 { return r.read() + l.read() }
const TAG: u8 = ascii.LF
";

const INDEX: &str = "\
56..60 pub packed struct shared.Item
80..83 const shared.TAG
102..106 pub fn shared.read
158..164 fn shared.hidden
194..200 struct shared.Secret
32..35 pub const pkg.right.TAG
54..58 pub fn pkg.right.read
29..33 pub fn pkg.left.read
75..79 pub fn read
126..129 const TAG
";

const CASES: &[(&str, &str)] = &[
    ("", ""),
    ("import std.math import std.fs import std.env", ""),
    ("fn main() -> i32 { return false }", "3..7 fn main\n"),
    (
        "import std.fs as files\nfn main() -> i32 { return files.open(\"item\") }",
        "26..30 fn main\n",
    ),
    (LIBRARY, INDEX),
];

const FAILURES: &[(&str, &str)] = &[
    ("import shared import missing", "cannot import 'missing'"),
    ("import shared import cycle", "import cycle"),
    ("import shared import broken", "broken.rakit:2:"),
    ("import shared import bad", "no public function 'hidden'"),
    ("import shared fn f() -> i32 { return }", "lib.rakit:1:"),
    (
        "import shared as x fn f() -> i32 { return x.absent() }",
        "no public function 'absent'",
    ),
    (
        "import shared as x fn f() -> i32 { defer x.hidden() return 0 }",
        "no public function 'hidden'",
    ),
    (
        "import shared as x fn f() -> i32 { return x.Item() }",
        "no public function 'Item'",
    ),
    (
        "import pkg.right as x fn f() -> i32 { return x.TAG() }",
        "no public function 'TAG'",
    ),
    // A public symbol in a transitive dependency belongs to that module.
    (
        "import pkg.left as x fn f() -> i32 { let a = x.Item { code: 1 } return 0 }",
        "unknown struct type 'x.Item'",
    ),
    (
        "import shared as x fn f() -> i32 { let a = x.Missing { code: 1 } return 0 }",
        "unknown struct type 'x.Missing'",
    ),
    (
        "import shared as x fn f() -> i32 { let a = x.Secret { code: 1 } return 0 }",
        "unknown struct type 'x.Secret'",
    ),
    (
        "import shared as x fn f() -> i32 { let a = x.read { code: 1 } return 0 }",
        "unknown struct type 'x.read'",
    ),
];

fn project() -> TempDir {
    let dir = TempDir::new();
    let root = dir.0.join("source tree");
    fs::create_dir_all(root.join("pkg")).unwrap();
    fs::write(
        root.join("shared.rakit"),
        "import std.math
// 🦀 pub fn fake()
pub packed struct Item { code: u8 }
const TAG: u8 = b'A'
pub fn read(item: &Item) -> i32 { return item.code as i32 }
fn hidden() -> i32 { return 1 }
struct Secret { code: u8 }
",
    )
    .unwrap();
    fs::write(
        root.join("pkg/left.rakit"),
        "import shared as wire
pub fn read() -> i32 {
    let item = wire.Item { code: b'X' }
    return wire.read(&item)
}",
    )
    .unwrap();
    fs::write(
        root.join("pkg/right.rakit"),
        "import shared as wire
pub const TAG: u8 = b'Y'
pub fn read() -> i32 { return TAG as i32 }",
    )
    .unwrap();
    fs::write(root.join("cycle.rakit"), "import lib").unwrap();
    fs::write(root.join("broken.rakit"), "fn f() -> i32 {\nreturn + }").unwrap();
    fs::write(
        root.join("bad.rakit"),
        "import shared as s fn f() -> i32 { return s.hidden() }",
    )
    .unwrap();
    dir
}

fn compiler(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .env("PATH", &dir.0)
        .args(["--emit", "symbols", ENTRY])
        .args(args)
        .output()
        .unwrap()
}

fn expect(out: Output, expected: &str) {
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty());
    assert_eq!(out.stdout, expected.as_bytes());
}

fn reject(out: Output, code: i32) -> String {
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    assert!(out.stdout.is_empty() && !out.stderr.is_empty());
    String::from_utf8(out.stderr).unwrap()
}

#[test]
fn compiler_qualifies_local_symbols_in_dependency_order_without_a_toolchain() {
    let dir = project();
    let entry = dir.0.join(ENTRY);
    for &(source, expected) in CASES {
        fs::write(&entry, source).unwrap();
        assert_eq!(symbols_file(&entry).unwrap(), expected);
        expect(compiler(&dir, &[]), expected);
        assert!(!entry.with_extension("").exists());
    }
}

#[test]
fn compiler_preserves_the_last_successful_index_on_failure() {
    let dir = project();
    let entry = dir.0.join(ENTRY);
    let args = ["-o", "symbols.txt"];
    fs::write(&entry, LIBRARY).unwrap();
    expect(compiler(&dir, &args), "");
    for &(source, reason) in FAILURES {
        fs::write(&entry, source).unwrap();
        let error = symbols_file(&entry).unwrap_err();
        assert!(error.contains(reason), "{source}: {error}");
        let error = reject(compiler(&dir, &args), 1);
        assert!(error.contains(reason), "{source}: {error}");
        assert_eq!(
            fs::read_to_string(dir.0.join("symbols.txt")).unwrap(),
            INDEX
        );
    }
}

fn build(dir: &TempDir) -> Command {
    let exe = dir.0.join("symbols");
    let out = Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .args(["examples/lexer/symbols.rakit", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let mut cmd = Command::new(exe);
    cmd.current_dir(&dir.0);
    cmd
}

#[test]
fn native_index_checks_imported_calls_and_constructors_before_printing() {
    if !native::can_run_native() {
        return;
    }
    let dir = project();
    let mut cmd = build(&dir);
    reject(cmd.output().unwrap(), 2);
    cmd.arg(ENTRY);
    for &(source, expected) in CASES {
        fs::write(dir.0.join(ENTRY), source).unwrap();
        expect(cmd.output().unwrap(), expected);
    }
    for &(source, _) in FAILURES {
        fs::write(dir.0.join(ENTRY), source).unwrap();
        reject(cmd.output().unwrap(), 1);
    }
}

#[test]
fn native_index_bounds_records_and_name_storage_across_modules() {
    if !native::can_run_native() {
        return;
    }
    let dir = project();
    let entry = dir.0.join(ENTRY);
    let root = entry.parent().unwrap();
    let mut cmd = build(&dir);
    cmd.arg(ENTRY);

    // Two names fill the byte table exactly. Both source files still fit.
    let name = "a".repeat(32768);
    fs::write(root.join("leaf.rakit"), format!("const {name}: u8 = 0")).unwrap();
    let source = format!("import leaf const {name}: u8 = 0");
    fs::write(&entry, &source).unwrap();
    expect(cmd.output().unwrap(), &symbols_file(&entry).unwrap());
    fs::write(&entry, source.replace(": u8", "x: u8")).unwrap();
    reject(cmd.output().unwrap(), 2);

    // Nine declarations and 8,183 imported calls fill the record table.
    fs::write(root.join("leaf.rakit"), "pub fn f() -> i32 { return 0 }").unwrap();
    let mut imports = String::new();
    for i in 0..8 {
        writeln!(imports, "import m{i}").unwrap();
        let calls = "leaf.f()\n".repeat(if i == 0 { 1015 } else { 1024 });
        let source = format!("import leaf fn run() -> i32 {{ {calls} return 0 }}");
        fs::write(root.join(format!("m{i}.rakit")), source).unwrap();
    }
    fs::write(&entry, &imports).unwrap();
    expect(cmd.output().unwrap(), &symbols_file(&entry).unwrap());
    fs::write(&entry, format!("{imports}const EXTRA: u8 = 1")).unwrap();
    reject(cmd.output().unwrap(), 2);
}

#[test]
fn check_imported_types_constants_and_layout_queries_without_confusing_fields() {
    if !native::can_run_native() {
        return;
    }
    let dir = project();
    let entry = dir.0.join(ENTRY);
    let mut cmd = build(&dir);
    cmd.arg(ENTRY);
    fs::write(
        entry.parent().unwrap().join("wire.rakit"),
        "pub const TAG: u8 = b'X'
         const HIDDEN: u8 = 7
         pub struct Packet { tag: u8 }
         struct Private { secret: u8 }",
    )
    .unwrap();

    for source in [
        "import wire as w
         const SIZE: i32 = size_of(w.Packet)
         const ALIGN: i32 = align_of(w.Packet)
         const FIELD: i32 = offset_of(w.Packet, tag)
         pub fn check(xs: &[w.Packet]) -> bool {
             let p: w.Packet = w.Packet { tag: w.TAG }
             return xs[0].tag == p.tag
         }",
        "import wire as w
         fn size_of(x: u8) -> i32 { return x as i32 }
         fn f() -> i32 { return size_of(w.TAG) + size_of(w.Packet) }",
        "import wire as w
         fn size_of(x: u8) -> i32 { return x as i32 }
         fn f(p: &w.Packet) -> i32 { return size_of(p.tag) }",
        "import wire as w
         fn f() -> i32 { let code = w // module
             . TAG
             return code as i32 }",
    ] {
        fs::write(&entry, source).unwrap();
        expect(cmd.output().unwrap(), &symbols_file(&entry).unwrap());
    }
    for source in [
        "import wire as w const N: u8 = w.HIDDEN",
        "import wire as w const N: u8 = w.Packet",
        "import wire as w const N: i32 = size_of(w.TAG)",
        "import wire as w const N: i32 = align_of(w.Private)",
        "import wire as w fn f(p: &[w.Private; 1]) -> i32 { return 0 }",
        "import wire as w fn f() -> i32 { let x: w.TAG = 0 return 0 }",
        "import wire as w fn f() -> i32 { return w.HIDDEN as i32 }",
        "import wire as w fn w() -> i32 { return 0 }",
    ] {
        fs::write(&entry, source).unwrap();
        assert!(symbols_file(&entry).is_err(), "{source}");
        reject(cmd.output().unwrap(), 1);
    }
}
