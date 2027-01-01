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

#[derive(Debug)]
pub enum Inst {
    Const(Slot, u32),
    Copy(Slot, Slot),
    InitArray(Slot, Vec<Slot>),
    Address(Slot, Slot),
    IndexAddr(Slot, Slot, Slot),
    Load(Slot, Slot),
    Store(Slot, Slot),
    Unary(Slot, Unary, Slot),
    Binary(Slot, Binary, Slot, Slot),
    Call(Slot, String, Vec<Slot>),
    PrintText(String),
    PrintValue(Slot),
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
                    match ty {
                        Type::I32 => writeln!(f, "{}", *bits as i32)?,
                        Type::U32 => writeln!(f, "{bits}")?,
                        Type::Bool => writeln!(f, "{}", *bits != 0)?,
                        _ => unreachable!("only scalar constants exist"),
                    }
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
                Store(ptr, src) => writeln!(f, "  store %{src} -> %{ptr}")?,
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
                PrintText(text) => writeln!(f, "  println {text:?}")?,
                PrintValue(slot) => writeln!(f, "  println %{slot}")?,
                Return(slot) => writeln!(f, "  return %{slot}")?,
                JumpIfFalse(slot, label) => writeln!(f, "  if_false %{slot} jump L{label}")?,
                Jump(label) => writeln!(f, "  jump L{label}")?,
                Mark(label) => writeln!(f, "L{label}:")?,
            }
        }
        writeln!(f, "}}")
    }
}
