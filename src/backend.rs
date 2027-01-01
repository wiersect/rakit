//! Linux x86-64 code generation for NASM. Each IR slot has a stable stack
//! address, so a call can clobber all caller-saved registers at once.

mod output;

use std::collections::HashMap;
use std::fmt::Write;

use crate::ast::{Binary, Type, Unary};
use crate::ir::{Function, Inst, Slot};

fn argument_register(index: usize, ty: Type) -> &'static str {
    if ty.is_ref() {
        ["rdi", "rsi", "rdx", "rcx", "r8", "r9"][index]
    } else {
        ["edi", "esi", "edx", "ecx", "r8d", "r9d"][index]
    }
}

pub fn emit(functions: &[Function]) -> String {
    let mut out = String::from(
        r#"bits 64
section .text
global _start

_start:
    call rakit_fn_main
    mov edi, eax
    jmp rakit_exit

rakit_overflow:
    mov edi, 101
    jmp rakit_exit

rakit_bounds:
    mov edi, 103
    jmp rakit_exit

rakit_div_zero:
    mov edi, 102

rakit_exit:
    mov eax, 60
    syscall
"#,
    );
    // Long identifiers can be truncated by the assembler. Use a separate
    // symbol namespace for them, keeping ordinary names readable in a debugger.
    let symbols: HashMap<_, _> = functions
        .iter()
        .enumerate()
        .map(|(index, f)| {
            let name = if f.name.len() <= 240 {
                format!("rakit_fn_{}", f.name)
            } else {
                format!("rakit_long_{index}")
            };
            (f.name.as_str(), name)
        })
        .collect();
    let mut output = output::Output::default();
    for f in functions {
        emit_function(&mut out, f, &symbols, &mut output);
    }
    output.finish(&mut out);
    out.push_str("\nsection .note.GNU-stack noalloc noexec nowrite progbits\n");
    out
}

// Offsets grow down from rbp. Each offset locates the lowest address of its
// slot, so element i of an inline array lives at rbp - offset + 4 * i.
fn slot_offsets(slots: &[Type]) -> impl Iterator<Item = usize> + '_ {
    slots.iter().scan(0usize, |used, &ty| {
        *used = match ty {
            Type::Array(_, len) => used.saturating_add(len.saturating_mul(4)),
            _ if ty.is_ref() => used
                .checked_next_multiple_of(8)
                .unwrap_or(usize::MAX)
                .saturating_add(8),
            _ => used.saturating_add(4),
        };
        Some(*used)
    })
}

// The checker queries this before code generation. If the size arithmetic
// overflows, report a frame that will always exceed its limit.
pub fn frame_size(slots: &[Type]) -> usize {
    slot_offsets(slots)
        .last()
        .unwrap_or(0)
        .checked_next_multiple_of(16)
        .unwrap_or(usize::MAX)
}

fn emit_function(
    out: &mut String,
    f: &Function,
    symbols: &HashMap<&str, String>,
    output: &mut output::Output,
) {
    // The return address and the saved frame pointer take 16 bytes together.
    let frame = frame_size(&f.slots);
    let offsets: Vec<_> = slot_offsets(&f.slots).collect();
    let offset = |slot: Slot| offsets[slot];
    writeln!(out, "\n{}:", symbols[f.name.as_str()]).unwrap();
    out.push_str("    push rbp\n    mov rbp, rsp\n");
    if frame != 0 {
        writeln!(out, "    sub rsp, {frame}").unwrap();
    }
    for i in 0..f.params {
        let reg = argument_register(i, f.slots[i]);
        writeln!(out, "    mov [rbp - {}], {reg}", offset(i)).unwrap();
    }

    for (index, inst) in f.body.iter().enumerate() {
        match *inst {
            Inst::Const(dst, bits) => {
                let value = match f.slots[dst] {
                    Type::I32 => i64::from(bits as i32),
                    _ => i64::from(bits),
                };
                writeln!(out, "    mov dword [rbp - {}], {value}", offset(dst)).unwrap();
            }
            Inst::Copy(dst, src) => {
                writeln!(out, "    mov eax, [rbp - {}]", offset(src)).unwrap();
                writeln!(out, "    mov [rbp - {}], eax", offset(dst)).unwrap();
            }
            Inst::InitArray(dst, ref values) => {
                for (i, &src) in values.iter().enumerate() {
                    let element = offset(dst) - i * 4;
                    writeln!(out, "    mov eax, [rbp - {}]", offset(src)).unwrap();
                    writeln!(out, "    mov [rbp - {element}], eax").unwrap();
                }
            }
            Inst::Address(dst, base) => {
                writeln!(out, "    lea rax, [rbp - {}]", offset(base)).unwrap();
                writeln!(out, "    mov [rbp - {}], rax", offset(dst)).unwrap();
            }
            Inst::IndexAddr(dst, base, subscript) => {
                let ty = f.slots[base];
                let len = ty
                    .len()
                    .expect("indexed base must be an array or array reference");
                // An unsigned comparison also rejects negative signed indices.
                writeln!(out, "    mov eax, [rbp - {}]", offset(subscript)).unwrap();
                writeln!(out, "    cmp eax, {len}\n    jae rakit_bounds").unwrap();
                let op = if ty.is_ref() { "mov" } else { "lea" };
                writeln!(out, "    {op} rcx, [rbp - {}]", offset(base)).unwrap();
                out.push_str("    lea rax, [rcx + rax * 4]\n");
                writeln!(out, "    mov [rbp - {}], rax", offset(dst)).unwrap();
            }
            Inst::Load(dst, ptr) => {
                writeln!(out, "    mov rax, [rbp - {}]", offset(ptr)).unwrap();
                out.push_str("    mov eax, [rax]\n");
                writeln!(out, "    mov [rbp - {}], eax", offset(dst)).unwrap();
            }
            Inst::Store(ptr, value) => {
                writeln!(out, "    mov rax, [rbp - {}]", offset(ptr)).unwrap();
                writeln!(out, "    mov ecx, [rbp - {}]", offset(value)).unwrap();
                out.push_str("    mov [rax], ecx\n");
            }
            Inst::Unary(dst, op, operand) => {
                writeln!(out, "    mov eax, [rbp - {}]", offset(operand)).unwrap();
                match op {
                    Unary::Neg => out.push_str("    neg eax\n    jo rakit_overflow\n"),
                    Unary::Not => out.push_str("    xor eax, 1\n"),
                }
                writeln!(out, "    mov [rbp - {}], eax", offset(dst)).unwrap();
            }
            Inst::Binary(dst, op, left, right) => {
                writeln!(out, "    mov eax, [rbp - {}]", offset(left)).unwrap();
                writeln!(out, "    mov ecx, [rbp - {}]", offset(right)).unwrap();
                emit_binary(out, op, f.slots[left] == Type::I32, index);
                writeln!(out, "    mov [rbp - {}], eax", offset(dst)).unwrap();
            }
            Inst::Call(dst, ref callee, ref args) => {
                for (i, &arg) in args.iter().enumerate() {
                    let reg = argument_register(i, f.slots[arg]);
                    writeln!(out, "    mov {reg}, [rbp - {}]", offset(arg)).unwrap();
                }
                writeln!(out, "    call {}", symbols[callee.as_str()]).unwrap();
                writeln!(out, "    mov [rbp - {}], eax", offset(dst)).unwrap();
            }
            Inst::PrintText(ref text) => output.text(out, text),
            Inst::PrintValue(slot) => output.value(out, f.slots[slot], offset(slot)),
            Inst::Return(src) => {
                writeln!(out, "    mov eax, [rbp - {}]", offset(src)).unwrap();
                out.push_str("    leave\n    ret\n");
            }
            Inst::JumpIfFalse(cond, label) => {
                writeln!(out, "    cmp dword [rbp - {}], 0", offset(cond)).unwrap();
                writeln!(out, "    je .block{label}").unwrap();
            }
            Inst::Jump(label) => writeln!(out, "    jmp .block{label}").unwrap(),
            Inst::Mark(label) => writeln!(out, ".block{label}:").unwrap(),
        }
    }
}

// Both operands arrive in eax and ecx. Leave the result in eax.
fn emit_binary(out: &mut String, op: Binary, signed: bool, index: usize) {
    use Binary::*;
    let instruction = match op {
        Add | WrapAdd => "add eax, ecx",
        Sub | WrapSub => "sub eax, ecx",
        // The low half of a product is the same for either signedness.
        WrapMul => "imul eax, ecx",
        Mul if signed => "imul eax, ecx",
        Mul => "mul ecx",
        Div | Rem => return emit_division(out, op, signed, index),
        Eq => "sete al",
        Ne => "setne al",
        Lt if signed => "setl al",
        Le if signed => "setle al",
        Gt if signed => "setg al",
        Ge if signed => "setge al",
        Lt => "setb al",
        Le => "setbe al",
        Gt => "seta al",
        Ge => "setae al",
    };
    if op.is_comparison() {
        writeln!(
            out,
            "    cmp eax, ecx\n    {instruction}\n    movzx eax, al"
        )
        .unwrap();
        return;
    }
    writeln!(out, "    {instruction}").unwrap();
    if matches!(op, Add | Sub | Mul) {
        // Signed arithmetic sets OF on overflow. Unsigned arithmetic uses CF.
        out.push_str(if signed {
            "    jo rakit_overflow\n"
        } else {
            "    jc rakit_overflow\n"
        });
    }
}

fn emit_division(out: &mut String, op: Binary, signed: bool, index: usize) {
    out.push_str("    test ecx, ecx\n    jz rakit_div_zero\n");
    if signed {
        // Guard the only nonzero-divisor case where idiv would fault.
        out.push_str("    cmp eax, 0x80000000\n");
        writeln!(out, "    jne .divide{index}").unwrap();
        out.push_str("    cmp ecx, -1\n    je rakit_overflow\n");
        writeln!(out, ".divide{index}:").unwrap();
        out.push_str("    cdq\n    idiv ecx\n");
    } else {
        out.push_str("    xor edx, edx\n    div ecx\n");
    }
    if op == Binary::Rem {
        out.push_str("    mov eax, edx\n");
    }
}

#[cfg(test)]
mod tests {
    use super::{frame_size, slot_offsets};
    use crate::ast::{Scalar, Type};
    use crate::compile;

    #[test]
    fn function_symbols_cannot_collide_with_startup_code_or_registers() {
        let asm = compile(
            "fn _start() -> i32 { return 1 }
             fn eax() -> i32 { return _start() }
             fn main() -> i32 { return eax() }",
        )
        .unwrap()
        .assembly();
        assert_eq!(asm.matches("\n_start:").count(), 1);
        assert!(asm.contains("call rakit_fn__start\n"));
        assert!(asm.contains("call rakit_fn_eax\n"));
    }

    #[test]
    fn frames_are_aligned_and_the_stack_is_non_executable() {
        let asm = compile("fn main() -> i32 { return 1 + 2 + 3 }")
            .unwrap()
            .assembly();
        // Five slots require 20 bytes, rounded up for the calling convention.
        assert!(asm.contains("sub rsp, 32\n"));
        assert!(asm.contains("section .note.GNU-stack noalloc noexec nowrite"));
    }

    #[test]
    fn arrays_occupy_inline_space_and_references_start_on_eight_byte_boundaries() {
        let slots = [
            Type::Bool,
            Type::Ref(Scalar::U32, true),
            Type::Array(Scalar::I32, 3),
            Type::ArrayRef(Scalar::I32, 3, false),
            Type::U32,
        ];
        assert_eq!(
            slot_offsets(&slots).collect::<Vec<_>>(),
            [4, 16, 28, 40, 44]
        );
        assert_eq!(frame_size(&slots), 48);
        assert_eq!(frame_size(&[]), 0);
        assert_eq!(
            frame_size(&[Type::Array(Scalar::I32, usize::MAX)]),
            usize::MAX
        );
    }

    #[test]
    fn array_reference_arguments_use_full_registers_and_checked_indexing() {
        let asm = compile(
            "fn get(index: i32, values: &[i32; 2]) -> i32 { return values[index] }
             fn main() -> i32 { let values = [31, 42] return get(1, &values) }",
        )
        .unwrap()
        .assembly();
        assert!(asm.contains("mov rsi, [rbp - "));
        assert!(asm.contains("mov [rbp - 16], rsi"));
        let check = asm.find("cmp eax, 2\n    jae rakit_bounds").unwrap();
        let access = asm.find("lea rax, [rcx + rax * 4]").unwrap();
        assert!(check < access);
    }
}
