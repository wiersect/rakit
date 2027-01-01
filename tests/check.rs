use rakitc::compile;

fn rejects(source: &str, reason: &str) {
    let error = compile(source).unwrap_err();
    assert!(
        error.message.contains(reason),
        "expected '{reason}' for {source}, got {error}"
    );
    assert!(source.get(error.span.start..error.span.end).is_some());
}

#[test]
fn every_program_has_one_well_typed_entry_point() {
    rejects("", "missing entry point");
    rejects("fn main(i: i32) -> i32 { return i }", "entry point must be");
    rejects("fn main() -> bool { return true }", "entry point must be");
    rejects(
        "fn main() -> i32 { return 1 } fn main() -> i32 { return 2 }",
        "duplicate function",
    );
}

#[test]
fn branches_are_checked_for_scope_and_return_paths() {
    rejects("fn main() -> i32 { if true { return 9 } }", "on every path");
    rejects("fn main() -> i32 { return 1 return 2 }", "unreachable");
    rejects(
        "fn main() -> i32 { if true { return 1 } else { return 2 } return 3 }",
        "unreachable",
    );
    rejects(
        "fn main() -> i32 { if true { let x = 1 } return x }",
        "unknown binding 'x'",
    );
    rejects("fn main() -> i32 { let x = x return x }", "unknown binding");
    rejects(
        "fn main() -> i32 { let x = 0 if false { let x = 1 } return x }",
        "duplicate binding",
    );
    compile("fn main() -> i32 { if true { let x = 1 return x } else { let x = 2 return x } }")
        .unwrap();
}

#[test]
fn argument_types_and_signatures_are_checked_even_for_unused_functions() {
    let main = "fn main() -> i32 { return 0 }";
    for (function, reason) in [
        (
            "fn f(a: i32, a: bool) -> i32 { return a }",
            "duplicate binding",
        ),
        (
            "fn f(a:i32,b:i32,c:i32,d:i32,e:i32,f:i32,g:i32) -> i32 { return a }",
            "at most six",
        ),
        ("fn f() -> i32 { return absent() }", "unknown function"),
        (
            "fn f() -> i32 { return main(3) }",
            "wrong number of arguments",
        ),
        (
            "fn f(x: bool) -> i32 { return f(1) }",
            "expected bool, found i32",
        ),
        (
            "fn f(x: bool) -> i32 { let x = true return 1 }",
            "duplicate binding",
        ),
    ] {
        rejects(&format!("{main} {function}"), reason);
    }
}

#[test]
fn typed_literals_flow_from_both_sides_and_across_calls() {
    let program = compile(
        "fn main() -> i32 {
            let high = max()
            let low = 4294967295 - high
            if 1 + 2147483647 <= high - low { return 0 }
            return 1
        }
        fn max() -> u32 { return 4294967295 }",
    )
    .unwrap();
    let ir = program.ir();
    assert!(ir.contains("u32 = const 4294967295"));
    assert!(ir.contains("u32 = Sub"));
    assert!(ir.contains("bool = Le"));
}

#[test]
fn no_silent_boolean_or_integer_conversions() {
    for (body, reason) in [
        ("let x: i32 = 2147483648", "does not fit in i32"),
        ("let x = -2147483649", "does not fit in i32"),
        ("let x: u32 = 4294967296", "does not fit in u32"),
        ("let x: u32 = -1", "expected u32, found i32"),
        (
            "let x: i32 = 1 let y: u32 = 1 let bad = x + y",
            "expected i32, found u32",
        ),
        ("let n: u32 = 3 let x = -n", "expected i32, found u32"),
        ("if 1 { return 0 }", "expected bool, found i32"),
        ("let bad = true < false", "requires integer operands"),
        ("let x = !1", "expected bool, found i32"),
        ("let x = add.wrap(true, false)", "requires integer operands"),
    ] {
        rejects(&format!("fn main() -> i32 {{ {body} return 0 }}"), reason);
    }
}

#[test]
fn source_locations_are_one_based_even_at_eof() {
    let source = "// a comment\r\nfn main() -> i32 {\r\n    return missing\r\n}";
    let error = compile(source).unwrap_err();
    assert_eq!(
        error.render("bad.rakit", source),
        "bad.rakit:3:12: error: unknown binding 'missing'\n3 |     return missing\n  |            ^^^^^^^"
    );
    let source = "fn main() -> i32 {\n";
    let error = compile(source).unwrap_err();
    assert!(error
        .render("bad.rakit", source)
        .contains("bad.rakit:2:1: error:"));
}

fn reject_body(body: &str, reason: &str) {
    rejects(&format!("fn main() -> i32 {{ {body} return 0 }}"), reason);
}

#[test]
fn mutation_and_loop_controls_require_valid_targets() {
    for (body, reason) in [
        ("let n = 0 n = 1", "immutable binding"),
        ("var n = 0 n = false", "expected i32, found bool"),
        ("var a = [0] a = [1]", "individual array element"),
        ("let a = [0] a[0] = 1", "immutable array"),
        ("break", "enclosing loop"),
        ("continue", "enclosing loop"),
        ("while 1 { break }", "expected bool, found i32"),
        ("while true { continue break }", "unreachable"),
        ("while true { break return 1 }", "unreachable"),
    ] {
        reject_body(body, reason);
    }
    rejects(
        "fn main() -> i32 { while true { return 42 } }",
        "on every path",
    );
}

#[test]
fn arrays_check_shape_element_type_and_index() {
    for (body, reason) in [
        ("var a: [i32; 2] = [1]", "expected 2 array elements"),
        ("let a: [i32; 2] = [1, false]", "expected i32, found bool"),
        ("let a = [[1]]", "array literal must initialize a binding"),
        ("var a = [false] a[0] = 1", "expected bool, found i32"),
        ("let a = [1] let n = a[true]", "index must be i32 or u32"),
        ("let a = [1] let n = a[1]", "out of bounds"),
        ("var a = [1, 2] a[-1] = 5", "out of bounds"),
        ("var a = [1] let p = &mut a[1]", "out of bounds"),
        ("let n = 1 let x = n.len", ".len requires an array"),
        ("let n = 1 let x = n[0]", "indexing requires an array"),
    ] {
        reject_body(body, reason);
    }
    rejects(
        "fn f(x: [i32; 2]) -> i32 { return x[0] } fn main() -> i32 { return 0 }",
        "pass an array by reference",
    );
    rejects(
        "fn f(x: &[i32; 2]) -> i32 { return x[0] } fn main() -> i32 { let a = [1] return f(&a) }",
        "expected &[i32; 2], found &[i32; 1]",
    );
}

#[test]
fn references_require_live_named_storage_and_cannot_escape() {
    for (body, reason) in [
        ("let p = &1", "borrow a named binding"),
        ("let n = 2 let p = &mut n", "mutably borrow immutable"),
        ("var n = 2 var p = &mut n", "use let"),
        ("let x = 1 let p = &x let q = &p", "another reference"),
        (
            "var n = 1 let p = &mut n let q = p",
            "references cannot be copied",
        ),
        ("let p = 0 *p = 1", "scalar reference"),
        ("let n = 1 let p = &n *p = 2", "shared reference"),
        ("let a = [0] let p = &a p[0] = 2", "shared array reference"),
    ] {
        reject_body(body, reason);
    }
    rejects(
        "fn bad() -> &i32 { let n = 0 return &n } fn main() -> i32 { return 0 }",
        "cannot escape",
    );
}

#[test]
fn access_is_exclusive_for_the_full_borrow_scope() {
    for (body, reason) in [
        ("var x = 0 let a = &x let b = &mut x", "shared binding"),
        ("var x = 0 let a = &x x = 1", "shared binding"),
        ("var x = 0 let a = &mut x let b = &x", "exclusive borrow"),
        (
            "var x = 0 let a = &mut x let b = &mut x",
            "exclusive borrow",
        ),
        ("var x = 0 let a = &mut x let b = x", "exclusive borrow"),
        ("var x = 0 let a = &mut x *a = 1 x = 1", "exclusive borrow"),
        (
            "var x = [1,2] let a = &mut x[0] x[1] = 3",
            "exclusive borrow",
        ),
        (
            "var x = [1,2] let p = &mut x let a = &mut p[0] let b = p[1]",
            "exclusive borrow",
        ),
        ("var x = [1,2] let a = &x[0] let b = x", "shared binding"),
    ] {
        reject_body(body, reason);
    }
}

#[test]
fn overlapping_arguments_are_rejected_even_in_nested_calls() {
    let prelude = "fn f(x: &mut i32, y: &mut i32) -> i32 { return *x + *y }
        fn get(x: &mut i32) -> i32 { return *x }
        fn g(x: &mut i32, n: i32) -> i32 { return *x + n }";
    for call in [
        "f(&mut n, &mut n)",
        "g(&mut n, n)",
        "g(&mut n, get(&mut n))",
        "let p = &mut n f(p, p)",
        "let p = &mut n g(p, *p)",
    ] {
        rejects(
            &format!("{prelude} fn main() -> i32 {{ var n = 1 {call} return 0 }}"),
            "exclusive borrow",
        );
    }
}

#[test]
fn moves_follow_reachable_paths_and_loop_boundaries() {
    for body in [
        "let a = [1] let b = a let n = a.len",
        "let a = [1] if true { let b = a } let x = a[0]",
        "let a = [1] if false { return 0 } else { let b = a } let x = &a",
        "let a = [1] { var b = a b[0] = 42 } let c = a",
    ] {
        reject_body(body, "moved array");
    }
    reject_body("let a = [1] while false { let b = a }", "outer array");
    compile(
        "fn main() -> i32 {
        let a = [1]
        if false { let b = a return b[0] }
        while false { let x = [1] let y = x }
        return a[0]
    }",
    )
    .unwrap();
}

#[test]
fn ir_records_checked_access_and_full_pointer_types() {
    let ir = compile(include_str!("../examples/readings.rakit"))
        .unwrap()
        .ir();
    assert!(ir.contains("&mut i32 = index_checked"));
    assert!(ir.contains("&[i32; 4] = address"));
    assert!(ir.contains("store %"));
    assert!(ir.contains("load %"));
}

#[test]
fn output_is_a_statement_accepting_one_scalar_or_byte_slice() {
    reject_body("io.println()", "expression");
    reject_body("io.println(1, 2)", "expected");
    reject_body("let x = [1, 2] io.println(x)", "expected a scalar");
    reject_body("io.println(\"unterminated)", "unterminated text literal");
    reject_body(r#"io.println("\q")"#, "invalid escape");
    compile(r#"fn main() -> i32 { let s: &[u8] = "text" io.println(s) return 0 }"#).unwrap();
    reject_body(r#"let n: i32 = "text""#, "expected i32, found &[u8]");
    assert!(!compile("fn main() -> i32 { return 0 }")
        .unwrap()
        .assembly()
        .contains("rakit_write"));
}

#[test]
fn integer_literals_cannot_silently_truncate_or_change_signedness() {
    for (expr, reason) in [
        ("let x: i8 = 0xff", "does not fit in i8"),
        ("let x: i8 = -129", "does not fit in i8"),
        ("let x: u8 = 256", "does not fit in u8"),
        ("let x: i16 = -32769", "does not fit in i16"),
        ("let x: u16 = 0x10000", "does not fit in u16"),
        ("let x: i64 = 0x8000000000000000", "does not fit in i64"),
        ("let x: i64 = -9223372036854775809", "does not fit in i64"),
        ("let x: u64 = 0x10000000000000000", "64-bit"),
        ("let x: u8 = 1 let y: u16 = x", "expected u16, found u8"),
        ("let x: i64 = -1 let y: u64 = x", "expected u64, found i64"),
        (
            "let a: u8 = 1 let b: i8 = 2 let c = a | b",
            "expected u8, found i8",
        ),
        ("let x = true ^ false", "requires integer operands"),
        ("let x = ~true", "found bool"),
    ] {
        reject_body(expr, reason);
    }
}

#[test]
fn literal_width_flows_through_bitwise_expressions_and_field_reads() {
    let ir = compile(
        "struct Bits { mask: u64, delta: i8 }
        fn main() -> i32 {
            let bits = Bits { delta: -128, mask: 0xFFFFFFFFFFFFFFFF }
            if 0x8000000000000000 & bits.mask == 0 { return 1 }
            if -128 != bits.delta { return 2 }
            return 0
        }",
    )
    .unwrap()
    .ir();
    assert!(ir.contains("u64 = const 18446744073709551615"));
    assert!(ir.contains("u64 = BitAnd"));
    assert!(ir.contains("i8 = const -128"));
}

fn reject_struct(body: &str, reason: &str) {
    rejects(
        &format!(
            "struct Item {{ x: u8, y: u64 }}
        struct Other {{ x: u8, y: u64 }}
        fn main() -> i32 {{ var a = Item {{ x: 1, y: 2 }} {body} return 0 }}"
        ),
        reason,
    );
}

#[test]
fn structs_have_nominal_types_and_require_complete_initialization() {
    for (body, reason) in [
        ("let b = Item { x: 0 }", "missing field 'y'"),
        ("let b = Item { x: 1, x: 2, y: 3 }", "duplicate initializer"),
        ("let b = Item { x: 0, z: 1 }", "unknown field 'z'"),
        ("let b = Item { x: 256, y: 0 }", "does not fit in u8"),
        ("let b: Other = a", "expected Other, found Item"),
        ("let b: &Other = &a", "expected &Other, found &Item"),
        ("let b = a.z", "unknown field 'z'"),
        ("a.x = a.y", "expected u8, found u64"),
        (
            "let value = offset_of(Item, missing)",
            "unknown field 'missing'",
        ),
        (
            "let value = 1 let q = value.x",
            "field access requires a struct",
        ),
    ] {
        reject_struct(body, reason);
    }
}

#[test]
fn field_borrows_and_struct_moves_protect_the_whole_owner() {
    for (body, reason) in [
        ("let x = &a.x a.y = 99", "shared binding"),
        ("let x = &mut a.x let y = &mut a.y", "exclusive borrow"),
        ("let q = &a q.x = 0", "shared struct reference"),
        ("let q = &mut a let t = &q.x q.y = 1", "shared binding"),
        ("let b = a let q = a.x", "moved struct"),
        ("let p = &a.x let b = a", "shared binding"),
        ("if true { let b = a } let p = &a", "moved struct"),
        ("while false { let b = a }", "outer struct"),
    ] {
        reject_struct(body, reason);
    }
    rejects(
        "struct Item { x: u32 } fn f(a: Item) -> i32 { return 0 } fn main() -> i32 { return 0 }",
        "pass a struct by reference",
    );
}

#[test]
fn reusing_a_mutable_struct_reference_in_one_call_is_rejected() {
    rejects(
        "struct S { field: u8 }
        fn f(a: &mut S, b: &mut S) -> i32 { return 0 }
        fn main() -> i32 { var s = S { field: 1 } let r = &mut s return f(r, r) }",
        "exclusive borrow",
    );
}
