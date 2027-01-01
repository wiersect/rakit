mod common;
#[path = "common/native.rs"]
mod native;

use common::TempDir;
use native::{expect_exit, expect_program};
use rakitc::{ast_file, compile};
use std::fs;

fn reject(source: &str, reason: &str) {
    let error = compile(source).unwrap_err();
    assert!(
        error.message.contains(reason),
        "expected {reason:?}, got {error}\n{source}"
    );
    assert!(source.get(error.span.start..error.span.end).is_some());
}

#[test]
fn untyped_ranges_use_i32_and_exclude_the_end() {
    expect_program(
        "fn main() -> i32 {
            var total = 0
            var trips = 0
            for i in -2..3 {
                trips += 1
                if trips > 5 { return 1 }
                let value: i32 = i
                io.println(value)
                total += value
            }
            for i in 2..2 { return 2 }
            for i in 3..-2 { return 3 }
            let i = 42
            return total + i
        }",
        42,
        "-2\n-1\n0\n1\n2\n",
    );
}

#[test]
fn either_bound_can_supply_the_width_and_reaching_the_maximum_is_safe() {
    for (ty, max) in [
        ("i8", 127),
        ("u8", 255),
        ("i16", 32767),
        ("u16", 65535),
        ("i32", 2147483647),
        ("u32", 4294967295),
        ("i64", 9223372036854775807),
        ("u64", 18446744073709551615u64),
    ] {
        let start = max - 2;
        let source = format!(
            "fn main() -> i32 {{
                let low: {ty} = {start}
                let high: {ty} = {max}
                var trips = 0
                for i in low..{max} {{
                    trips += 1
                    if trips > 2 {{ return 1 }}
                    let value: {ty} = i
                    io.println(value)
                }}
                for i in {start}..high {{
                    trips += 1
                    if trips > 4 {{ return 2 }}
                    let value: {ty} = i
                    io.println(value)
                }}
                if low != {start} || high != {max} {{ return 3 }}
                for i in high..high {{ return 4 }}
                for i in high..0 {{ return 5 }}
                return trips
            }}"
        );
        let expected = format!("{start}\n{}\n", max - 1).repeat(2);
        expect_program(&source, 4, &expected);
    }
}

#[test]
fn bounds_are_captured_once_in_source_order_even_for_empty_ranges() {
    expect_program(
        "fn edge(x: i32) -> i32 { io.println(x) return x }
         fn change(p: &mut i32) -> i32 { *p = 99 return 4 }
         fn main() -> i32 {
            var trips = 0
            for i in edge(2)..edge(5) {
                trips += 1
                if trips > 3 { return 1 }
                io.println(i)
            }
            for i in edge(8)..edge(7) { return 2 }
            var start = 1
            for i in start..change(&mut start) {
                trips += 1
                if trips > 6 { return 3 }
                io.println(i)
            }
            var stop = 2
            for i in 0..stop {
                stop = 0
                trips += 1
                if trips > 8 { return 4 }
                io.println(i)
            }
            return start - trips
         }",
        91,
        "2\n5\n2\n3\n4\n8\n7\n1\n2\n3\n0\n1\n",
    );
}

#[test]
fn nested_loops_clean_each_iteration_before_continue_break_and_return() {
    expect_program(
        "fn main() -> i32 {
            defer io.println(99)
            var trips = 0
            for i in 0..3 {
                defer io.println(10 + i)
                for j in 0..3 {
                    trips += 1
                    if trips > 6 { return 1 }
                    defer io.println(j)
                    if j == 0 { defer io.println(7) continue }
                    if i == 0 { defer io.println(8) break }
                    if i == 1 { defer io.println(9) return 42 }
                }
            }
            return 2
        }",
        42,
        "7\n0\n8\n1\n10\n7\n0\n9\n1\n11\n99\n",
    );
}

#[test]
fn body_borrows_end_before_the_next_iteration_and_inner_moves_are_allowed() {
    expect_exit(
        "fn add(total: &mut i32, n: &i32) -> i32 { *total += *n return 0 }
         fn main() -> i32 {
            var total = 39
            var trips = 0
            for i in 0..3 {
                trips += 1
                if trips > 3 { return 1 }
                let local = [i]
                let moved = local
                if moved[0] != i { return 2 }
                defer add(&mut total, &i)
                continue
            }
            return total
         }",
        42,
    );
}

#[test]
fn slice_indices_and_nested_while_loops_use_their_own_continue_targets() {
    expect_exit(
        "fn update(xs: &mut [i32]) -> i32 {
            var trips = 0
            for i in 0..xs.len {
                trips += 1
                if trips > 3 { return 1 }
                if i == 1 { continue }
                var n = 0
                while n < 2 {
                    n += 1
                    if n == 1 { continue }
                    xs[i] += i
                }
            }
            return 0
         }
         fn main() -> i32 {
            var values = [1, 2, 40]
            if update(&mut values[..]) != 0 { return 1 }
            if values[0] != 1 || values[1] != 2 { return 2 }
            return values[2]
         }",
        42,
    );
}

#[test]
fn endpoints_require_matching_integers_and_the_binder_is_local_and_immutable() {
    for (body, reason) in [
        ("for i in true..false {}", "integer"),
        ("for i in 0..false {}", "integer"),
        ("for i in 0 as i16..2 as u16 {}", "expected i16"),
        ("for i in 0 as u8..256 {}", "does not fit in u8"),
        ("for i in i..2 {}", "unknown binding"),
        ("for i in 1..i {}", "unknown binding"),
        ("for i in 1..2 {} io.println(i)", "unknown binding"),
        ("for i in 1..2 { i += 1 }", "immutable"),
        ("for i in 1..2 { let p = &mut i }", "immutable"),
        ("let i = 1 for i in 1..2 {}", "duplicate binding"),
        ("for i in 1..2 { let i = 1 }", "duplicate binding"),
        ("for i in 1..2 { for i in 1..2 {} }", "duplicate binding"),
        (
            "var x = 3 let p = &mut x for i in 0..x {}",
            "exclusive borrow",
        ),
        (
            "let a = [1] for i in 2..2 { let b = a }",
            "move an outer array",
        ),
    ] {
        reject(&format!("fn main() -> i32 {{ {body} return 0 }}"), reason);
    }
    reject(
        "fn main() -> i32 { for i in 0..5 { return i } }",
        "on every path",
    );
    reject(
        "const LIMIT: i32 = 2 fn main() -> i32 { for LIMIT in 0..LIMIT {} return 0 }",
        "shadow constant",
    );
    reject(
        "import std.math fn main() -> i32 { for math in 0..1 {} return 0 }",
        "module alias",
    );
}

#[test]
fn the_ast_keeps_the_binder_both_bounds_and_the_body_in_order() {
    let dir = TempDir::new();
    let path = dir.0.join("lib.rakit");
    fs::write(
        &path,
        "fn show(xs: &[i32]) -> i32 {
        for i in 1 + 2..xs.len { io.println(xs[i]) }
        return 0
    }",
    )
    .unwrap();
    assert_eq!(
        ast_file(&path).unwrap(),
        "fn show(xs: &[i32]) -> i32
  for i
    binary +
      integer 1
      integer 2
    field len
      name xs
    call io.println
      index
        name xs
        name i
  return
    integer 0
"
    );
}
