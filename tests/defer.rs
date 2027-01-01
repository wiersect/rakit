mod common;
#[path = "common/native.rs"]
mod native;

use native::{expect_exit, expect_program};
use rakitc::compile;
use std::fmt::Write;

#[test]
fn registration_evaluates_arguments_once_in_order_and_captures_scalar_values() {
    expect_program(
        "fn next(x: &mut i32) -> i32 {
            *x = *x + 1
            return *x
        }
        fn record(a: i32, b: i32, c: i32) -> i32 {
            io.println(a * 100 + b * 10 + c)
            return 99
        }
        fn main() -> i32 {
            var n = 1
            defer record(n, next(&mut n), next(&mut n))
            defer io.println(n)
            io.println(n)
            n = 8
            return n
        }",
        8,
        "3\n3\n123\n",
    );
}

#[test]
fn nested_blocks_run_cleanup_in_reverse_order_after_evaluating_return() {
    expect_program(
        r#"import std.io as log
        fn result() -> i32 { log.println("result") return 42 }
        fn run(early: bool) -> i32 {
            defer log.println("outer")
            {
                defer log.write("last\n")
                defer log.println("first")
                if early {
                    defer log.println("early")
                    return result()
                }
            }
            return result()
        }
        fn main() -> i32 {
            log.println(run(false))
            return run(true)
        }"#,
        42,
        "first\nlast\nresult\nouter\n42\nresult\nearly\nfirst\nlast\nouter\n",
    );
}

#[test]
fn loop_exits_clean_only_the_scopes_they_leave() {
    expect_program(
        r#"fn main() -> i32 {
            defer io.println("done")
            var i = 0
            while i < 3 {
                i = i + 1
                defer io.println(i)
                var j = 0
                while j < 3 {
                    j = j + 1
                    defer io.println(10 * i + j)
                    if j == 1 { continue }
                    break
                }
                if i == 1 { continue }
                if i == 2 { defer io.println("stop") break }
            }
            io.println("after")
            return i
        }"#,
        2,
        "11\n12\n1\n21\n22\nstop\n2\nafter\ndone\n",
    );
}

#[test]
fn deferred_mutation_runs_at_block_exit_and_releases_the_loan() {
    expect_program(
        "fn bump(p: &mut i32) -> i32 { *p = *p + 1 return *p }
         fn main() -> i32 {
            var x = 40
            { defer bump(&mut x) }
            io.println(x)
            bump(&mut x)
            return x
         }",
        42,
        "41\n",
    );
}

#[test]
fn deferred_references_remain_borrowed_and_calls_are_type_checked() {
    for (body, reason) in [
        ("defer bump(&mut n) let x = n", "exclusive borrow"),
        ("defer bump(&mut n) defer bump(&mut n)", "exclusive borrow"),
        (
            "let p = &mut n defer bump(p) let x = *p",
            "exclusive borrow",
        ),
        ("defer io.write(&a[..]) a[0] = 1", "shared binding"),
        ("defer io.println(&a[..]) let b = a", "shared binding"),
        ("defer bump(&n)", "expected &mut i32"),
        ("defer bump()", "wrong number of arguments"),
    ] {
        let source = format!(
            "fn bump(x: &mut i32) -> i32 {{ *x = *x + 1 return 0 }}
             fn main() -> i32 {{ var n = 0 var a: [u8; 2] = [1,2] {body} return 0 }}"
        );
        let error = compile(&source).unwrap_err();
        assert!(error.message.contains(reason), "{error}\n{body}");
    }
}

#[test]
fn traps_do_not_unwind_pending_calls() {
    expect_exit(
        r#"fn main() -> i32 { defer io.println("pending") return 1 / 0 }"#,
        102,
    );
    expect_exit(
        r#"fn fail() -> i32 { return 2147483647 + 1 }
           fn main() -> i32 { defer io.println("pending") defer fail() return 0 }"#,
        101,
    );
}

#[test]
fn repeated_early_returns_share_their_cleanup_suffix() {
    let mut source = String::from("fn main() -> i32 {");
    for i in 0..128 {
        writeln!(source, "defer io.println({i}) if false {{ return {i} }}").unwrap();
    }
    source.push_str("return 0 }");
    let ir = compile(&source).unwrap().ir();
    assert_eq!(ir.matches("println %").count(), 128);
    let mut expected = String::new();
    for i in (0..128).rev() {
        writeln!(expected, "{i}").unwrap();
    }
    expect_program(&source, 0, &expected);
}
