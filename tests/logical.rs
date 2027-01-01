mod common;
#[path = "common/native.rs"]
mod native;

use native::{expect_exit, expect_program};
use rakitc::compile;

fn reject(source: &str, reason: &str) {
    let error = compile(source).unwrap_err();
    assert!(
        error.message.contains(reason),
        "expected {reason:?}, got {error}\n{source}"
    );
    assert!(source.get(error.span.start..error.span.end).is_some());
}

#[test]
fn precedence_keeps_comparisons_inside_conjunctions_and_disjunctions() {
    expect_program(
        "fn main() -> i32 {
            let flags = [true || false && false, false && true == false]
            io.println(flags[0])
            io.println(flags[1])
            io.println((true || false) && false)
            io.println(!false && 3 & 1 == 1 && 1 < 2 == true || false)
            return 0
        }",
        0,
        "true\nfalse\nfalse\ntrue\n",
    );
}

#[test]
fn operands_run_once_in_order_and_only_when_needed() {
    expect_program(
        "fn mark(id: i32, value: bool) -> bool { io.println(id) return value }
         fn main() -> i32 {
            var flag = mark(1, false) && mark(2, true)
            io.println(flag)
            flag = mark(3, true) || mark(4, false)
            io.println(flag)
            let result = flag && mark(5, false) || mark(6, true)
            io.println(mark(7, result && !flag))
            io.println(result)
            return 0
        }",
        0,
        "1\nfalse\n3\ntrue\n5\n6\n7\nfalse\ntrue\n",
    );
}

#[test]
fn imported_names_resolve_inside_both_operands() {
    expect_exit(
        "import std.ascii as chars
         const VALID: bool = chars.LF == 10 && chars.SPACE == 32
         fn main() -> i32 {
            if VALID && (chars.is_alpha(49) || chars.is_digit(49)) { return 42 }
            return 1
         }",
        42,
    );
}

#[test]
fn guards_skip_invalid_indices_and_arithmetic_but_evaluated_operands_still_trap() {
    expect_exit(
        "fn main() -> i32 {
            let data = [10, 14, 18]
            var i = 0
            var sum = 0
            while i < data.len && data[i] > 0 {
                sum = sum + data[i]
                i = i + 1
            }
            if i == data.len || 1 / (data.len - i) > 0 { return sum }
            return 1
        }",
        42,
    );
    for expr in ["true && 1 / 0 == 0", "false || 1 / 0 == 0"] {
        expect_exit(
            &format!("fn main() -> i32 {{ let b = {expr} return 0 }}"),
            102,
        );
    }
}

#[test]
fn constants_skip_value_traps_even_inside_nested_operands() {
    let source = "
        const A: bool = OFF && 1 / 0 == 0
        const B: bool = !OFF || (true && 2147483647 + 1 > 0)
        const C: bool = OFF && (false || (1 << 32) > 0)
        const D: bool = true || (256 as u8) == 0
        const OFF: bool = false
        const RESULT: bool = A || B && !C && D
        fn main() -> i32 { io.println(RESULT) return 0 }
    ";
    let ir = compile(source).unwrap().ir();
    assert!(ir.contains("%0: bool = const true\n  println %0"), "{ir}");
    for (expr, reason) in [
        ("true && 1 / 0 == 0", "by zero"),
        ("false || 2147483647 + 1 > 0", "overflow"),
        ("true && 1 << 32 > 0", "shift count"),
        ("false || (256 as u8) == 0", "does not fit"),
    ] {
        reject(
            &format!("const X: bool = {expr} fn main() -> i32 {{ return 0 }}"),
            reason,
        );
    }
}

#[test]
fn constants_still_check_types_names_and_dependencies_in_skipped_operands() {
    for (expr, reason) in [
        ("true || 1", "expected bool"),
        ("false && (1 / 0 == true)", "expected bool"),
        ("true || (true as i32) > 0", "integer types"),
        ("false && 2147483648 > 0", "does not fit"),
        ("true || MISSING", "unknown constant"),
        ("false && main() == 0", "function calls"),
        ("true || X", "cyclic constant"),
    ] {
        reject(
            &format!("const X: bool = {expr} fn main() -> i32 {{ return 0 }}"),
            reason,
        );
    }
}

#[test]
fn logical_operands_require_booleans_and_valid_borrows_on_both_paths() {
    for (body, reason) in [
        ("let a = 1 && false", "expected bool"),
        ("let a = true || 1", "expected bool"),
        ("let a = false && missing()", "unknown function"),
        ("let a: i32 = true || false", "expected i32"),
        ("if false {} else if 1 {}", "expected bool"),
        (
            "var n = 0 let p = &mut n let a = true || n == 0",
            "exclusive borrow",
        ),
    ] {
        reject(&format!("fn main() -> i32 {{ {body} return 0 }}"), reason);
    }
}

#[test]
fn else_if_evaluates_only_reached_guards_and_runs_only_the_selected_cleanup() {
    expect_program(
        "fn match_id(id: i32, n: i32) -> bool { io.println(id) return id == n }
         fn choose(n: i32) -> i32 {
            defer io.println(9)
            if n == 0 { return 10 }
            else if match_id(1, n) { defer io.println(5) return 11 }
            else if match_id(2, n) { defer io.println(6) return 12 }
            else { defer io.println(7) return 13 }
         }
         fn main() -> i32 {
            io.println(choose(0))
            io.println(choose(1))
            io.println(choose(2))
            io.println(choose(3))
            return 0
         }",
        0,
        "9\n10\n1\n5\n9\n11\n1\n2\n6\n9\n12\n1\n2\n7\n9\n13\n",
    );
}

#[test]
fn else_if_loans_end_at_the_branch_and_moves_join_on_fallthrough() {
    expect_exit(
        "fn bump(p: &mut i32) -> bool { *p = *p + 1 return true }
         fn main() -> i32 {
            var n = 39
            if false { defer bump(&mut n) }
            else if bump(&mut n) && bump(&mut n) { defer bump(&mut n) }
            return n
         }",
        42,
    );
    reject(
        "fn main() -> i32 {
            let data = [42]
            if false {} else if true { let moved = data }
            return data[0]
         }",
        "use of moved array",
    );
}
