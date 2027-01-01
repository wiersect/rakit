//! Emit only the process and I/O helpers used by the source program.
use super::sequences::length_offset;
use crate::ast::Type;
use crate::ir::OpenMode;
use std::fmt::Write;

// Linux x86-64 open(2) flags. The host building rakitc may use different values.
fn open_flags(mode: OpenMode) -> u32 {
    const O_WRONLY: u32 = 0o1;
    const O_CREAT: u32 = 0o100;
    const O_EXCL: u32 = 0o200;
    const O_APPEND: u32 = 0o2000;
    const O_NOFOLLOW: u32 = 0o400000;

    match mode {
        OpenMode::Read => 0,
        OpenMode::Create => O_WRONLY | O_CREAT | O_EXCL,
        OpenMode::Append => O_WRONLY | O_CREAT | O_APPEND | O_NOFOLLOW,
    }
}

#[derive(Default)]
pub(super) struct Output {
    literals: String,
    numbers: bool,
    booleans: bool,
    newline: bool,
    reads: bool,
    stdin: bool,
    writes: bool,
    file_writes: bool,
    opens: bool,
    child_opens: bool,
    arguments: bool,
}

impl Output {
    pub fn argument(&mut self, out: &mut String, index: usize, dst: usize) {
        self.arguments = true;
        writeln!(out, "    mov eax, [rbp - {index}]\n    call rakit_argument").unwrap();
        writeln!(out, "    mov [rbp - {dst}], rsi").unwrap();
        writeln!(out, "    mov [rbp - {}], edx", length_offset(dst)).unwrap();
    }

    pub fn open(&mut self, out: &mut String, mode: OpenMode, path: usize, dst: usize) {
        self.opens = true;
        writeln!(out, "    mov edi, {}", open_flags(mode)).unwrap();
        byte_io(out, "rakit_open", path, dst);
    }

    pub fn open_child(&mut self, out: &mut String, dir: usize, name: usize, dst: usize) {
        self.child_opens = true;
        writeln!(out, "    mov edi, [rbp - {dir}]").unwrap();
        byte_io(out, "rakit_open_child", name, dst);
    }

    pub fn file_read(&mut self, out: &mut String, fd: usize, slice: usize, dst: usize) {
        self.reads = true;
        writeln!(out, "    mov edi, [rbp - {fd}]").unwrap();
        byte_io(out, "rakit_read", slice, dst);
    }

    pub fn file_write(&mut self, out: &mut String, fd: usize, slice: usize, dst: usize) {
        self.file_writes = true;
        writeln!(out, "    mov edi, [rbp - {fd}]").unwrap();
        byte_io(out, "rakit_file_write", slice, dst);
    }

    pub fn read(&mut self, out: &mut String, slice: usize, dst: usize) {
        self.reads = true;
        self.stdin = true;
        out.push_str("    xor edi, edi\n");
        byte_io(out, "rakit_read", slice, dst);
        out.push_str("    test eax, eax\n    js rakit_stdin_failed\n");
    }

    pub fn write(&mut self, out: &mut String, slice: usize, dst: usize) {
        self.writes = true;
        byte_io(out, "rakit_write", slice, dst);
    }

    pub fn write_err(&mut self, out: &mut String, slice: usize, dst: usize) {
        self.writes = true;
        out.push_str("    mov edi, 2\n");
        byte_io(out, "rakit_write_fd", slice, dst);
    }

    fn literal(&mut self, text: &str) -> usize {
        let id = self.literals.len();
        // Numeric bytes keep arbitrary text separate from assembler syntax.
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
        id
    }

    pub fn bytes(&mut self, out: &mut String, dst: usize, text: &str) {
        let id = self.literal(text);
        writeln!(out, "    lea rax, [rel rakit_text_{id}]").unwrap();
        writeln!(out, "    mov [rbp - {dst}], rax").unwrap();
        writeln!(
            out,
            "    mov dword [rbp - {}], {}",
            length_offset(dst),
            text.len()
        )
        .unwrap();
    }

    pub fn text(&mut self, out: &mut String, text: &str) {
        self.writes = true;
        let id = self.literal(text);
        self.literals.push_str("    db 10\n");
        writeln!(out, "    lea rsi, [rel rakit_text_{id}]").unwrap();
        writeln!(out, "    mov rdx, {}\n    call rakit_write", text.len() + 1).unwrap();
    }

    pub fn print_bytes(&mut self, out: &mut String, slice: usize) {
        self.writes = true;
        self.newline = true;
        load_slice(out, slice);
        out.push_str("    call rakit_write\n    lea rsi, [rel rakit_lf]\n    mov edx, 1\n    call rakit_write\n");
    }

    pub fn value(&mut self, out: &mut String, ty: Type, offset: usize) {
        self.writes = true;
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
        if self.arguments {
            out.push_str(include_str!("argument.asm"));
        }
        if self.opens {
            out.push_str(include_str!("open.asm"));
        }
        if self.child_opens {
            out.push_str(include_str!("open_child.asm"));
        }
        if self.reads {
            out.push_str(include_str!("read.asm"));
        }
        if self.stdin {
            out.push_str("\nrakit_stdin_failed:\n    mov edi, 107\n    jmp rakit_exit\n");
        }
        if self.writes {
            out.push_str(include_str!("write.asm"));
        }
        if self.file_writes {
            out.push_str(include_str!("file_write.asm"));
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
        if !self.literals.is_empty() || self.booleans || self.newline {
            out.push_str("\nsection .rodata\n");
            if self.booleans {
                out.push_str("rakit_true: db 'true', 10\nrakit_false: db 'false', 10\n");
            }
            if self.newline {
                out.push_str("rakit_lf: db 10\n");
            }
            out.push_str(&self.literals);
        }
    }
}

fn load_slice(out: &mut String, slice: usize) {
    writeln!(out, "    mov rsi, [rbp - {slice}]").unwrap();
    writeln!(out, "    mov edx, [rbp - {}]", length_offset(slice)).unwrap();
}

fn byte_io(out: &mut String, helper: &str, slice: usize, dst: usize) {
    load_slice(out, slice);
    writeln!(out, "    call {helper}\n    mov [rbp - {dst}], eax").unwrap();
}
