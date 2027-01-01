mod common;
#[path = "common/native.rs"]
mod native;

use native::{expect_exit, expect_program};
use rakitc::compile;

fn reject(source: &str, reason: &str) {
    let error = compile(source).unwrap_err();
    assert!(
        error.message.contains(reason),
        "expected {reason:?}, got {error} for {source}"
    );
    assert!(source.get(error.span.start..error.span.end).is_some());
}

#[test]
fn half_open_ranges_have_relative_indices_and_allow_empty_views() {
    expect_program(
        "fn show(xs: &[i16]) -> i32 {
            let n: i32 = xs.len
            io.println(n)
            if n > 0 { io.println(xs[0]) io.println(xs[n - 1]) }
            return n
        }
        fn main() -> i32 {
            let a: [i16; 4] = [-300, 100, -2, 800]
            let middle: &[i16] = &a[1..3]
            show(middle)
            show(&a[..2])
            show(&a[2..])
            show(&a[..])
            show(&a[4..4])
            show(&middle[..0])
            return middle.len
        }",
        2,
        "2\n100\n-2\n2\n-300\n100\n2\n-2\n800\n4\n-300\n800\n0\n0\n",
    );
}

#[test]
fn endpoints_evaluate_left_to_right_once_before_the_borrow() {
    expect_exit(
        "fn next(p: &mut u32) -> u32 {
            *p = *p + 1
            return *p
        }
        fn main() -> i32 {
            var a = [1, 2, 3]
            var index: u32 = 0
            {
                let s = &mut a[next(&mut index)..next(&mut index)]
                if s.len != 1 { return 1 }
                s[0] = 42
            }
            if index != 2 { return 2 }
            return a[1]
        }",
        42,
    );
}

#[test]
fn nested_reborrows_update_the_original_array_at_the_right_stride() {
    expect_program(
        "fn bump(x: &mut u64) -> i32 { *x = *x + 7 return 0 }
        fn change(xs: &mut [u64]) -> i32 {
            {
                let tail: &mut [u64] = &mut xs[1..]
                bump(&mut tail[0])
                tail[1] = tail[0] + 1
            }
            return xs.len
        }
        fn update(a: &mut [u64; 5]) -> i32 {
            return change(&mut a[1..4])
        }
        fn inspect(a: &[u64; 5]) -> i32 {
            let view = &a[1..]
            let pair = &view[1..3]
            io.println(pair[0])
            io.println(pair[1])
            return pair.len
        }
        fn main() -> i32 {
            var a: [u64; 5] = [11, 22, 0x100000000, 44, 55]
            if update(&mut a) != 3 { return 1 }
            if inspect(&a) != 2 { return 2 }
            if a[0] != 11 { return 3 }
            if a[1] != 22 { return 4 }
            if a[4] != 55 { return 5 }
            return 0
        }",
        0,
        "4294967303\n4294967304\n",
    );
}

#[test]
fn calls_use_two_registers_per_slice_and_one_per_scalar_or_fixed_reference() {
    expect_exit(
        "fn copy(n: u8, src: &[u8], pos: &i32, dst: &mut [u8]) -> i32 {
            if src.len != 2 { return 1 }
            if dst.len != 3 { return 2 }
            dst[*pos] = src[1] + n
            return 0
        }
        fn main() -> i32 {
            let a: [u8; 3] = [10, 20, 40]
            var b: [u8; 4] = [0; 4]
            let index = 1
            let code = copy(2, &a[1..], &index, &mut b[1..])
            if code != 0 { return code }
            return b[2] as i32
        }",
        42,
    );
    reject(
        "fn too_many(a: &[u8], b: &[u8], c: &[u8], n: i32) -> i32 { return n }
         fn main() -> i32 { return 0 }",
        "six argument registers",
    );
}

#[test]
fn repeat_evaluates_once_and_initializes_distinct_elements() {
    expect_program(
        "fn next(calls: &mut i32) -> i8 {
            *calls = *calls + 1
            return -3
        }
        fn main() -> i32 {
            var calls = 0
            var xs = [next(&mut calls); 4]
            xs[1] = 7
            let flags = [true; 2]
            if !flags[1] { return 1 }
            let full: [u64; 65536] = [0xFFFFFFFFFFFFFFFF; 65536]
            io.println(xs[0])
            io.println(xs[1])
            io.println(xs[3])
            io.println(full[65535])
            return calls
        }",
        1,
        "-3\n7\n-3\n18446744073709551615\n",
    );
}

#[test]
fn invalid_repeat_counts_and_types_are_rejected() {
    for (binding, reason) in [
        ("let a = [1; 0]", "array length"),
        ("let a = [1; 65537]", "array length"),
        ("let a: [u8; 2] = [1; 3]", "expected 2 array elements"),
        ("let a: [u8; 2] = [256; 2]", "does not fit in u8"),
        ("let a: [bool; 2] = [1; 2]", "expected bool"),
        ("let a = [[1]; 2]", "array literal must initialize"),
    ] {
        reject(
            &format!("fn main() -> i32 {{ {binding} return 0 }}"),
            reason,
        );
    }
}

#[test]
fn slice_bindings_and_arguments_obey_ownership_and_exact_types() {
    let helpers = "
        fn read(xs: &[i32]) -> i32 { return xs.len }
        fn edit(xs: &mut [i32]) -> i32 { return xs.len }
        fn pair(xs: &mut [i32], n: i32) -> i32 { return n }";
    for (body, reason) in [
        ("var view = &a[..]", "use let"),
        ("let view = a[..]", "borrow a range"),
        (
            "let view = &a[..] let copy = view",
            "references cannot be copied",
        ),
        ("let view = &a[..] view[0] = 3", "shared slice"),
        ("let view = &a[..] a[0] = 3", "shared binding"),
        ("let view = &mut a[..1] let x = a[2]", "exclusive borrow"),
        (
            "let view = &mut a[..] let child = &mut view[..1] view[0] = 3",
            "exclusive borrow",
        ),
        (
            "let view = &a[..] let child = &mut view[..]",
            "shared slice",
        ),
        ("let moved = a let view = &a[..]", "moved array"),
        ("read(&a)", "expected &[i32], found &[i32; 3]"),
        ("read(&mut a[..])", "expected &[i32], found &mut [i32]"),
        ("edit(&a[..])", "expected &mut [i32], found &[i32]"),
        (
            "let b: [u32; 2] = [1,2] read(&b[..])",
            "expected &[i32], found &[u32]",
        ),
        ("pair(&mut a[..], a[0])", "exclusive borrow"),
    ] {
        reject(
            &format!("{helpers} fn main() -> i32 {{ var a = [1,2,3] {body} return 0 }}"),
            reason,
        );
    }
    reject(
        "fn bad() -> &[i32] { let a = [1,2] return &a[..] }
         fn main() -> i32 { return 0 }",
        "cannot escape",
    );
}

#[test]
fn impossible_literal_ranges_are_diagnosed_before_execution() {
    for (range, reason) in [
        ("-1..1", "out of bounds"),
        ("2..1", "slice start exceeds"),
        ("..4", "out of bounds"),
        ("4..", "out of bounds"),
        ("0..-1", "slice start exceeds"),
        ("false..2", "must be i32 or u32"),
    ] {
        reject(
            &format!("fn main() -> i32 {{ let a = [1,2,3] let s = &a[{range}] return s.len }}"),
            reason,
        );
    }
}

#[test]
fn dynamic_ranges_and_indices_are_checked_against_the_current_view() {
    // The caller passes a three-element window on a five-element array.
    // Invalid bounds must trap when forming a view, even if it is unused.
    for (start, end) in [(-1, 1), (0, -1), (2, 1), (0, 4)] {
        let source = format!(
            "fn probe(xs: &[i32], lo: i32, hi: i32) -> i32 {{
                let view = &xs[lo..hi]
                return 0
            }}
            fn main() -> i32 {{
                let a = [1, 2, 3, 4, 5]
                return probe(&a[1..4], {start}, {end})
            }}"
        );
        expect_exit(&source, 103);
    }
    for (start, end, index) in [(1, 2, -1), (1, 2, 1), (3, 3, 0)] {
        let source = format!(
            "fn probe(xs: &mut [i32], lo: i32, hi: i32, i: i32) -> i32 {{
                let view = &mut xs[lo..hi]
                view[i] = 7
                return 0
            }}
            fn main() -> i32 {{
                var a = [1, 2, 3, 4, 5]
                return probe(&mut a[1..4], {start}, {end}, {index})
            }}"
        );
        expect_exit(&source, 103);
    }
}
