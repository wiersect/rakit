use crate::common::TempDir;
use std::fs;
use std::io::{self, Write};
use std::process::Command;
use std::sync::OnceLock;

pub fn can_run_native() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        // Print a single skip notice even when the test harness captures output.
        if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            let _ = writeln!(
                io::stderr(),
                "Skipping native tests (requires Linux x86-64)"
            );
            return false;
        }
        for tool in ["nasm", "ld"] {
            if let Err(error) = Command::new(tool).arg("-v").output() {
                if error.kind() == io::ErrorKind::NotFound {
                    let _ = writeln!(io::stderr(), "Skipping native tests ({tool} not found)");
                    return false;
                }
                panic!("Could not run {tool}: {error}");
            }
        }
        true
    })
}

pub fn expect_exit(source: &str, expected: i32) {
    expect_program(source, expected, "");
}

pub fn expect_program(source: &str, expected: i32, stdout: &str) {
    if !can_run_native() {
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
    let run = Command::new(dir.0.join("program")).output().unwrap();
    assert_eq!(run.status.code(), Some(expected), "Ran {source}\n{run:?}");
    assert_eq!(
        run.stdout,
        stdout.as_bytes(),
        "Unexpected stdout for {source}"
    );
    assert!(run.stderr.is_empty());
}
