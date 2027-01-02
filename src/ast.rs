use crate::diagnostic::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scalar {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    Bool,
}

/// Sequence elements own their storage and never contain references.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Element {
    Scalar(Scalar),
    Struct(usize),
}

impl From<Scalar> for Element {
    fn from(value: Scalar) -> Self {
        Self::Scalar(value)
    }
}

impl From<Element> for Type {
    fn from(value: Element) -> Self {
        match value {
            Element::Scalar(s) => s.into(),
            Element::Struct(id) => Type::Struct(id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    I8,
    U8,
    I16,
    U16,
    I32,
    U32,
    I64,
    U64,
    Bool,
    Array(Element, usize),
    Ref(Scalar, bool),
    ArrayRef(Element, usize, bool),
    Slice(Element, bool),
    Struct(usize),
    StructRef(usize, bool),
}

impl From<Scalar> for Type {
    fn from(s: Scalar) -> Self {
        match s {
            Scalar::I32 => Type::I32,
            Scalar::U32 => Type::U32,
            Scalar::I8 => Type::I8,
            Scalar::U8 => Type::U8,
            Scalar::I16 => Type::I16,
            Scalar::U16 => Type::U16,
            Scalar::I64 => Type::I64,
            Scalar::U64 => Type::U64,
            Scalar::Bool => Type::Bool,
        }
    }
}

impl Scalar {
    pub fn bytes(self) -> usize {
        match self {
            Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::Bool => 4,
            Self::I64 | Self::U64 => 8,
        }
    }

    pub fn signed(self) -> bool {
        matches!(self, Self::I8 | Self::I16 | Self::I32 | Self::I64)
    }
}

impl Type {
    pub fn bytes(self) -> usize {
        match self {
            Self::Array(Element::Scalar(element), n) => element.bytes().saturating_mul(n),
            Self::Struct(_) | Self::Array(Element::Struct(_), _) => {
                unreachable!("struct size requires a layout")
            }
            Self::Slice(..) => 16,
            _ if self.is_ref() => 8,
            _ => self.scalar().unwrap().bytes(),
        }
    }

    pub fn signed(self) -> bool {
        self.scalar().is_some_and(Scalar::signed)
    }

    pub fn integer(self) -> bool {
        self != Self::Bool && self.scalar().is_some()
    }

    pub fn struct_id(self) -> Option<usize> {
        match self {
            Self::Struct(id) | Self::StructRef(id, _) => Some(id),
            _ => None,
        }
    }

    pub fn scalar(self) -> Option<Scalar> {
        match self {
            Self::I32 => Some(Scalar::I32),
            Self::U32 => Some(Scalar::U32),
            Self::I8 => Some(Scalar::I8),
            Self::U8 => Some(Scalar::U8),
            Self::I16 => Some(Scalar::I16),
            Self::U16 => Some(Scalar::U16),
            Self::I64 => Some(Scalar::I64),
            Self::U64 => Some(Scalar::U64),
            Self::Bool => Some(Scalar::Bool),
            _ => None,
        }
    }

    pub fn is_ref(self) -> bool {
        matches!(
            self,
            Self::Ref(..) | Self::ArrayRef(..) | Self::StructRef(..) | Self::Slice(..)
        )
    }

    pub fn len(self) -> Option<usize> {
        match self {
            Self::Array(_, n) | Self::ArrayRef(_, n, _) => Some(n),
            _ => None,
        }
    }

    pub fn element(self) -> Option<Element> {
        match self {
            Self::Array(s, _) | Self::ArrayRef(s, _, _) | Self::Slice(s, _) => Some(s),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unary {
    Neg,
    Not,
    BitNot,
}

/// Short-circuit operators may skip the right operand entirely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Logical {
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binary {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    WrapAdd,
    WrapSub,
    WrapMul,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

#[derive(Debug)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

#[derive(Debug, Default)]
pub struct Module {
    pub constants: Vec<Constant>,
    pub structs: Vec<StructDef>,
    pub functions: Vec<Function>,
}

#[derive(Debug)]
pub struct Constant {
    pub name: Name,
    pub public: bool,
    pub ty: Type,
    pub value: Expr,
}

#[derive(Debug)]
pub struct StructDef {
    pub public: bool,
    pub name: Name,
    pub packed: bool,
    pub fields: Vec<(Name, Scalar)>,
}

#[derive(Debug)]
pub struct Function {
    pub public: bool,
    pub name: Name,
    pub params: Vec<(Name, Type)>,
    pub result: Type,
    pub body: Vec<Stmt>,
}

#[derive(Debug)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum StmtKind {
    Let(Name, Option<Type>, Expr),
    Var(Name, Option<Type>, Expr),
    While(Expr, Vec<Stmt>),
    For(Name, Expr, Expr, Vec<Stmt>),
    Block(Vec<Stmt>),
    Assign(Expr, Expr),
    Update(Expr, Binary, Expr),
    Call(Expr),
    Defer(Box<StmtKind>),
    PrintText(String),
    PrintValue(Expr),
    Break,
    Continue,
    Return(Expr),
    If(Expr, Vec<Stmt>, Vec<Stmt>),
}

#[derive(Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum ExprKind {
    Cast(Box<Expr>, Type),
    Struct(usize, Vec<(Name, Expr)>),
    Field(Box<Expr>, Name),
    SizeOf(usize),
    AlignOf(usize),
    OffsetOf(usize, Name),
    Array(Vec<Expr>),
    Repeat(Box<Expr>, usize),
    Range(Box<Expr>, Option<Box<Expr>>, Option<Box<Expr>>),
    Index(Box<Expr>, Box<Expr>),
    Len(Box<Expr>),
    Borrow(bool, Box<Expr>),
    Deref(Box<Expr>),
    Text(String),
    Byte(u8),
    Int(u64),
    Bool(bool),
    Var(String),
    Call(String, Vec<Expr>),
    Unary(Unary, Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
    Logical(Logical, Box<Expr>, Box<Expr>),
}

impl std::fmt::Display for Type {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Type::I32 => f.write_str("i32"),
            Type::U32 => f.write_str("u32"),
            Type::I8 => f.write_str("i8"),
            Type::U8 => f.write_str("u8"),
            Type::I16 => f.write_str("i16"),
            Type::U16 => f.write_str("u16"),
            Type::I64 => f.write_str("i64"),
            Type::U64 => f.write_str("u64"),
            Type::Bool => f.write_str("bool"),
            Type::Struct(id) => write!(f, "struct#{id}"),
            Type::StructRef(id, m) => write!(f, "&{}struct#{id}", if m { "mut " } else { "" }),
            Type::Array(s, n) => write!(f, "[{}; {n}]", Type::from(s)),
            Type::Slice(s, m) => write!(f, "&{}[{}]", if m { "mut " } else { "" }, Type::from(s)),
            Type::Ref(s, m) => write!(f, "&{}{}", if m { "mut " } else { "" }, Type::from(s)),
            Type::ArrayRef(s, n, m) => {
                write!(f, "&{}{}", if m { "mut " } else { "" }, Type::Array(s, n))
            }
        }
    }
}

impl Binary {
    pub fn is_comparison(self) -> bool {
        matches!(
            self,
            Self::Eq | Self::Ne | Self::Lt | Self::Le | Self::Gt | Self::Ge
        )
    }
}
