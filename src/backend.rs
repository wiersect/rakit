//! Linux x86-64 code generation for NASM. Each IR slot has a stable stack
//! address, so a call can clobber all caller-saved registers at once.

mod arithmetic;
mod output;
mod sequences;

use std::collections::HashMap;
use std::fmt::Write;

use crate::ast::{Element, Type};
use crate::ir::{Function, Inst, Slot};
use crate::layout::Layout;

fn accumulator(ty: Type) -> &'static str {
    match ty.bytes() {
        1 => "al",
        2 => "ax",
        4 => "eax",
        8 => "rax",
        _ => unreachable!(),
    }
}

fn count(ty: Type) -> &'static str {
    match ty.bytes() {
        1 => "cl",
        2 => "cx",
        4 => "ecx",
        8 => "rcx",
        _ => unreachable!(),
    }
}

fn argument_register(index: usize, width: usize) -> &'static str {
    match width {
        1 => ["dil", "sil", "dl", "cl", "r8b", "r9b"][index],
        2 => ["di", "si", "dx", "cx", "r8w", "r9w"][index],
        4 => ["edi", "esi", "edx", "ecx", "r8d", "r9d"][index],
        8 => ["rdi", "rsi", "rdx", "rcx", "r8", "r9"][index],
        _ => unreachable!(),
    }
}

/// Apply the same argument expansion at call sites and function entries.
/// A slice occupies consecutive registers for its address and element count.
fn arguments(
    slots: impl IntoIterator<Item = Slot>,
    types: &[Type],
    offsets: &[usize],
    mut visit: impl FnMut(&'static str, usize),
) {
    let mut index = 0;
    for slot in slots {
        let ty = types[slot];
        let offset = offsets[slot];
        if matches!(ty, Type::Slice(..)) {
            visit(argument_register(index, 8), offset);
            visit(
                argument_register(index + 1, 4),
                sequences::length_offset(offset),
            );
            index += 2;
        } else {
            visit(argument_register(index, ty.bytes()), offset);
            index += 1;
        }
    }
}

pub fn emit(functions: &[Function], layouts: &[Layout]) -> String {
    let mut out = String::from("bits 64\nsection .text\nglobal _start\n\n_start:\n");
    // Linux starts the process with argc at [rsp] and argv at rsp + 8.
    // Reserve r15 across internal calls only when the program reads them.
    if functions
        .iter()
        .flat_map(|f| &f.body)
        .any(|inst| matches!(inst, Inst::ArgCount(_) | Inst::Arg(..)))
    {
        out.push_str("    mov r15, rsp\n");
    }
    out.push_str(
        r#"    call rakit_fn_main
    mov edi, eax
    jmp rakit_exit

rakit_overflow:
    mov edi, 101
    jmp rakit_exit

rakit_bounds:
    mov edi, 103
    jmp rakit_exit

rakit_shift:
    mov edi, 105
    jmp rakit_exit

rakit_cast:
    mov edi, 106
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
        emit_function(&mut out, f, layouts, &symbols, &mut output);
    }
    output.finish(&mut out);
    out.push_str("\nsection .note.GNU-stack noalloc noexec nowrite progbits\n");
    out
}

// A struct's stride includes its trailing alignment padding. Packed structs
// have alignment one and can have strides that are not powers of two.
fn element_layout(element: Element, layouts: &[Layout]) -> (usize, usize) {
    match element {
        Element::Scalar(s) => (s.bytes(), s.bytes()),
        Element::Struct(id) => (layouts[id].size, layouts[id].align),
    }
}

// Offsets grow down from rbp. Each offset locates the lowest address of
// its slot. Fields and array elements then run toward higher addresses.
fn slot_offsets<'a>(slots: &'a [Type], layouts: &'a [Layout]) -> impl Iterator<Item = usize> + 'a {
    slots.iter().scan(0usize, |used, &ty| {
        let (size, alignment) = match ty {
            Type::Struct(id) => element_layout(Element::Struct(id), layouts),
            Type::Array(element, len) => {
                let (stride, align) = element_layout(element, layouts);
                (stride.saturating_mul(len), align)
            }
            Type::Slice(..) => (ty.bytes(), 8),
            _ => (ty.bytes(), ty.bytes()),
        };
        *used = used
            .saturating_add(size)
            .checked_next_multiple_of(alignment)
            .unwrap_or(usize::MAX);
        Some(*used)
    })
}

// The checker queries this before code generation. If the size arithmetic
// overflows, report a frame that will always exceed its limit.
pub fn frame_size(slots: &[Type], layouts: &[Layout]) -> usize {
    slot_offsets(slots, layouts)
        .last()
        .unwrap_or(0)
        .checked_next_multiple_of(16)
        .unwrap_or(usize::MAX)
}

fn constant(out: &mut String, ty: Type, dst: usize, bits: u64) {
    // Only register destinations accept arbitrary 64-bit immediates.
    if ty.bytes() == 8 {
        writeln!(out, "    mov rax, {bits}\n    mov [rbp - {dst}], rax").unwrap();
        return;
    }
    let size = match ty.bytes() {
        1 => "byte",
        2 => "word",
        4 => "dword",
        _ => unreachable!(),
    };
    let shift = 64 - ty.bytes() * 8;
    let value = if ty.signed() {
        ((bits << shift) as i64) >> shift
    } else {
        ((bits << shift) >> shift) as i64
    };
    writeln!(out, "    mov {size} [rbp - {dst}], {value}").unwrap();
}

fn copy_scalar(out: &mut String, ty: Type, src: usize, dst: usize) {
    let a = accumulator(ty);
    writeln!(
        out,
        "    mov {a}, [rbp - {src}]\n    mov [rbp - {dst}], {a}"
    )
    .unwrap();
}

/// Expand a scalar to its signed or unsigned 64-bit representation in RAX.
fn load_extended(out: &mut String, ty: Type, offset: usize) {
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
}

fn cast(out: &mut String, from: Type, src: usize, to: Type, dst: usize) {
    load_extended(out, from, src);
    let result = accumulator(to);
    if from.bytes() > to.bytes() {
        if from.signed() && to.signed() {
            // Signed narrowing is exact if sign extension recovers the input.
            let extend = if to.bytes() == 4 { "movsxd" } else { "movsx" };
            writeln!(
                out,
                "    {extend} rcx, {result}\n    cmp rax, rcx\n    jne rakit_cast"
            )
            .unwrap();
        } else {
            // The valid interval starts at zero and ends at most at u32::MAX.
            // Unsigned comparison also rejects negative source values.
            let bits = to.bytes() * 8 - usize::from(to.signed());
            let max = (1u64 << bits) - 1;
            writeln!(
                out,
                "    mov ecx, {max}\n    cmp rax, rcx\n    ja rakit_cast"
            )
            .unwrap();
        }
    } else if from.signed() != to.signed() && (from.signed() || from.bytes() == to.bytes()) {
        // Reject negative inputs to unsigned types and high-bit unsigned
        // inputs to a signed destination of the same width.
        let input = accumulator(from);
        writeln!(out, "    test {input}, {input}\n    js rakit_cast").unwrap();
    }
    writeln!(out, "    mov [rbp - {dst}], {result}").unwrap();
}

fn emit_function(
    out: &mut String,
    f: &Function,
    layouts: &[Layout],
    symbols: &HashMap<&str, String>,
    output: &mut output::Output,
) {
    // The return address and the saved frame pointer take 16 bytes together.
    let frame = frame_size(&f.slots, layouts);
    let offsets: Vec<_> = slot_offsets(&f.slots, layouts).collect();
    let offset = |slot: Slot| offsets[slot];
    writeln!(out, "\n{}:", symbols[f.name.as_str()]).unwrap();
    out.push_str("    push rbp\n    mov rbp, rsp\n");
    if frame != 0 {
        writeln!(out, "    sub rsp, {frame}").unwrap();
    }
    arguments(0..f.params, &f.slots, &offsets, |reg, pos| {
        writeln!(out, "    mov [rbp - {pos}], {reg}").unwrap();
    });

    for (index, inst) in f.body.iter().enumerate() {
        match *inst {
            Inst::Const(dst, bits) => constant(out, f.slots[dst], offset(dst), bits),
            Inst::Copy(dst, src) => copy_scalar(out, f.slots[src], offset(src), offset(dst)),
            Inst::Cast(dst, src) => cast(out, f.slots[src], offset(src), f.slots[dst], offset(dst)),
            Inst::InitArray(dst, ref values) => {
                let element = f.slots[dst].element().unwrap();
                let (stride, _) = element_layout(element, layouts);
                if let Element::Struct(_) = element {
                    writeln!(out, "    lea rdi, [rbp - {}]\n    cld", offset(dst)).unwrap();
                    for &src in values {
                        sequences::copy_struct(out, offset(src), stride);
                    }
                } else {
                    for (i, &src) in values.iter().enumerate() {
                        copy_scalar(out, f.slots[src], offset(src), offset(dst) - i * stride);
                    }
                }
            }
            Inst::Repeat(dst, value) => sequences::repeat(
                out,
                f.slots[dst],
                offset(dst),
                offset(value),
                layouts,
                index,
            ),
            Inst::InitStruct(dst, ref fields) => {
                for &(field, src) in fields {
                    copy_scalar(out, f.slots[src], offset(src), offset(dst) - field);
                }
            }
            Inst::FieldAddr(dst, base, field) => {
                if f.slots[base].is_ref() {
                    writeln!(out, "    mov rax, [rbp - {}]", offset(base)).unwrap();
                    if field != 0 {
                        writeln!(out, "    add rax, {field}").unwrap();
                    }
                } else {
                    writeln!(out, "    lea rax, [rbp - {}]", offset(base) - field).unwrap();
                }
                writeln!(out, "    mov [rbp - {}], rax", offset(dst)).unwrap();
            }
            Inst::Address(dst, base) => {
                writeln!(out, "    lea rax, [rbp - {}]", offset(base)).unwrap();
                writeln!(out, "    mov [rbp - {}], rax", offset(dst)).unwrap();
            }
            Inst::IndexAddr(dst, base, subscript) => {
                sequences::index(
                    out,
                    f.slots[base],
                    offset(base),
                    offset(subscript),
                    offset(dst),
                    layouts,
                );
            }
            Inst::Slice(dst, base, start, end) => {
                sequences::slice(
                    out,
                    f.slots[base],
                    offset(base),
                    offset(start),
                    offset(end),
                    offset(dst),
                    layouts,
                );
            }
            Inst::Len(dst, base) => {
                copy_scalar(
                    out,
                    Type::I32,
                    sequences::length_offset(offset(base)),
                    offset(dst),
                );
            }
            Inst::Load(dst, ptr) => {
                let a = accumulator(f.slots[dst]);
                writeln!(out, "    mov rax, [rbp - {}]", offset(ptr)).unwrap();
                writeln!(out, "    mov {a}, [rax]").unwrap();
                writeln!(out, "    mov [rbp - {}], {a}", offset(dst)).unwrap();
            }
            Inst::Store(ptr, value) => {
                let c = count(f.slots[value]);
                writeln!(out, "    mov rax, [rbp - {}]", offset(ptr)).unwrap();
                writeln!(out, "    mov {c}, [rbp - {}]", offset(value)).unwrap();
                writeln!(out, "    mov [rax], {c}").unwrap();
            }
            Inst::StoreStruct(ptr, value) => {
                let id = f.slots[value].struct_id().unwrap();
                writeln!(out, "    mov rdi, [rbp - {}]\n    cld", offset(ptr)).unwrap();
                sequences::copy_struct(out, offset(value), layouts[id].size);
            }
            Inst::Unary(dst, op, operand) => {
                let ty = f.slots[operand];
                let a = accumulator(ty);
                writeln!(out, "    mov {a}, [rbp - {}]", offset(operand)).unwrap();
                arithmetic::unary(out, op, ty);
                writeln!(out, "    mov [rbp - {}], {a}", offset(dst)).unwrap();
            }
            Inst::Binary(dst, op, left, right) => {
                let ty = f.slots[left];
                writeln!(out, "    mov {}, [rbp - {}]", accumulator(ty), offset(left)).unwrap();
                writeln!(out, "    mov {}, [rbp - {}]", count(ty), offset(right)).unwrap();
                arithmetic::binary(out, op, ty, index);
                let result = accumulator(f.slots[dst]);
                writeln!(out, "    mov [rbp - {}], {result}", offset(dst)).unwrap();
            }
            Inst::Call(dst, ref callee, ref args) => {
                arguments(args.iter().copied(), &f.slots, &offsets, |reg, pos| {
                    writeln!(out, "    mov {reg}, [rbp - {pos}]").unwrap();
                });
                writeln!(out, "    call {}", symbols[callee.as_str()]).unwrap();
                let result = accumulator(f.slots[dst]);
                writeln!(out, "    mov [rbp - {}], {result}", offset(dst)).unwrap();
            }
            Inst::PrintText(ref text) => output.text(out, text),
            Inst::Bytes(dst, ref text) => output.bytes(out, offset(dst), text),
            Inst::PrintBytes(slice) => output.print_bytes(out, offset(slice)),
            Inst::PrintValue(slot) => output.value(out, f.slots[slot], offset(slot)),
            Inst::Read(dst, slice) => output.read(out, offset(slice), offset(dst)),
            Inst::Write(dst, slice) => output.write(out, offset(slice), offset(dst)),
            Inst::WriteErr(dst, slice) => output.write_err(out, offset(slice), offset(dst)),
            Inst::ArgCount(dst) => {
                out.push_str("    mov eax, [r15]\n");
                writeln!(out, "    mov [rbp - {}], eax", offset(dst)).unwrap();
            }
            Inst::Arg(dst, index) => output.argument(out, offset(index), offset(dst)),
            Inst::Open(dst, path, mode) => output.open(out, mode, offset(path), offset(dst)),
            Inst::OpenChild(dst, dir, name) => {
                output.open_child(out, offset(dir), offset(name), offset(dst));
            }
            Inst::FileRead(dst, fd, slice) => {
                output.file_read(out, offset(fd), offset(slice), offset(dst));
            }
            Inst::FileWrite(dst, fd, slice) => {
                output.file_write(out, offset(fd), offset(slice), offset(dst));
            }
            Inst::Close(dst, fd) => {
                // Linux can release a descriptor even if close reports EINTR.
                writeln!(out, "    mov edi, [rbp - {}]", offset(fd)).unwrap();
                out.push_str("    mov eax, 3\n    syscall\n");
                writeln!(out, "    mov [rbp - {}], eax", offset(dst)).unwrap();
            }
            Inst::Return(src) => {
                let result = accumulator(f.slots[src]);
                writeln!(out, "    mov {result}, [rbp - {}]", offset(src)).unwrap();
                out.push_str("    leave\n    ret\n");
            }
            Inst::JumpIfFalse(cond, label) => {
                writeln!(out, "    cmp dword [rbp - {}], 0", offset(cond)).unwrap();
                writeln!(out, "    je .block${label}").unwrap();
            }
            // A dollar sign keeps local labels distinct from qualified names
            // such as math.block0 when NASM appends them to the function name.
            Inst::Jump(label) => writeln!(out, "    jmp .block${label}").unwrap(),
            Inst::Mark(label) => writeln!(out, ".block${label}:").unwrap(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{frame_size, slot_offsets};
    use crate::ast::{Element, Scalar, Type};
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
            Type::Array(Element::Scalar(Scalar::I32), 3),
            Type::ArrayRef(Element::Scalar(Scalar::I32), 3, false),
            Type::U32,
        ];
        assert_eq!(
            slot_offsets(&slots, &[]).collect::<Vec<_>>(),
            [4, 16, 28, 40, 44]
        );
        assert_eq!(frame_size(&slots, &[]), 48);
        assert_eq!(frame_size(&[], &[]), 0);
        assert_eq!(
            frame_size(
                &[Type::Array(Element::Scalar(Scalar::I32), usize::MAX)],
                &[]
            ),
            usize::MAX
        );
    }

    #[test]
    fn slices_use_aligned_pointer_count_pairs_in_mixed_calls() {
        let slots = [
            Type::U8,
            Type::Slice(Element::Scalar(Scalar::U8), false),
            Type::U64,
            Type::Slice(Element::Scalar(Scalar::I32), true),
        ];
        let offsets: Vec<_> = slot_offsets(&slots, &[]).collect();
        assert_eq!(offsets, [1, 24, 32, 48]);
        let mut parts = Vec::new();
        super::arguments(0..slots.len(), &slots, &offsets, |reg, offset| {
            parts.push((reg, offset));
        });
        assert_eq!(
            parts,
            [
                ("dil", 1),
                ("rsi", 24),
                ("edx", 16),
                ("rcx", 32),
                ("r8", 48),
                ("r9d", 40),
            ]
        );
    }

    #[test]
    fn byte_io_only_emits_the_helpers_it_calls() {
        for (body, read, write) in [
            ("return 0", false, false),
            ("return io.read(&mut data[..])", true, false),
            ("return io.write(&data[..])", false, true),
            (
                "let n = io.read(&mut data[..]) return io.write(&data[..n])",
                true,
                true,
            ),
        ] {
            let source =
                format!("fn main() -> i32 {{ var data: [u8; 65536] = [0; 65536] {body} }}");
            let asm = compile(&source).unwrap().assembly();
            assert_eq!(asm.contains("\nrakit_read:"), read);
            assert_eq!(asm.contains("\nrakit_write:"), write);
            assert!(!asm.contains("\nrakit_print_integer:"));
            assert_eq!(asm.matches("rep stosb").count(), 1);
        }
    }

    #[test]
    fn argument_access_preserves_the_initial_stack_only_when_needed() {
        for (body, save_stack, scan) in [
            ("return 0", false, false),
            ("return env.arg_count()", true, false),
            ("return env.arg(0).len", true, true),
        ] {
            let source = format!("import std.env fn main() -> i32 {{ {body} }}");
            let asm = compile(&source).unwrap().assembly();
            assert_eq!(asm.contains("mov r15, rsp"), save_stack);
            assert_eq!(asm.contains("\nrakit_argument:"), scan);
        }
    }

    #[test]
    fn literal_slices_embed_exact_bytes_without_output_helpers() {
        let asm = compile(r#"fn main() -> i32 { return "Aλ\0".len }"#)
            .unwrap()
            .assembly();
        assert!(asm.contains("db 65, 206, 187, 0\n"));
        assert!(!asm.contains("db 10\n"));
        assert!(!asm.contains("\nrakit_write:"));
    }

    #[test]
    fn file_reads_share_the_read_loop_without_the_stdin_exit_path() {
        let asm = compile(
            r#"import std.fs
               fn main() -> i32 {
                   var data: [u8; 4] = [0; 4]
                   return fs.read(0, &mut data[..])
               }"#,
        )
        .unwrap()
        .assembly();
        assert_eq!(asm.matches("\nrakit_read:").count(), 1);
        assert!(!asm.contains("\nrakit_stdin_failed:"));
        assert!(!asm.contains("\nrakit_open:"));
        assert!(!asm.contains("\nrakit_write:"));
    }

    #[test]
    fn file_writes_use_the_single_write_helper_for_all_calls() {
        let asm = compile(
            r#"import std.fs
               fn main() -> i32 {
                   let fd = fs.create("output.bin")
                   if fd < 0 { return fd }
                   fs.write(fd, "one")
                   fs.write(fd, "two")
                   return fs.close(fd)
               }"#,
        )
        .unwrap()
        .assembly();
        assert_eq!(asm.matches("\nrakit_file_write:").count(), 1);
        assert!(!asm.contains("\nrakit_write:"));
        assert!(!asm.contains("\nrakit_write_fd:"));
    }

    #[test]
    fn file_open_modes_share_one_path_validator() {
        let asm = compile(
            r#"import std.fs
               fn main() -> i32 {
                   fs.open("input.bin")
                   fs.create("output.bin")
                   return fs.append("output.bin")
               }"#,
        )
        .unwrap()
        .assembly();
        assert_eq!(asm.matches("\nrakit_open:").count(), 1);
        assert_eq!(asm.matches("call rakit_open\n").count(), 3);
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

    fn record_layouts() -> [crate::layout::Layout; 2] {
        use crate::ast::{Name, StructDef};
        use crate::layout::Layout;
        use crate::Span;

        let name = |s: &str| Name {
            text: s.to_owned(),
            span: Span::new(0, 0),
        };
        let layout = |packed| {
            Layout::new(&StructDef {
                public: false,
                name: name("Record"),
                packed,
                fields: vec![(name("tag"), Scalar::U8), (name("bits"), Scalar::U64)],
            })
            .unwrap()
        };
        [layout(false), layout(true)]
    }

    #[test]
    fn natural_alignment_and_packed_structs_share_one_frame() {
        let layouts = record_layouts();
        let slots = [
            Type::U8,
            Type::Struct(1),
            Type::Struct(0),
            Type::Array(Element::Scalar(Scalar::I16), 3),
            Type::StructRef(0, false),
            Type::U64,
        ];
        assert_eq!(
            slot_offsets(&slots, &layouts).collect::<Vec<_>>(),
            [1, 10, 32, 38, 48, 56]
        );
        assert_eq!(frame_size(&slots, &layouts), 64);
    }

    #[test]
    fn arrays_use_record_stride_but_borrowed_views_have_fixed_size() {
        let layouts = record_layouts();
        let natural = Element::Struct(0);
        let packed = Element::Struct(1);
        let slots = [
            Type::U8,
            Type::Array(packed, 3),
            Type::Array(natural, 3),
            Type::ArrayRef(natural, 3, false),
            Type::Slice(packed, true),
        ];
        assert_eq!(
            slot_offsets(&slots, &layouts).collect::<Vec<_>>(),
            [1, 28, 80, 88, 104]
        );
        assert_eq!(frame_size(&slots, &layouts), 112);
        let full = Type::Array(natural, 65_536);
        assert_eq!(frame_size(&[full], &layouts), 1 << 20);
        assert!(frame_size(&[full, Type::U8], &layouts) > 1 << 20);
        assert_eq!(
            frame_size(&[Type::Array(packed, usize::MAX)], &layouts),
            usize::MAX
        );
    }

    #[test]
    fn packed_record_repeats_stay_compact_and_indices_use_byte_strides() {
        let asm = compile(
            "packed struct Pair { tag: u8, value: u16 }
             fn get(xs: &[Pair], i: i32) -> i32 { return xs[i].value as i32 }
             fn main() -> i32 {
                 let pairs = [Pair { tag: 1, value: 2 }; 65536]
                 return get(&pairs[1..], 0)
             }",
        )
        .unwrap()
        .assembly();
        assert_eq!(asm.matches("rep movsb").count(), 1);
        assert_eq!(asm.matches("imul rax, rax, 3\n").count(), 2);
        let bounds = asm.find("jae rakit_bounds").unwrap();
        assert!(bounds < asm.find("imul rax, rax, 3").unwrap());
    }

    #[test]
    fn shift_counts_are_checked_before_narrowing_to_cl() {
        let asm = compile(
            "fn shift(value: i64, count: i64) -> i64 { return value >> count }
             fn main() -> i32 { return 0 }",
        )
        .unwrap()
        .assembly();
        assert!(asm.contains("cmp rcx, 64\n    jae rakit_shift\n    sar rax, cl"));
    }

    #[test]
    fn byte_remainders_come_from_ah_after_a_guarded_division() {
        let asm = compile(
            "fn remainder(value: i8, divisor: i8) -> i8 { return value % divisor }
             fn main() -> i32 { return 0 }",
        )
        .unwrap()
        .assembly();
        assert!(asm.contains("test cl, cl\n    jz rakit_div_zero"));
        assert!(asm.contains("cmp cl, -1\n    je rakit_overflow"));
        assert!(asm.contains("cbw\n    idiv cl\n    mov al, ah"));
    }
}
