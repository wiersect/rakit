//! Arrays use inline storage, array references hold a pointer, and slices
//! hold a pointer followed by an i32 element count and four padding bytes.

use super::accumulator;
use crate::ast::Type;
use std::fmt::Write;

pub(super) fn length_offset(slice: usize) -> usize {
    // Frame offsets are subtracted from rbp. The count follows the pointer.
    slice - 8
}

pub(super) fn repeat(out: &mut String, ty: Type, dst: usize, value: usize) {
    let Type::Array(element, len) = ty else {
        unreachable!("only arrays have repeat initializers")
    };
    let a = accumulator(element.into());
    let store = match element.bytes() {
        1 => "stosb",
        2 => "stosw",
        4 => "stosd",
        8 => "stosq",
        _ => unreachable!(),
    };
    writeln!(out, "    mov {a}, [rbp - {value}]").unwrap();
    writeln!(out, "    lea rdi, [rbp - {dst}]").unwrap();
    writeln!(out, "    mov ecx, {len}\n    cld\n    rep {store}").unwrap();
}

fn compare_length(out: &mut String, ty: Type, base: usize, reg: &str) {
    if let Some(len) = ty.len() {
        writeln!(out, "    cmp {reg}, {len}").unwrap();
    } else {
        writeln!(out, "    cmp {reg}, [rbp - {}]", length_offset(base)).unwrap();
    }
}

// EAX holds a checked, zero-extended index. Leave EDX intact for slicing.
fn address(out: &mut String, ty: Type, base: usize, dst: usize) {
    let op = if ty.is_ref() { "mov" } else { "lea" };
    let stride = ty.element().unwrap().bytes();
    writeln!(out, "    {op} rcx, [rbp - {base}]").unwrap();
    writeln!(out, "    lea rax, [rcx + rax * {stride}]").unwrap();
    writeln!(out, "    mov [rbp - {dst}], rax").unwrap();
}

pub(super) fn index(out: &mut String, ty: Type, base: usize, index: usize, dst: usize) {
    // An unsigned comparison also rejects negative signed indices.
    writeln!(out, "    mov eax, [rbp - {index}]").unwrap();
    compare_length(out, ty, base, "eax");
    out.push_str("    jae rakit_bounds\n");
    address(out, ty, base, dst);
}

pub(super) fn slice(out: &mut String, ty: Type, base: usize, start: usize, end: usize, dst: usize) {
    writeln!(out, "    mov eax, [rbp - {start}]").unwrap();
    writeln!(out, "    mov edx, [rbp - {end}]").unwrap();
    // Unsigned start <= end <= length also permits an empty suffix.
    out.push_str("    cmp eax, edx\n    ja rakit_bounds\n");
    compare_length(out, ty, base, "edx");
    out.push_str("    ja rakit_bounds\n    sub edx, eax\n");
    address(out, ty, base, dst);
    writeln!(out, "    mov [rbp - {}], edx", length_offset(dst)).unwrap();
}
