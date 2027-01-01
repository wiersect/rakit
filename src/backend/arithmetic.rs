//! Integer operations use the operand's natural width, including the flag
//! checks. The accumulator holds the result, except for comparisons, which
//! always return a canonical 32-bit boolean in eax.

use super::{accumulator, count};
use crate::ast::{Binary, Type, Unary};
use std::fmt::Write;

pub(super) fn unary(out: &mut String, op: Unary, ty: Type) {
    let a = accumulator(ty);
    match op {
        Unary::Neg => writeln!(out, "    neg {a}\n    jo rakit_overflow").unwrap(),
        Unary::Not => out.push_str("    xor eax, 1\n"),
        Unary::BitNot => writeln!(out, "    not {a}").unwrap(),
    }
}

pub(super) fn binary(out: &mut String, op: Binary, ty: Type, index: usize) {
    use Binary::*;
    let a = accumulator(ty);
    let c = count(ty);
    let mnemonic = match op {
        Add | WrapAdd => "add",
        Sub | WrapSub => "sub",
        BitAnd => "and",
        BitOr => "or",
        BitXor => "xor",
        Mul | WrapMul => {
            // The one-operand form supports every width, including 8 bits.
            // The low product is independent of signedness.
            let mul = if ty.signed() { "imul" } else { "mul" };
            writeln!(out, "    {mul} {c}").unwrap();
            if op == Mul {
                // Both forms set OF when the product does not fit.
                out.push_str("    jo rakit_overflow\n");
            }
            return;
        }
        Div | Rem => return division(out, op, ty, index),
        Shl | Shr => {
            // x86 masks shift counts. Check the full value before using cl.
            let bits = ty.bytes() * 8;
            let shift = match (op, ty.signed()) {
                (Shl, _) => "shl",
                (Shr, true) => "sar",
                _ => "shr",
            };
            writeln!(
                out,
                "    cmp {c}, {bits}\n    jae rakit_shift\n    {shift} {a}, cl"
            )
            .unwrap();
            return;
        }
        Eq => "sete",
        Ne => "setne",
        Lt if ty.signed() => "setl",
        Le if ty.signed() => "setle",
        Gt if ty.signed() => "setg",
        Ge if ty.signed() => "setge",
        Lt => "setb",
        Le => "setbe",
        Gt => "seta",
        Ge => "setae",
    };
    if op.is_comparison() {
        writeln!(
            out,
            "    cmp {a}, {c}\n    {mnemonic} al\n    movzx eax, al"
        )
        .unwrap();
        return;
    }
    writeln!(out, "    {mnemonic} {a}, {c}").unwrap();
    if matches!(op, Add | Sub) {
        let branch = if ty.signed() { "jo" } else { "jc" };
        writeln!(out, "    {branch} rakit_overflow").unwrap();
    }
}

fn division(out: &mut String, op: Binary, ty: Type, index: usize) {
    let a = accumulator(ty);
    let c = count(ty);
    writeln!(out, "    test {c}, {c}\n    jz rakit_div_zero").unwrap();
    if ty.signed() {
        // MIN / -1 would fault before we could inspect the result. A 64-bit
        // minimum needs a register because cmp cannot encode that immediate.
        if ty.bytes() == 8 {
            out.push_str("    mov rdx, 0x8000000000000000\n    cmp rax, rdx\n");
        } else {
            let minimum = 1u64 << (ty.bytes() * 8 - 1);
            writeln!(out, "    cmp {a}, {minimum:#x}").unwrap();
        }
        writeln!(
            out,
            "    jne .divide${index}\n    cmp {c}, -1\n    je rakit_overflow\n.divide${index}:"
        )
        .unwrap();
        let extend = match ty.bytes() {
            1 => "cbw",
            2 => "cwd",
            4 => "cdq",
            8 => "cqo",
            _ => unreachable!(),
        };
        writeln!(out, "    {extend}\n    idiv {c}").unwrap();
    } else {
        // Unsigned byte division takes AX. Wider divisions use DX:AX or
        // the corresponding pair of 32-bit or 64-bit registers.
        let high = if ty.bytes() == 1 { "ah" } else { "edx" };
        writeln!(out, "    xor {high}, {high}\n    div {c}").unwrap();
    }
    if op == Binary::Rem {
        let rem = match ty.bytes() {
            1 => "ah",
            2 => "dx",
            4 => "edx",
            8 => "rdx",
            _ => unreachable!(),
        };
        writeln!(out, "    mov {a}, {rem}").unwrap();
    }
}
