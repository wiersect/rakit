mod common;
#[path = "common/native.rs"]
pub mod native;

use common::TempDir;
use rakitc::dependencies_file;
use std::fmt::Write;
use std::fs;
use std::process::{Command, Output};

const ENTRY: &str = "source tree/lib.rakit";

// Visit right before left, reach shared twice, then import math directly.
// Names in nested modules resolve relative to the entry directory.
const CASES: &[(&str, &str)] = &[
    ("", ""),
    ("import leaf", "leaf.rakit\n"),
    ("import std.math", "std.math\n"),
    (
        r#"// import missing
        fn note() -> i32 { io.println("import fake") return false }"#,
        "",
    ),
    (
        "import std.io as console; import std.fs import std.env import std.bits import std.bytes",
        "std.io\nstd.fs\nstd.env\nstd.bits\nstd.bytes\n",
    ),
    (
        "import net . right as r; import net.left as l
        import std.math as calc
        pub fn count() -> i32 { return r.read() + l.read() }",
        "std.math\nshared.rakit\nstd.ascii\nnet/right.rakit\nnet/left.rakit\n",
    ),
    (
        "import net.left import net.right",
        "std.math\nshared.rakit\nnet/left.rakit\nstd.ascii\nnet/right.rakit\n",
    ),
];

const FAILURES: &[(&str, &str)] = &[
    ("import std.math import missing", "cannot import 'missing'"),
    ("import a", "import cycle"),
    ("import lib", "import cycle"),
    ("import std.unknown", "unknown standard module"),
    (
        "import std.math as m import shared as m",
        "duplicate module alias",
    ),
    ("import shared as x import shared as y", "duplicate import"),
    ("import shared import broken", "broken.rakit:2:"),
    ("import shared fn f() -> i32 { return }", "lib.rakit:1:"),
];

fn project() -> TempDir {
    let dir = TempDir::new();
    let root = dir.0.join("source tree");
    fs::create_dir_all(root.join("net")).unwrap();
    for (path, source) in [
        ("leaf.rakit", "pub const RESULT: i32 = 42"),
        ("shared.rakit", "import std.math\npub const N: i32 = 7"),
        (
            "net/right.rakit",
            "import shared as s import std.ascii
            pub fn read() -> i32 { return s.N }",
        ),
        (
            "net/left.rakit",
            "import shared
            pub fn read() -> i32 { return shared.N }",
        ),
        ("a.rakit", "import b"),
        ("b.rakit", "import a"),
        ("broken.rakit", "fn invalid() -> i32 {\nreturn +\n}"),
    ] {
        fs::write(root.join(path), source).unwrap();
    }
    dir
}

fn compiler(dir: &TempDir, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .current_dir(&dir.0)
        .env("PATH", &dir.0)
        .args(["--emit", "deps", ENTRY])
        .args(args)
        .output()
        .unwrap()
}

fn expect(output: Output, expected: &str) {
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, expected.as_bytes());
    assert!(output.stderr.is_empty());
}

#[test]
fn compiler_lists_dependencies_in_stable_postorder_without_a_toolchain_or_main() {
    let dir = project();
    let entry = dir.0.join(ENTRY);
    for &(src, expected) in CASES {
        fs::write(&entry, src).unwrap();
        assert_eq!(dependencies_file(&entry).unwrap(), expected);
        expect(compiler(&dir, &[]), expected);
        expect(compiler(&dir, &["-o", "deps.txt"]), "");
        assert_eq!(
            fs::read_to_string(dir.0.join("deps.txt")).unwrap(),
            expected
        );
        assert!(!entry.with_extension("").exists());
    }
}

#[test]
fn compiler_reports_parse_and_resolution_errors_without_overwriting_output() {
    let dir = project();
    let entry = dir.0.join(ENTRY);
    let list = dir.0.join("deps.txt");
    fs::write(&list, "previous\n").unwrap();
    let resolution = (
        "import shared fn f() -> i32 { return shared.missing() }",
        "no public function 'missing'",
    );
    for &(src, reason) in FAILURES.iter().chain([&resolution]) {
        fs::write(&entry, src).unwrap();
        let error = dependencies_file(&entry).unwrap_err();
        assert!(error.contains(reason), "{src}: {error}");
        let output = compiler(&dir, &["-o", "deps.txt"]);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8(output.stderr).unwrap().contains(reason));
        assert_eq!(fs::read_to_string(&list).unwrap(), "previous\n");
    }
}

#[test]
fn native_dependency_walker_matches_the_compiler_and_never_prints_partial_results() {
    if !native::can_run_native() {
        return;
    }
    let dir = project();
    let entry = dir.0.join(ENTRY);
    let exe = dir.0.join("deps");
    let build = Command::new(env!("CARGO_BIN_EXE_rakitc"))
        .args(["examples/lexer/deps.rakit", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");

    let run = || {
        Command::new(&exe)
            .current_dir(&dir.0)
            .arg(ENTRY)
            .output()
            .unwrap()
    };
    for &(src, expected) in CASES {
        fs::write(&entry, src).unwrap();
        expect(run(), expected);
    }
    let reject = |src: &str, code: i32| {
        fs::write(&entry, src).unwrap();
        let output = run();
        assert_eq!(output.status.code(), Some(code), "{src:.80}: {output:?}");
        assert!(
            output.stdout.is_empty() && !output.stderr.is_empty(),
            "{src:.80}: {output:?}"
        );
    };
    for &(src, _) in FAILURES {
        reject(src, 1);
    }
    #[cfg(unix)]
    {
        fs::write(dir.0.join("outside.rakit"), "import std.math").unwrap();
        std::os::unix::fs::symlink("../outside.rakit", dir.0.join("source tree/link.rakit"))
            .unwrap();
        reject("import link", 1);
        std::os::unix::fs::symlink("..", dir.0.join("source tree/alias")).unwrap();
        reject("import alias.outside", 1);
    }
    reject(&" ".repeat(65537), 2);
    reject(&"+".repeat(8193), 2);
    reject(&format!("import {}", "x".repeat(4090)), 2);

    let root = entry.parent().unwrap();
    // With the entry and leaf, this chain contains exactly 64 modules.
    for i in 1..=62 {
        let next = if i == 62 {
            "leaf".to_owned()
        } else {
            format!("m{}", i + 1)
        };
        fs::write(root.join(format!("m{i}.rakit")), format!("import {next}")).unwrap();
    }
    fs::write(&entry, "import m1").unwrap();
    expect(run(), &dependencies_file(&entry).unwrap());
    fs::write(root.join("leaf.rakit"), "import std.math").unwrap();
    reject("import m1", 1);
    // A cached subtree still contributes its full depth on a second visit.
    reject("import leaf import m1", 1);

    // The entry and standard library modules count towards the 256 slots.
    let mut imports = String::from("import std.math\n");
    for i in 0..254 {
        fs::write(root.join(format!("n{i}.rakit")), "").unwrap();
        writeln!(imports, "import n{i}").unwrap();
    }
    fs::write(&entry, &imports).unwrap();
    expect(run(), &dependencies_file(&entry).unwrap());
    reject(&format!("{imports}import std.ascii"), 2);

    // 64 direct imports, each with 63 shared leaves, use all 4096 edges.
    let mut branches = String::new();
    let mut leaves = String::new();
    for i in 0..63 {
        writeln!(leaves, "import n{i}").unwrap();
    }
    for i in 0..64 {
        fs::write(root.join(format!("branch{i}.rakit")), &leaves).unwrap();
        writeln!(branches, "import branch{i}").unwrap();
    }
    fs::write(&entry, &branches).unwrap();
    expect(run(), &dependencies_file(&entry).unwrap());
    reject(&format!("{branches}import n63"), 2);

    // Split the path table across two importers so each source fits in
    // the input buffer. Fill it exactly, then lengthen one path by a byte.
    let folder = "d".repeat(100);
    fs::create_dir(root.join(&folder)).unwrap();
    let mut remaining = 65536 - "lib.rakit".len() - 2 * "a.rakit".len();
    let mut parts = [String::new(), String::new()];
    for i in 0..200 {
        let size = remaining / (200 - i);
        remaining -= size;
        let width = size - folder.len() - "/.rakit".len();
        let name = format!("n{i:0width$}", width = width - 1);
        fs::write(root.join(&folder).join(format!("{name}.rakit")), "").unwrap();
        writeln!(parts[i / 100], "import {folder}.{name}").unwrap();
    }
    fs::write(root.join("a.rakit"), &parts[0]).unwrap();
    fs::write(root.join("b.rakit"), &parts[1]).unwrap();
    fs::write(&entry, "import a import b").unwrap();
    expect(run(), &dependencies_file(&entry).unwrap());
    fs::write(root.join("b.rakit"), format!("{}x", parts[1].trim_end())).unwrap();
    reject("import a import b", 2);
}
