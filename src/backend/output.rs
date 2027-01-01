//! Emit only the I/O helpers used by the source program.
use super::sequences::length_offset;
use crate::ast::Type;
use std::fmt::Write;

#[derive(Default)]
pub(super) struct Output {
    literals: String,
    numbers: bool,
    booleans: bool,
    reads: bool,
    writes: bool,
}

impl Output {
    pub fn read(&mut self, out: &mut String, slice: usize, dst: usize) {
        self.reads = true;
        byte_io(out, "rakit_read", slice, dst);
    }

    pub fn write(&mut self, out: &mut String, slice: usize, dst: usize) {
        self.writes = true;
        byte_io(out, "rakit_write", slice, dst);
    }

    pub fn text(&mut self, out: &mut String, text: &str) {
        let id = self.literals.len();
        writeln!(out, "    lea rsi, [rel rakit_text_{id}]").unwrap();
        writeln!(out, "    mov rdx, {}\n    call rakit_write", text.len() + 1).unwrap();
        // Emit numeric bytes so arbitrary text cannot become assembler syntax.
        writeln!(self.literals, "rakit_text_{id}:").unwrap();
        for chunk in text.as_bytes().chunks(32) {
            self.literals.push_str("    db ");
            for (i, byte) in chunk.iter().enumerate() {
                if i > 0 {
                    self.literals.push_str(", ");
                }
                write!(self.literals, "{byte}").unwrap();
            }
            self.literals.push('\n');
        }
        self.literals.push_str("    db 10\n");
    }

    pub fn value(&mut self, out: &mut String, ty: Type, offset: usize) {
        super::load_extended(out, ty, offset);
        if ty == Type::Bool {
            self.booleans = true;
            out.push_str("    call rakit_print_bool\n");
        } else {
            self.numbers = true;
            // Unsigned 64-bit values can have their top bit set.
            out.push_str(if ty.signed() {
                "    mov r8, rax\n"
            } else {
                "    xor r8d, r8d\n"
            });
            out.push_str("    call rakit_print_integer\n");
        }
    }

    pub fn finish(self, out: &mut String) {
        if self.reads {
            out.push_str(include_str!("read.asm"));
        }
        if self.writes || !self.literals.is_empty() || self.numbers || self.booleans {
            out.push_str(include_str!("write.asm"));
        }
        if self.numbers {
            out.push_str(include_str!("integer.asm"));
        }
        if self.booleans {
            out.push_str(
                "
rakit_print_bool:
    test eax, eax
    jz .false
    lea rsi, [rel rakit_true]
    mov edx, 5
    jmp rakit_write
.false:
    lea rsi, [rel rakit_false]
    mov edx, 6
    jmp rakit_write
",
            );
        }
        if !self.literals.is_empty() || self.booleans {
            out.push_str("\nsection .rodata\n");
            if self.booleans {
                out.push_str("rakit_true: db 'true', 10\nrakit_false: db 'false', 10\n");
            }
            out.push_str(&self.literals);
        }
    }
}

fn byte_io(out: &mut String, helper: &str, slice: usize, dst: usize) {
    writeln!(out, "    mov rsi, [rbp - {slice}]").unwrap();
    writeln!(out, "    mov edx, [rbp - {}]", length_offset(slice)).unwrap();
    writeln!(out, "    call {helper}\n    mov [rbp - {dst}], eax").unwrap();
}
