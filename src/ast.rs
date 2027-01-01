use crate::diagnostic::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scalar {
    I32,
    U32,
    Bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Type {
    I32,
    U32,
    Bool,
    Array(Scalar, usize),
    Ref(Scalar, bool),
    ArrayRef(Scalar, usize, bool),
}

impl From<Scalar> for Type {
    fn from(s: Scalar) -> Self {
        match s {
            Scalar::I32 => Type::I32,
            Scalar::U32 => Type::U32,
            Scalar::Bool => Type::Bool,
        }
    }
}

impl Type {
    pub fn scalar(self) -> Option<Scalar> {
        match self {
            Self::I32 => Some(Scalar::I32),
            Self::U32 => Some(Scalar::U32),
            Self::Bool => Some(Scalar::Bool),
            _ => None,
        }
    }

    pub fn is_ref(self) -> bool {
        matches!(self, Self::Ref(..) | Self::ArrayRef(..))
    }

    pub fn len(self) -> Option<usize> {
        match self {
            Self::Array(_, n) | Self::ArrayRef(_, n, _) => Some(n),
            _ => None,
        }
    }

    pub fn element(self) -> Option<Scalar> {
        match self {
            Self::Array(s, _) | Self::ArrayRef(s, _, _) => Some(s),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unary {
    Neg,
    Not,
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
}

#[derive(Debug)]
pub struct Name {
    pub text: String,
    pub span: Span,
}

#[derive(Debug)]
pub struct Function {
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
    Block(Vec<Stmt>),
    Assign(Expr, Expr),
    Call(Expr),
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
    Array(Vec<Expr>),
    Index(Box<Expr>, Box<Expr>),
    Len(Box<Expr>),
    Borrow(bool, Box<Expr>),
    Deref(Box<Expr>),
    Int(u64),
    Bool(bool),
    Var(String),
    Call(String, Vec<Expr>),
    Unary(Unary, Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
}

impl std::fmt::Display for Type {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Type::I32 => f.write_str("i32"),
            Type::U32 => f.write_str("u32"),
            Type::Bool => f.write_str("bool"),
            Type::Array(s, n) => write!(f, "[{}; {n}]", Type::from(s)),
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
