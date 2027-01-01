//! Shared signatures for the module loader, type checker and IR lowering.
use crate::ast::{Element, Scalar, Type};
use crate::ir::{Inst, OpenMode, Slot};

pub const BYTES: Type = Type::Slice(Element::Scalar(Scalar::U8), false);
const BUFFER: Type = Type::Slice(Element::Scalar(Scalar::U8), true);

pub struct Builtin {
    name: &'static str,
    pub params: &'static [Type],
    pub result: Type,
    pub lower: fn(Slot, &[Slot]) -> Inst,
}

const FUNCTIONS: &[Builtin] = &[
    Builtin {
        name: "std.env.arg_count",
        params: &[],
        result: Type::I32,
        lower: |dst, _| Inst::ArgCount(dst),
    },
    Builtin {
        name: "std.env.arg",
        params: &[Type::I32],
        result: BYTES,
        lower: |dst, args| Inst::Arg(dst, args[0]),
    },
    Builtin {
        name: "std.fs.open",
        params: &[BYTES],
        result: Type::I32,
        lower: |dst, args| Inst::Open(dst, args[0], OpenMode::Read),
    },
    Builtin {
        name: "std.fs.open_child",
        params: &[Type::I32, BYTES],
        result: Type::I32,
        lower: |dst, args| Inst::OpenChild(dst, args[0], args[1]),
    },
    Builtin {
        name: "std.fs.create",
        params: &[BYTES],
        result: Type::I32,
        lower: |dst, args| Inst::Open(dst, args[0], OpenMode::Create),
    },
    Builtin {
        name: "std.fs.append",
        params: &[BYTES],
        result: Type::I32,
        lower: |dst, args| Inst::Open(dst, args[0], OpenMode::Append),
    },
    Builtin {
        name: "std.fs.write",
        params: &[Type::I32, BYTES],
        result: Type::I32,
        lower: |dst, args| Inst::FileWrite(dst, args[0], args[1]),
    },
    Builtin {
        name: "std.fs.read",
        params: &[Type::I32, BUFFER],
        result: Type::I32,
        lower: |dst, args| Inst::FileRead(dst, args[0], args[1]),
    },
    Builtin {
        name: "std.fs.close",
        params: &[Type::I32],
        result: Type::I32,
        lower: |dst, args| Inst::Close(dst, args[0]),
    },
    Builtin {
        name: "std.io.read",
        params: &[BUFFER],
        result: Type::I32,
        lower: |dst, args| Inst::Read(dst, args[0]),
    },
    Builtin {
        name: "std.io.write",
        params: &[BYTES],
        result: Type::I32,
        lower: |dst, args| Inst::Write(dst, args[0]),
    },
    Builtin {
        name: "std.io.write_err",
        params: &[BYTES],
        result: Type::I32,
        lower: |dst, args| Inst::WriteErr(dst, args[0]),
    },
];

pub fn exports(module: &str) -> impl Iterator<Item = &'static str> + '_ {
    FUNCTIONS.iter().filter_map(move |function| {
        let (path, member) = function.name.rsplit_once('.')?;
        (path == module).then_some(member)
    })
}

pub fn lookup(name: &str) -> Option<&'static Builtin> {
    FUNCTIONS.iter().find(|function| function.name == name)
}
