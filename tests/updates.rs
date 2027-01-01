mod common;
#[path = "common/native.rs"]
mod native;

use native::{expect_exit, expect_program};
use rakitc::compile;
use std::fmt::Write;

#[test]
fn every_update_operator_accepts_literals_at_the_target_width() {
    let mut source = String::from("fn main() -> i32 {\n");
    let mut case = 0;
    for ty in ["i8", "u8", "i16", "u16", "i32", "u32", "i64", "u64"] {
        for (initial, update) in [
            (35, "+=7"),
            (55, "-=13"),
            (7, "*=6"),
            (126, "/=3"),
            (99, "%=57"),
            (106, "&=63"),
            (34, "|=10"),
            (51, "^=25"),
            (21, "<<=1"),
            (84, ">>=1"),
        ] {
            case += 1;
            writeln!(
                source,
                "{{ var x: {ty} = {initial} x{update} if x != 42 {{ return {case} }} }}"
            )
            .unwrap();
        }
    }
    source.push_str("return 0 }");
    expect_exit(&source, 0);
}

#[test]
fn dereferences_after_expressions_and_signed_operations_keep_their_meaning() {
    expect_program(
        "fn edit(p: &mut i16) -> i32 {
            let n: i16 = 3 * 2
            *p += n * 2
            *p *= 2
            *p -= 6
            return *p as i32
        }
        fn main() -> i32 {
            var x: i16 = 12
            var y: i8 = -31
            y /= 3
            io.println(y)
            y %= 6
            io.println(y)
            y >>= 1
            io.println(y)
            var z: u64 = 0
            z |= 0x8000000000000000 | 2
            z >>= 1
            io.println(z)
            return edit(&mut x)
        }",
        42,
        "-10\n-4\n-2\n4611686018427387905\n",
    );
}

#[test]
fn fixed_references_and_subslices_update_the_original_elements() {
    expect_exit(
        "fn edit(a: &mut [u8; 4]) -> i32 {
            a[1] <<= 2
            let tail = &mut a[1..3]
            tail[0] |= 2
            tail[1] ^= 0xFF
            return 0
        }
        fn main() -> i32 {
            var a: [u8; 4] = [5, 30, 3, 9]
            a[1] /= 3
            edit(&mut a)
            if a[0] != 5 || a[2] != 252 || a[3] != 9 { return 1 }
            return a[1] as i32
        }",
        42,
    );
}

#[test]
fn packed_field_updates_use_the_record_stride_and_preserve_neighbors() {
    expect_exit(
        "packed struct Item { tag: u8, count: u32 }
         fn scale(p: &mut Item) -> i32 { p.count *= 2 return 0 }
         fn finish(items: &mut [Item]) -> i32 { items[0].count -= 1 return 0 }
         fn main() -> i32 {
            var seed = Item { tag: 5, count: 11 }
            seed.count += 9
            var items = [seed; 3]
            scale(&mut items[1])
            items[1].count += 3
            finish(&mut items[1..])
            if items[0].count != 20 || items[2].count != 20 { return 1 }
            if items[1].tag != 5 || items[2].tag != 5 { return 2 }
            return items[1].count as i32
         }",
        42,
    );
}

#[test]
fn updates_snapshot_the_destination_and_old_value_before_the_rhs() {
    expect_program(
        "struct Entry { value: i32 }
         fn choose(p: &mut i32) -> i32 { io.println(*p) *p = 40 return 1 }
         fn overwrite(p: &mut i32) -> i32 { io.println(*p) *p = 100 return 2 }
         fn bump(p: &mut i32) -> i32 { *p += overwrite(p) return *p }
         fn main() -> i32 {
            var x = 40
            x += overwrite(&mut x)
            if x != 42 { return 1 }
            if bump(&mut x) != 44 { return 2 }
            var a = [Entry { value: 7 }; 2]
            a[choose(&mut a[1].value)].value += overwrite(&mut a[1].value)
            return a[1].value
         }",
        42,
        "40\n42\n7\n40\n",
    );
}

#[test]
fn a_single_bounds_check_precedes_any_rhs_side_effects() {
    let source = "
        fn rhs() -> i32 { io.println(1) return 0 }
        fn main() -> i32 {
            var data = [10]
            let i = data.len
            data[i] /= rhs()
            return 0
        }";
    let ir = compile(source).unwrap().ir();
    assert_eq!(ir.matches("index_checked").count(), 1, "{ir}");
    expect_exit(source, 103);
}

#[test]
fn arithmetic_and_shifts_preserve_the_normal_runtime_traps() {
    for (ty, initial, update, status) in [
        ("u8", "255", "+= 1", 101),
        ("u16", "0", "-= 1", 101),
        ("i8", "64", "*= 2", 101),
        ("i32", "-2147483648", "/= -1", 101),
        ("i64", "-9223372036854775808", "%= -1", 101),
        ("i8", "1", "/= 0", 102),
        ("u32", "1", "%= 0", 102),
        ("u8", "1", "<<= 8", 105),
        ("i16", "1", ">>= -1", 105),
        ("u64", "1", "<<= 0x100000000", 105),
    ] {
        let source = format!("fn main() -> i32 {{ var x: {ty} = {initial} x {update} return 0 }}");
        expect_exit(&source, status);
    }
}

#[test]
fn only_writable_integer_places_can_be_updated() {
    for (body, reason) in [
        ("var x = true x |= false", "integer"),
        ("var a = [true] a[0] ^= false", "integer"),
        ("var x = [1] x += 2", "individual array element"),
        ("var x = Item { n: 1 } x += 2", "struct field"),
        ("var xs = [Item { n: 1 }] xs[0] += 2", "integer"),
        ("let x = 1 x += 1", "immutable"),
        ("var x = 0 let p = &x *p -= 1", "shared reference"),
        ("let a = [1] a[0] *= 2", "immutable array"),
        ("var a = [1] let s = &a[..] s[0] /= 2", "shared slice"),
        ("let x = Item { n: 1 } x.n &= 1", "immutable struct"),
        ("var x = 0 let p = &mut x x <<= 1", "exclusive borrow"),
        ("var a = [1,2] let p = &a[1] a[0] >>= 1", "shared binding"),
        ("var a = [1] let b = a a[0] += 2", "moved array"),
        ("var a = [1] a[1] -= 1", "out of bounds"),
        ("var x: u8 = 0 x += 256", "does not fit in u8"),
        ("var x: i8 = 0 x |= 1 as u8", "expected i8"),
        ("var x: u64 = 0 x <<= 1 as i32", "expected u64"),
        ("var x = 1 x + 1 += 2", "invalid assignment target"),
    ] {
        let source = format!("struct Item {{ n: i32 }} fn main() -> i32 {{ {body} return 0 }}");
        let error = compile(&source).unwrap_err();
        assert!(
            error.message.contains(reason),
            "expected {reason:?}, got {error}\n{body}"
        );
        assert!(source.get(error.span.start..error.span.end).is_some());
    }
}
