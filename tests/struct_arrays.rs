mod common;
#[path = "common/native.rs"]
mod native;

use native::{expect_exit, expect_program};
use rakitc::compile;

fn reject(source: &str, reason: &str) {
    let err = compile(source).unwrap_err();
    assert!(
        err.message.contains(reason),
        "expected {reason:?}, got {err}\n{source}"
    );
    assert!(source.get(err.span.start..err.span.end).is_some());
}

#[test]
fn padded_elements_survive_whole_array_moves_and_fixed_reference_calls() {
    expect_program(
        "struct Item { tag: u8, value: i32, extra: u16 }
        fn value(item: &Item) -> i32 { return item.value }
        fn sum(items: &[Item; 3]) -> i32 {
            var total = 0
            var i = 0
            while i < items.len {
                total = total + value(&items[i])
                i = i + 1
            }
            return total
        }
        fn main() -> i32 {
            let first = Item { tag: 255, value: 7, extra: 42 }
            let original: [Item; 3] = [
                first,
                Item { value: -5, extra: 65535, tag: 0 },
                Item { tag: 2, value: 40, extra: 3 }
            ]
            let moved = original
            io.println(size_of(Item))
            io.println(align_of(Item))
            io.println(offset_of(Item, extra))
            io.println(moved[0].tag)
            io.println(moved[1].extra)
            io.println(moved[2].extra)
            return sum(&moved)
        }",
        42,
        "12\n4\n8\n255\n65535\n3\n",
    );
}

#[test]
fn packed_slices_apply_the_odd_byte_stride_at_every_reborrow() {
    expect_program(
        "packed struct Entry { tag: u8, value: u64, count: u16 }
        fn bump(v: &mut u64) -> i32 { *v = *v + 1 return 0 }
        fn mark(e: &mut Entry) -> i32 { e.tag = 9 return 0 }
        fn edit(xs: &mut [Entry]) -> i32 {
            let tail = &mut xs[1..]
            bump(&mut tail[0].value)
            mark(&mut tail[1])
            tail[1].count = 65535
            return tail.len
        }
        fn update(xs: &mut [Entry; 5]) -> i32 {
            return edit(&mut xs[1..4])
        }
        fn show(xs: &[Entry]) -> i32 {
            var i = 0
            while i < xs.len {
                io.println(xs[i].value)
                i = i + 1
            }
            return xs.len
        }
        fn main() -> i32 {
            let seed = Entry { tag: 1, value: 4294967296, count: 23 }
            var data = [seed; 5]
            if size_of(Entry) != 11 { return 1 }
            if update(&mut data) != 2 { return 2 }
            if data[2].tag != 1 { return 3 }
            if data[3].tag != 9 { return 4 }
            if data[3].count != 65535 { return 5 }
            if data[4].count != 23 { return 6 }
            return show(&data[1..4])
        }",
        3,
        "4294967296\n4294967297\n4294967296\n",
    );
}

#[test]
fn repeat_initializer_and_assignment_indices_evaluate_once_in_source_order() {
    expect_program(
        "struct Item { x: i32 }
        fn next(n: &mut i32) -> i32 { *n = *n + 1 return *n }
        fn main() -> i32 {
            var calls = 0
            var items = [Item { x: next(&mut calls) }; 4]
            items[next(&mut calls)] = Item { x: next(&mut calls) }
            let replacement = Item { x: 99 }
            items[0] = replacement
            items[1].x = 55
            io.println(items[0].x)
            io.println(items[1].x)
            io.println(items[2].x)
            io.println(items[3].x)
            return calls
        }",
        3,
        "99\n55\n3\n1\n",
    );
}

#[test]
fn replacements_through_a_slice_preserve_surrounding_elements() {
    expect_exit(
        "packed struct Pair { key: u8, count: i16 }
        fn replace(xs: &mut [Pair]) -> i32 {
            let p = Pair { key: 9, count: -300 }
            xs[0] = p
            xs[1] = Pair { key: 7, count: 342 }
            return (xs[0].count + xs[1].count) as i32
        }
        fn main() -> i32 {
            var xs: [Pair; 4] = [Pair { key: 1, count: 2 }; 4]
            let result = replace(&mut xs[1..3])
            if xs[0].count != 2 { return 1 }
            if xs[1].key != 9 { return 2 }
            if xs[2].key != 7 { return 3 }
            if xs[3].count != 2 { return 4 }
            return result
        }",
        42,
    );
}

#[test]
fn deferred_field_borrows_end_with_each_loop_iteration() {
    expect_exit(
        "struct Item { x: i32 }
        fn bump(v: &mut i32) -> i32 { *v = *v + 1 return 0 }
        fn main() -> i32 {
            var a = [Item { x: 2 }; 3]
            var i = 0
            while i < a.len {
                defer bump(&mut a[i].x)
                i = i + 1
                if i == 1 { continue }
                break
            }
            return a[0].x * 10 + a[1].x + a[2].x
        }",
        35,
    );
}

#[test]
fn named_initializers_and_replacements_move_exactly_once() {
    for (body, reason) in [
        ("let a = [item, item]", "moved struct"),
        ("let a = [item; 2] let n = item.x", "moved struct"),
        (
            "var a = [Item { x: 0 }] a[0] = item item.x = 1",
            "moved struct",
        ),
        ("let a = [item] let b = a let n = a[0].x", "moved array"),
        ("if true { let a = [item] } let n = item.x", "moved struct"),
        ("while false { let a = [item; 2] }", "outer struct"),
        ("let p = &item let a = [item]", "shared binding"),
    ] {
        reject(
            &format!(
                "struct Item {{ x: i32 }} fn main() -> i32 {{
                var item = Item {{ x: 7 }} {body} return 0
            }}"
            ),
            reason,
        );
    }
}

#[test]
fn indexed_loans_cover_the_original_owner_until_scope_exit() {
    for (body, reason) in [
        ("let r = &a[0] a[1].x = 0", "shared binding"),
        ("let r = &a[0].x a[1] = Item { x: 0 }", "shared binding"),
        ("let r = &mut a[0] let x = a[1].x", "exclusive borrow"),
        ("let r = &mut a[0].x let b = a", "exclusive borrow"),
        ("defer bump(&mut a[0].x) let r = &a[1]", "exclusive borrow"),
        (
            "let s = &mut a[..] let r = &mut s[0] s[1].x = 0",
            "exclusive borrow",
        ),
    ] {
        reject(
            &format!(
                "struct Item {{ x: i32 }}
                fn bump(v: &mut i32) -> i32 {{ *v = *v + 1 return 0 }}
                fn main() -> i32 {{ var a = [Item {{ x: 1 }}; 2] {body} return 0 }}"
            ),
            reason,
        );
    }
}

#[test]
fn same_layout_does_not_make_distinct_types_interchangeable() {
    let mismatch = "expected Item, found Other";
    for (body, reason) in [
        ("let a = [Item { x: 1 }, Other { x: 2 }]", mismatch),
        ("let a: [Item; 2] = [Other { x: 1 }; 2]", mismatch),
        ("var a = [Item { x: 1 }] a[0] = Other { x: 2 }", mismatch),
        (
            "let a = [Other { x: 1 }] use_items(&a[..])",
            "expected &[Item], found &[Other]",
        ),
        (
            "let a = [Other { x: 1 }] use_fixed(&a)",
            "expected &[Item; 1], found &[Other; 1]",
        ),
    ] {
        let source = format!(
            "struct Item {{ x: i32 }} struct Other {{ x: i32 }}
             fn use_items(a: &[Item]) -> i32 {{ return a.len }}
             fn use_fixed(a: &[Item; 1]) -> i32 {{ return a.len }}
             fn main() -> i32 {{ {body} return 0 }}"
        );
        reject(&source, reason);
    }
}

#[test]
fn indexed_structs_cannot_be_moved_out_or_modified_through_shared_storage() {
    for (body, reason) in [
        (
            "let a = [Item { x: 1 }] let moved = a[0]",
            "cannot move a struct out",
        ),
        (
            "var a = [Item { x: 1 }; 2] a[0] = a[1]",
            "cannot move a struct out",
        ),
        (
            "let a = [Item { x: 1 }] let s = &a[..] let b = [s[0]; 2]",
            "cannot move a struct out",
        ),
        ("let a = [Item { x: 1 }] a[0].x = 2", "immutable array"),
        (
            "var a = [Item { x: 1 }] let s = &a[..] s[0] = Item { x: 2 }",
            "shared slice",
        ),
    ] {
        reject(
            &format!("struct Item {{ x: i32 }} fn main() -> i32 {{ {body} return 0 }}"),
            reason,
        );
    }
}

#[test]
fn bounds_are_checked_before_field_access_borrow_or_replacement() {
    for body in [
        "let n = a[i].x",
        "let p = &mut a[i]",
        "let p = &a[i].x",
        "a[i].x = 5",
        "a[i] = Item { x: 5 }",
    ] {
        let source = format!(
            "struct Item {{ x: i32 }}
             fn probe(a: &mut [Item], i: i32) -> i32 {{ {body} return 0 }}
             fn main() -> i32 {{
                var a = [Item {{ x: 1 }}; 3]
                return probe(&mut a[1..2], 1)
             }}"
        );
        expect_exit(&source, 103);
    }
    reject(
        "struct Item { x: i32 } fn main() -> i32 {
            let a = [Item { x: 1 }; 2] return a[2].x
        }",
        "out of bounds",
    );
}

#[test]
fn aggregate_sizes_and_visibility_are_checked_for_struct_sequences() {
    reject(
        "struct Large { a: i64, b: i64, c: i64 }
         fn main() -> i32 {
            let a = [Large { a: 0, b: 0, c: 0 }; 65536]
            return a.len
         }",
        "stack frame exceeds",
    );
    for ty in ["&[Item; 2]", "&mut [Item]"] {
        reject(
            &format!(
                "struct Item {{ x: i32 }} pub fn f(a: {ty}) -> i32 {{ return a.len }}
                      fn main() -> i32 {{ return 0 }}"
            ),
            "private struct",
        );
    }
}
