//! Arrays use inline storage, array references hold a pointer, and slices
//! hold a pointer followed by an i32 element count and four padding bytes.

use super::{accumulator, element_layout};
use crate::ast::{Element, Type};
use crate::layout::Layout;
use std::fmt::Write;

pub(super) fn length_offset(slice: usize) -> usize {
    // Frame offsets are subtracted from rbp. The count follows the pointer.
    slice - 8
}

// The caller sets RDI and clears the direction flag once per destination.
// MOVSB advances RDI to the next element even for packed records with
// unaligned fields. The source slot never overlaps the destination.
pub(super) fn copy_struct(out: &mut String, src: usize, size: usize) {
    writeln!(out, "    lea rsi, [rbp - {src}]").unwrap();
    writeln!(out, "    mov ecx, {size}\n    rep movsb").unwrap();
}

pub(super) fn repeat(
    out: &mut String,
    ty: Type,
    dst: usize,
    value: usize,
    layouts: &[Layout],
    index: usize,
) {
    let Type::Array(element, len) = ty else {
        unreachable!("only arrays have repeat initializers")
    };
    writeln!(out, "    lea rdi, [rbp - {dst}]").unwrap();
    let (stride, _) = element_layout(element, layouts);
    if let Element::Struct(_) = element {
        // The initializer has already run once. Each iteration reads the
        // same source slot and writes a distinct element of the array.
        writeln!(out, "    mov r8d, {len}\n    cld\n.repeat${index}:").unwrap();
        copy_struct(out, value, stride);
        writeln!(out, "    dec r8d\n    jnz .repeat${index}").unwrap();
        return;
    }
    let a = accumulator(element.into());
    let store = match stride {
        1 => "stosb",
        2 => "stosw",
        4 => "stosd",
        8 => "stosq",
        _ => unreachable!(),
    };
    writeln!(out, "    mov {a}, [rbp - {value}]").unwrap();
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
fn address(out: &mut String, ty: Type, base: usize, dst: usize, layouts: &[Layout]) {
    let op = if ty.is_ref() { "mov" } else { "lea" };
    let (stride, _) = element_layout(ty.element().unwrap(), layouts);
    writeln!(out, "    {op} rcx, [rbp - {base}]").unwrap();
    if matches!(stride, 1 | 2 | 4 | 8) {
        writeln!(out, "    lea rax, [rcx + rax * {stride}]").unwrap();
    } else {
        // Only these four scales fit an x86 addressing mode. The layout
        // limit keeps every other stride within a signed 32-bit immediate.
        writeln!(out, "    imul rax, rax, {stride}\n    add rax, rcx").unwrap();
    }
    writeln!(out, "    mov [rbp - {dst}], rax").unwrap();
}

pub(super) fn index(
    out: &mut String,
    ty: Type,
    base: usize,
    index: usize,
    dst: usize,
    layouts: &[Layout],
) {
    // An unsigned comparison also rejects negative signed indices.
    writeln!(out, "    mov eax, [rbp - {index}]").unwrap();
    compare_length(out, ty, base, "eax");
    out.push_str("    jae rakit_bounds\n");
    address(out, ty, base, dst, layouts);
}

pub(super) fn slice(
    out: &mut String,
    ty: Type,
    base: usize,
    start: usize,
    end: usize,
    dst: usize,
    layouts: &[Layout],
) {
    writeln!(out, "    mov eax, [rbp - {start}]").unwrap();
    writeln!(out, "    mov edx, [rbp - {end}]").unwrap();
    // Unsigned start <= end <= length also permits an empty suffix.
    out.push_str("    cmp eax, edx\n    ja rakit_bounds\n");
    compare_length(out, ty, base, "edx");
    out.push_str("    ja rakit_bounds\n    sub edx, eax\n");
    address(out, ty, base, dst, layouts);
    writeln!(out, "    mov [rbp - {}], edx", length_offset(dst)).unwrap();
}
