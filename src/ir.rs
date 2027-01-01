use crate::ast::{Binary, Type, Unary};

pub type Slot = usize;
pub type Label = usize;

#[derive(Debug)]
pub struct Function {
    pub name: String,
    pub params: usize,
    pub result: Type,
    pub slots: Vec<Type>,
    pub body: Vec<Inst>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    Read,
    Create,
    Append,
}

#[derive(Debug, Clone)]
pub enum Inst {
    Const(Slot, u64),
    InitStruct(Slot, Vec<(usize, Slot)>),
    FieldAddr(Slot, Slot, usize),
    Copy(Slot, Slot),
    Cast(Slot, Slot),
    InitArray(Slot, Vec<Slot>),
    Repeat(Slot, Slot),
    Slice(Slot, Slot, Slot, Slot),
    Len(Slot, Slot),
    Address(Slot, Slot),
    IndexAddr(Slot, Slot, Slot),
    Load(Slot, Slot),
    Store(Slot, Slot),
    StoreStruct(Slot, Slot),
    Unary(Slot, Unary, Slot),
    Binary(Slot, Binary, Slot, Slot),
    Call(Slot, String, Vec<Slot>),
    Bytes(Slot, String),
    ArgCount(Slot),
    Arg(Slot, Slot),
    Open(Slot, Slot, OpenMode),
    OpenChild(Slot, Slot, Slot),
    FileWrite(Slot, Slot, Slot),
    FileRead(Slot, Slot, Slot),
    Close(Slot, Slot),
    PrintBytes(Slot),
    PrintText(String),
    PrintValue(Slot),
    Read(Slot, Slot),
    Write(Slot, Slot),
    WriteErr(Slot, Slot),
    Return(Slot),
    JumpIfFalse(Slot, Label),
    Jump(Label),
    Mark(Label),
}

impl std::fmt::Display for Function {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "fn {}(", self.name)?;
        for (i, ty) in self.slots[..self.params].iter().enumerate() {
            if i != 0 {
                write!(f, ", ")?;
            }
            write!(f, "%{i}: {ty}")?;
        }
        writeln!(f, ") -> {} {{", self.result)?;
        for inst in &self.body {
            use Inst::*;
            match inst {
                Const(dst, bits) => {
                    let ty = self.slots[*dst];
                    write!(f, "  %{dst}: {ty} = const ")?;
                    if ty == Type::Bool {
                        writeln!(f, "{}", *bits != 0)?;
                    } else if ty.signed() {
                        let shift = 64 - ty.bytes() * 8;
                        writeln!(f, "{}", ((*bits << shift) as i64) >> shift)?;
                    } else {
                        writeln!(f, "{bits}")?;
                    }
                }
                FieldAddr(dst, base, offset) => writeln!(
                    f,
                    "  %{dst}: {} = field_addr %{base} + {offset}",
                    self.slots[*dst]
                )?,
                InitStruct(dst, values) => {
                    write!(f, "  %{dst}: {} = {{", self.slots[*dst])?;
                    for (i, (offset, value)) in values.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "+{offset}: %{value}")?;
                    }
                    writeln!(f, "}}")?;
                }
                Cast(dst, src) => {
                    writeln!(f, "  %{dst}: {} = cast_checked %{src}", self.slots[*dst])?
                }
                Copy(dst, src) => writeln!(f, "  %{dst}: {} = copy %{src}", self.slots[*dst])?,
                Address(dst, src) => {
                    writeln!(f, "  %{dst}: {} = address %{src}", self.slots[*dst])?
                }
                IndexAddr(dst, src, index) => writeln!(
                    f,
                    "  %{dst}: {} = index_checked %{src}, %{index}",
                    self.slots[*dst]
                )?,
                Load(dst, src) => writeln!(f, "  %{dst}: {} = load %{src}", self.slots[*dst])?,
                StoreStruct(ptr, src) => writeln!(f, "  store_struct %{src} -> %{ptr}")?,
                Store(ptr, src) => writeln!(f, "  store %{src} -> %{ptr}")?,
                Slice(dst, base, start, end) => writeln!(
                    f,
                    "  %{dst}: {} = slice_checked %{base}, %{start}..%{end}",
                    self.slots[*dst]
                )?,
                Len(dst, base) => writeln!(f, "  %{dst}: i32 = len %{base}")?,
                Repeat(dst, value) => {
                    writeln!(f, "  %{dst}: {} = repeat %{value}", self.slots[*dst])?
                }
                InitArray(dst, values) => {
                    write!(f, "  %{dst}: {} = [", self.slots[*dst])?;
                    for (i, value) in values.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "%{value}")?;
                    }
                    writeln!(f, "]")?;
                }
                Unary(dst, op, value) => {
                    writeln!(f, "  %{dst}: {} = {op:?} %{value}", self.slots[*dst])?
                }
                Binary(dst, op, a, b) => {
                    writeln!(f, "  %{dst}: {} = {op:?} %{a}, %{b}", self.slots[*dst])?
                }
                Call(dst, callee, args) => {
                    write!(f, "  %{dst}: {} = call {callee}(", self.slots[*dst])?;
                    for (i, arg) in args.iter().enumerate() {
                        if i != 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "%{arg}")?;
                    }
                    writeln!(f, ")")?;
                }
                Bytes(dst, text) => writeln!(f, "  %{dst}: &[u8] = bytes {text:?}")?,
                ArgCount(dst) => writeln!(f, "  %{dst}: i32 = env.arg_count")?,
                Arg(dst, index) => writeln!(f, "  %{dst}: &[u8] = env.arg %{index}")?,
                Open(dst, path, mode) => {
                    let name = match mode {
                        OpenMode::Read => "open",
                        OpenMode::Create => "create",
                        OpenMode::Append => "append",
                    };
                    writeln!(f, "  %{dst}: i32 = fs.{name} %{path}")?
                }
                OpenChild(dst, dir, name) => {
                    writeln!(f, "  %{dst}: i32 = fs.open_child %{dir}, %{name}")?
                }
                FileWrite(dst, fd, buf) => writeln!(f, "  %{dst}: i32 = fs.write %{fd}, %{buf}")?,
                FileRead(dst, fd, buf) => writeln!(f, "  %{dst}: i32 = fs.read %{fd}, %{buf}")?,
                Close(dst, fd) => writeln!(f, "  %{dst}: i32 = fs.close %{fd}")?,
                PrintBytes(slot) => writeln!(f, "  println_bytes %{slot}")?,
                WriteErr(dst, buf) => writeln!(f, "  %{dst}: i32 = io.write_err %{buf}")?,
                PrintText(text) => writeln!(f, "  println {text:?}")?,
                PrintValue(slot) => writeln!(f, "  println %{slot}")?,
                Read(dst, buf) => writeln!(f, "  %{dst}: i32 = io.read %{buf}")?,
                Write(dst, buf) => writeln!(f, "  %{dst}: i32 = io.write %{buf}")?,
                Return(slot) => writeln!(f, "  return %{slot}")?,
                JumpIfFalse(slot, label) => writeln!(f, "  if_false %{slot} jump L{label}")?,
                Jump(label) => writeln!(f, "  jump L{label}")?,
                Mark(label) => writeln!(f, "L{label}:")?,
            }
        }
        writeln!(f, "}}")
    }
}
