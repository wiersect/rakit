use rakitc::compile;

fn folded(declarations: &str, ty: &str, expected: &str) {
    let source = format!("{declarations}\nfn main() -> i32 {{ io.println(RESULT) return 0 }}");
    let ir = compile(&source)
        .unwrap_or_else(|e| panic!("{e}\n{source}"))
        .ir();
    assert!(
        ir.contains(&format!("%0: {ty} = const {expected}\n  println %0")),
        "expected a single {ty} constant for {declarations}\n{ir}"
    );
}

// No function references these declarations. They must still be checked.
fn rejects(declarations: &str, reason: &str) {
    let source = format!("{declarations}\nfn main() -> i32 {{ return 0 }}");
    let error = compile(&source).unwrap_err();
    assert!(
        error.message.contains(reason),
        "expected '{reason}', got {error}\n{source}"
    );
    assert!(source.get(error.span.start..error.span.end).is_some());
}

#[test]
fn forward_dependencies_share_values_and_fold_to_one_slot() {
    folded(
        "const RESULT: i32 = LEFT + RIGHT;
         const LEFT: i32 = BASE * 2;
         const RIGHT: i32 = BASE + 3;
         const BASE: i32 = 13;",
        "i32",
        "42",
    );
    folded(
        "const RESULT: i32 = size_of(Header) + align_of(Header) + offset_of(Header, id);
         struct Header { tag: u8, id: u32 }",
        "i32",
        "16",
    );
}

#[test]
fn both_operands_supply_type_hints_in_comparisons() {
    folded(
        "const RESULT: bool = !(0xFFFFFFFFFFFFFFFF > MAX) == (MAX >= 1);
         const MAX: u64 = 18446744073709551615;",
        "bool",
        "true",
    );
    folded(
        "const RESULT: bool = (MIN < 0) != (0 <= MIN);
         const MIN: i64 = -9223372036854775808;",
        "bool",
        "true",
    );
    folded("const RESULT: bool = !true;", "bool", "false");
}

#[test]
fn arithmetic_matches_native_widths_and_signed_division() {
    for (ty, expr, result) in [
        ("i8", "add.wrap(127, 1)", "-128"),
        ("u16", "sub.wrap(0, 1)", "65535"),
        (
            "u64",
            "mul.wrap(0xFFFFFFFFFFFFFFFF, 0xFFFFFFFFFFFFFFFF)",
            "1",
        ),
        ("i16", "(-7 / 3) * 10 + (-7 % 3)", "-21"),
        ("i64", "-9223372036854775808", "-9223372036854775808"),
        ("u64", "18446744073709551615 / 2", "9223372036854775807"),
        ("u8", "((~0xF0 | 0x80) ^ 3) & 0xFE", "140"),
        ("i8", "1 << 7", "-128"),
        ("i32", "-5 >> 1", "-3"),
        ("u64", "0x8000000000000000 >> 63", "1"),
    ] {
        folded(&format!("const RESULT: {ty} = {expr};"), ty, result);
    }
}

#[test]
fn checked_casts_preserve_the_mathematical_value() {
    folded("const RESULT: i64 = -128 as i8 as i64;", "i64", "-128");
    folded("const RESULT: u8 = 255 as u8;", "u8", "255");
    rejects("const C: u8 = 500 as u8;", "does not fit in u8");
    rejects("const C: u64 = -1 as u64;", "does not fit in u64");
    rejects("const C: u64 = 4294967295 as u64;", "does not fit in i32");
    rejects("const C: i32 = true as i32;", "integer");
    rejects(
        "const HIGH: u64 = 0xffffffffffffffff; const C: i64 = HIGH as i64;",
        "does not fit in i64",
    );
}

#[test]
fn unused_constants_report_invalid_arithmetic_at_compile_time() {
    for (ty, expr, error) in [
        ("u8", "255 + 1", "overflow"),
        ("u64", "0 - 1", "overflow"),
        ("u64", "0xffffffffffffffff * 0xffffffffffffffff", "overflow"),
        ("i8", "-(-128)", "overflow"),
        ("i64", "-9223372036854775808 / -1", "overflow"),
        ("i16", "-32768 % -1", "overflow"),
        ("i32", "4 / 0", "by zero"),
        ("u8", "7 % 0", "by zero"),
        ("i16", "2 << -1", "shift count"),
        ("u64", "1 >> 0xFFFFFFFFFFFFFFFF", "shift count"),
        ("u8", "1 << 8", "shift count"),
        ("i8", "128", "does not fit"),
        ("bool", "true + false", "integer operands"),
        ("bool", "1", "expected bool"),
        ("u16", "1 + (1 as u8)", "expected u16"),
    ] {
        rejects(&format!("const WRONG: {ty} = {expr};"), error);
    }
}

#[test]
fn invalid_declarations_report_names_cycles_and_nonconstant_expressions() {
    rejects("const C: i32 = C;", "cyclic constant");
    rejects("const C: i32 = D; const D: i32 = 1 + C;", "cyclic constant");
    rejects("const C: i32 = 1; const C: i32 = 2;", "duplicate constant");
    rejects("const C: i32 = ABSENT;", "unknown constant");
    rejects("const C: i32 = main();", "function calls");
    rejects("const C: i32 = [1, 2];", "constant expression");
    rejects(
        "const C: i32 = &D; const D: i32 = 1;",
        "constant expression",
    );
    rejects(
        "struct H { v: u8 } const C: i32 = offset_of(H, x);",
        "unknown field",
    );
}

#[test]
fn dependency_depth_is_bounded_in_both_declaration_orders() {
    // Long expression trees must not multiply the recursion depth of the chain.
    let mut chain = vec!["const C0: i32 = 2;".to_string()];
    for i in 1..128 {
        chain.push(format!(
            "const C{i}: i32 = C{}{};",
            i - 1,
            " + 0".repeat(50)
        ));
    }
    chain.reverse();
    compile(&format!(
        "{} fn main() -> i32 {{ return C127 }}",
        chain.join("\n")
    ))
    .unwrap();
    chain.insert(0, "const C128: i32 = C127;".to_string());
    rejects(&chain.join("\n"), "dependency depth");
    chain.reverse();
    rejects(&chain.join("\n"), "dependency depth");
}
