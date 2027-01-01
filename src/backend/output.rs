//! Emit only the output helpers used by the source program.
use crate::ast::Type;
use std::fmt::Write;

#[derive(Default)]
pub(super) struct Output {
    literals: String,
    numbers: bool,
    booleans: bool,
}

impl Output {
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
        // Extend once for the shared decimal printer. Unsigned 64-bit
        // values can have their top bit set, so pass signedness explicitly.
        let load = match (ty.bytes(), ty.signed()) {
            (1, true) => "movsx rax, byte",
            (1, false) => "movzx eax, byte",
            (2, true) => "movsx rax, word",
            (2, false) => "movzx eax, word",
            (4, true) => "movsxd rax,",
            (4, false) => "mov eax,",
            (8, _) => "mov rax,",
            _ => unreachable!(),
        };
        writeln!(out, "    {load} [rbp - {offset}]").unwrap();
        if ty == Type::Bool {
            self.booleans = true;
            out.push_str("    call rakit_print_bool\n");
        } else {
            self.numbers = true;
            out.push_str(if ty.signed() {
                "    mov r8, rax\n"
            } else {
                "    xor r8d, r8d\n"
            });
            out.push_str("    call rakit_print_integer\n");
        }
    }

    pub fn finish(self, out: &mut String) {
        if self.literals.is_empty() && !self.numbers && !self.booleans {
            return;
        }
        out.push_str(include_str!("write.asm"));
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
