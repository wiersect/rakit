mod common;
use common::TempDir;
use std::fs;
use std::io::{self, Write};
use std::process::Command;
use std::sync::OnceLock;

fn can_run_native() -> bool {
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

fn expect_exit(source: &str, expected: i32) {
    expect_program(source, expected, "");
}

fn expect_program(source: &str, expected: i32, stdout: &str) {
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

#[test]
fn main_returns_the_process_exit_code() {
    expect_exit("fn main() -> i32 { let x = 10; return x + 20 }", 30);
}

#[test]
fn recursive_calls_preserve_locals_across_early_returns() {
    expect_exit(
        "fn factorial(n: i32) -> i32 {
            if n <= 1 { return 1 }
            let smaller = factorial(n - 1)
            return n * smaller
        }
        fn main() -> i32 { return factorial(5) }",
        120,
    );
}

#[test]
fn nested_calls_preserve_all_six_arguments_in_order() {
    expect_exit(
        "fn pair(a: i32, b: i32) -> i32 { return a * 10 + b }
        fn pack(a: i32, b: i32, c: i32, d: i32, e: i32, f: i32) -> i32 {
            return pair(a, b) * 10000 + pair(c, d) * 100 + pair(e, f)
        }
        fn main() -> i32 {
            let n = pack(1, 2, 3, pair(0, 4), 5, pack(0, 0, 0, 0, 0, 6))
            if n == 123456 { return 0 } else { return 1 }
        }",
        0,
    );
}

#[test]
fn branches_use_signed_unsigned_and_boolean_comparisons() {
    expect_exit(
        "fn matches(x: i32, y: u32, flag: bool) -> bool {
            if x >= 0 { return false }
            return (y > 2147483647) == flag
        }
        fn main() -> i32 {
            let high: u32 = 4294967295
            if !matches(-1, high, true) { return 1 }
            if matches(-1, high, false) { return 2 }
            if matches(0, high, true) { return 3 }
            if high >= 2147483648 {
                if high < 1 { return 4 }
            } else {
                return 5
            }
            return 0
        }",
        0,
    );
}

#[test]
fn checked_arithmetic_preserves_full_width_and_signed_remainders() {
    expect_exit(
        "fn main() -> i32 {
            let x: i32 = -7
            if x / 3 != -2 { return 1 }
            if x % 3 != -1 { return 2 }
            let n: u32 = 2147483647
            let high: u32 = n * 2 + 1
            if high / 2 != n { return 3 }
            if high % 2 != 1 { return 4 }
            if high - 1 != 4294967294 { return 5 }
            return 0
        }",
        0,
    );
}

#[test]
fn explicit_wrapping_operations_keep_the_low_32_bits() {
    expect_exit(
        "fn main() -> i32 {
            let hi: i32 = 2147483647
            let lo: i32 = -2147483648
            if add.wrap(hi, 1) != lo { return 1 }
            if sub.wrap(lo, 1) != hi { return 2 }
            if mul.wrap(lo, -1) != lo { return 3 }
            let max: u32 = 4294967295
            let zero: u32 = 0
            if add.wrap(max, 1) != zero { return 4 }
            if sub.wrap(zero, 1) != max { return 5 }
            if mul.wrap(max, 2) != 4294967294 { return 6 }
            return 0
        }",
        0,
    );
}

// Pass operands through parameters so the operation is checked at run time.
fn expect_trap(ty: &str, lhs: i64, op: &str, rhs: i64, code: i32) {
    let source = format!(
        "fn probe(a: {ty}, b: {ty}) -> i32 {{
            if a {op} b == 0 {{ return 0 }}
            return 1
        }}
        fn main() -> i32 {{ return probe({lhs}, {rhs}) }}"
    );
    expect_exit(&source, code);
}

#[test]
fn arithmetic_overflow_exits_with_101() {
    for (ty, lhs, op, rhs) in [
        ("i32", 2_147_483_647, "+", 1),
        ("i32", -2_147_483_648, "-", 1),
        ("i32", 65_536, "*", 65_536),
        ("i32", -2_147_483_648, "/", -1),
        ("i32", -2_147_483_648, "%", -1),
        ("u32", 4_294_967_295, "+", 1),
        ("u32", 0, "-", 1),
        ("u32", 4_294_967_295, "*", 2),
    ] {
        expect_trap(ty, lhs, op, rhs, 101);
    }
    expect_exit("fn main() -> i32 { let x = -2147483648; return -x }", 101);
}

#[test]
fn division_and_remainder_by_zero_exit_with_102() {
    for ty in ["i32", "u32"] {
        for op in ["/", "%"] {
            expect_trap(ty, 42, op, 0, 102);
        }
    }
}

#[test]
fn all_examples_have_their_documented_exit_codes() {
    for (source, code) in [
        (include_str!("../examples/main.rakit"), 30),
        (include_str!("../examples/factorial.rakit"), 120),
        (include_str!("../examples/counter.rakit"), 0),
        (include_str!("../examples/ownership.rakit"), 32),
    ] {
        expect_exit(source, code);
    }
}

#[test]
fn long_function_names_with_identical_prefixes_remain_distinct() {
    let prefix = "x".repeat(4096);
    let source = format!(
        "fn {prefix}A() -> i32 {{ return 1 }}
         fn {prefix}B() -> i32 {{ return 3 }}
         fn main() -> i32 {{ return {prefix}B() - {prefix}A() }}"
    );
    expect_exit(&source, 2);
}

#[test]
fn fallthrough_skips_the_unselected_branch_and_preserves_evaluation_order() {
    expect_exit(
        "fn main() -> i32 {
            if true { let a = 1 } else { return 7 }
            return 2
        }",
        2,
    );
    expect_exit(
        "fn main() -> i32 { return (1 / 0) + (2147483647 + 1) }",
        102,
    );
}

#[test]
fn copying_a_mutable_scalar_takes_its_current_value() {
    expect_exit(
        "fn main() -> i32 {
            var x = 1
            let y = x
            x = 2
            if x != 2 { return 0 }
            return y
        }",
        1,
    );
}

#[test]
fn break_and_continue_target_the_innermost_loop() {
    expect_exit(
        "fn main() -> i32 {
            var total = 0
            var i = 0
            while i < 3 {
                i = i + 1
                var j = 0
                while j < 6 {
                    j = j + 1
                    if j == 2 { continue }
                    if j == 4 { break }
                    total = total + i * j
                }
            }
            return total
        }",
        24,
    );
}

#[test]
fn a_loop_can_update_every_array_element_by_index() {
    expect_exit(
        "fn main() -> i32 {
            var a: [i32; 3] = [2, 4, 8]
            var i = 0
            while i < a.len {
                a[i] = a[i] * 2 + i
                i = i + 1
            }
            if a.len != 3 { return 1 }
            if a[0] != 4 { return 2 }
            if a[1] != 9 { return 3 }
            return a[2]
        }",
        18,
    );
}

#[test]
fn standalone_calls_update_the_caller_and_release_temporary_borrows() {
    expect_exit(
        "fn inc(p: &mut i32) -> i32 {
            *p = *p + 1
            return *p
        }
        fn main() -> i32 {
            var n = 2
            inc(&mut n)
            let result = inc(&mut n)
            return result * 10 + n
        }",
        44,
    );
}

#[test]
fn borrowed_arrays_support_indexing_and_length_without_copying() {
    expect_exit(
        "fn reverse(a: &mut [i32; 3]) -> i32 {
            let last = a.len - 1
            let first = a[0]
            a[0] = a[last]
            a[last] = first
            return a[0]
        }
        fn digits(a: &[i32; 3]) -> i32 {
            var i = 0
            var n = 0
            while i < a.len {
                n = n * 10 + a[i]
                i = i + 1
            }
            return n
        }
        fn main() -> i32 {
            var a: [i32; 3] = [3, 2, 1]
            reverse(&mut a)
            return digits(&a)
        }",
        123,
    );
}

#[test]
fn borrowing_an_array_element_targets_only_that_element() {
    expect_exit(
        "fn bump(p: &mut i32) -> i32 {
            *p = *p + 5
            return *p
        }
        fn read(p: &i32) -> i32 { return *p }
        fn main() -> i32 {
            var a: [i32; 3] = [1, 2, 3]
            let index = a.len - 2
            bump(&mut a[index])
            return a[0] * 100 + read(&a[1]) * 10 + a[2]
        }",
        173,
    );
}

#[test]
fn leaving_a_block_releases_named_shared_and_mutable_borrows() {
    expect_exit(
        "fn main() -> i32 {
            var n = 10
            {
                let r = &n
                if *r != 10 { return 1 }
            }
            {
                let w = &mut n;
                *w = *w + 2
            }
            n = n * 3
            return n
        }",
        36,
    );
}

#[test]
fn six_arguments_preserve_mixed_scalar_and_reference_widths() {
    expect_exit(
        "fn update(limit: &u32, x: i32, src: &[i32; 3], y: i32,
                   out: &mut i32, dst: &mut [i32; 3]) -> i32 {
            if *limit != 4294967295 { return 0 }
            *out = *out + src[x]
            dst[y] = *out + src[y]
            return dst[y]
        }
        fn main() -> i32 {
            let max: u32 = 4294967295
            let src: [i32; 3] = [3, 5, 7]
            var out = 10
            var dst: [i32; 3] = [1, 2, 3]
            let result = update(&max, 1, &src, 2, &mut out, &mut dst)
            if result != 22 { return 1 }
            return out * 10 + dst[2]
        }",
        172,
    );
}

#[test]
fn reading_a_negative_dynamic_index_exits_with_103() {
    expect_exit(
        "fn read(a: &[i32; 3], i: i32) -> i32 { return a[i] }
        fn main() -> i32 {
            let a: [i32; 3] = [1, 2, 3]
            return read(&a, -1)
        }",
        103,
    );
}

#[test]
fn writing_a_large_dynamic_index_exits_with_103() {
    expect_exit(
        "fn store(i: i32) -> i32 {
            var a: [i32; 3] = [1, 2, 3]
            a[i] = 9
            return 0
        }
        fn main() -> i32 { return store(2147483647) }",
        103,
    );
}

#[test]
fn borrowing_one_past_the_last_element_exits_with_103() {
    expect_exit(
        "fn borrow(i: i32) -> i32 {
            var a: [i32; 3] = [1, 2, 3]
            let p = &mut a[i]
            return 0
        }
        fn main() -> i32 { return borrow(3) }",
        103,
    );
}

#[test]
fn calls_can_mutate_later_operands_without_changing_earlier_values() {
    expect_exit(
        "fn set(p: &mut i32) -> i32 { *p = 40 return 1 }
        fn first(a: i32, b: i32) -> i32 { return a * 2 + b }
        fn main() -> i32 {
            var n = 5
            let value = first(n, set(&mut n))
            return n + value
        }",
        51,
    );
}

#[test]
fn unsigned_indices_and_boolean_elements_preserve_their_types() {
    expect_exit(
        "fn flip(b: &mut bool) -> bool { *b = !*b return *b }
        fn main() -> i32 {
            var flags = [true, false]
            let index: u32 = 1
            if flip(&mut flags[index]) == flags[0] { return 8 }
            return 3
        }",
        8,
    );
    expect_exit(
        "fn main() -> i32 {
            let flags = [true, false]
            let index: u32 = 4294967295
            if flags[index] { return 1 }
            return 0
        }",
        103,
    );
}

#[test]
fn printing_examples_produce_exact_output() {
    expect_program(
        include_str!("../examples/readings.rakit"),
        0,
        "Adjusted total\n42\n",
    );
    expect_program(
        include_str!("../examples/hello.rakit"),
        0,
        "Hello, Rakit!\n",
    );
}

#[test]
fn output_formats_full_width_values_and_escaped_utf8() {
    expect_program(
        r#"fn main() -> i32 {
            io.println("Hello, \"Rakit\"! // λ\t\\")
            io.println("")
            io.println("\0a\r\nb")
            io.println(0)
            io.println(-2147483648)
            io.println(2147483647)
            let high: u32 = 4294967295
            io.println(high)
            io.println(high > 1)
            io.println(!true)
            return 0
        }"#, 0, "Hello, \"Rakit\"! // λ\t\\\n\n\0a\r\nb\n0\n-2147483648\n2147483647\n4294967295\ntrue\nfalse\n");
}

#[test]
fn output_does_not_change_the_callers_slots_or_control_flow() {
    expect_program(
        "fn trace(x: i32) -> i32 {
        io.println(x)
        return x + 1
    }
    fn main() -> i32 {
        var i = -2
        while i < 2 { i = trace(i) }
        return i
    }",
        2,
        "-2\n-1\n0\n1\n",
    );
}
