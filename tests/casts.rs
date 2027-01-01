mod common;
#[path = "common/native.rs"]
mod native;
use native::{expect_exit, expect_program};
use std::fmt::Write;

// Use a wider domain than any Rakit integer so the mathematical bounds and
// their immediate neighbors are representable, even around i64 and u64.
const TYPES: [(&str, i128, i128); 8] = [
    ("i8", i8::MIN as i128, i8::MAX as i128),
    ("i16", i16::MIN as i128, i16::MAX as i128),
    ("i32", i32::MIN as i128, i32::MAX as i128),
    ("i64", i64::MIN as i128, i64::MAX as i128),
    ("u8", 0, u8::MAX as i128),
    ("u16", 0, u16::MAX as i128),
    ("u32", 0, u32::MAX as i128),
    ("u64", 0, u64::MAX as i128),
];

#[test]
fn casts_cannot_convert_booleans_or_borrowed_storage() {
    for statement in [
        "let n = true as i32",
        "let flag = 1 as bool",
        "let x = 10 let ptr = &x let n = ptr as u64",
        "let bytes = [1, 2] let n = bytes as i32",
    ] {
        let source = format!("fn main() -> i32 {{ {statement} return 0 }}");
        assert!(rakitc::compile(&source).is_err(), "Accepted {source}");
    }
}

#[test]
fn an_ordinary_literal_cast_is_checked_at_run_time() {
    let source = "fn main() -> i32 { io.println(256 as u8) return 0 }";
    rakitc::compile(source).unwrap();
    expect_exit(source, 106);
}

#[test]
fn every_integer_pair_preserves_both_ends_of_its_shared_range() {
    let mut functions = String::new();
    let mut main = String::from("fn main() -> i32 {\n");
    let mut output = String::new();
    for (from, from_min, from_max) in TYPES {
        for (to, to_min, to_max) in TYPES {
            let convert = format!("convert_{from}_{to}");
            writeln!(
                functions,
                "fn {convert}(x: {from}) -> {to} {{ return x as {to} }}"
            )
            .unwrap();
            for n in [from_min.max(to_min), from_max.min(to_max)] {
                writeln!(main, "    io.println({convert}({n}))").unwrap();
                writeln!(output, "{n}").unwrap();
            }
        }
    }
    main.push_str("    return 0\n}");
    expect_program(&(functions + &main), 0, &output);
}

#[test]
fn every_reachable_out_of_range_neighbor_traps() {
    for (from, from_min, from_max) in TYPES {
        for (to, to_min, to_max) in TYPES {
            for n in [to_min - 1, to_max + 1] {
                if (from_min..=from_max).contains(&n) {
                    let source = format!(
                        "fn convert(x: {from}) -> {to} {{ return x as {to} }}
                         fn main() -> i32 {{ io.println(convert({n})) return 0 }}"
                    );
                    expect_exit(&source, 106);
                }
            }
        }
    }
}

#[test]
fn a_large_unsigned_source_cannot_pass_as_a_negative_signed_result() {
    expect_exit(
        "fn main() -> i32 {
            let all: u64 = 18446744073709551615
            io.println(all as i8)
            return 0
        }",
        106,
    );
}

#[test]
fn chained_casts_check_intermediate_types_before_the_final_result() {
    expect_exit("fn main() -> i32 { return 256 as u8 as i32 }", 106);
    expect_program(
        "fn main() -> i32 {
            let x: i16 = -128
            io.println(x as i8 as i64)
            return 0
        }",
        0,
        "-128\n",
    );
}

#[test]
fn a_cast_evaluates_its_operand_once() {
    expect_program(
        "fn next(x: &mut i32) -> i32 { *x = *x + 1 return *x }
         fn main() -> i32 {
            var x = 40
            io.println(next(&mut x) as u8)
            io.println(x)
            return 0
        }",
        0,
        "41\n41\n",
    );
}

#[test]
fn casts_pass_full_width_values_across_module_boundaries() {
    expect_program(
        "import std.math
         import std.bits
         fn main() -> i32 {
            let n = math.magnitude(-2147483648) as u64
            io.println(n)
            io.println(bits.count_ones(n) as u8)
            return 0
         }",
        0,
        "2147483648\n1\n",
    );
}
