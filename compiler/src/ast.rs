use std::fmt;
use std::rc::Rc;

/// A type written in the source: `Num`, `Text?`, `[Num]`, `[Text: Num]`, `Device`.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Num,
    Text,
    Bool,
    Nil,
    Range,
    /// Unknown / not annotated: accepted everywhere (gradual typing).
    Any,
    List(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Optional(Box<Ty>),
    /// Parameter types (None = any count) and return type.
    Fn(Option<Vec<Ty>>, Box<Ty>),
    /// A struct or enum declared in the program.
    Named(String),
    /// An enum case written without its type: `.cool`.
    Case(String),
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Ty::Num => write!(f, "Num"),
            Ty::Text => write!(f, "Text"),
            Ty::Bool => write!(f, "Bool"),
            Ty::Nil => write!(f, "Nil"),
            Ty::Range => write!(f, "Range"),
            Ty::Any => write!(f, "Any"),
            Ty::List(t) => write!(f, "[{t}]"),
            Ty::Map(k, v) => write!(f, "[{k}: {v}]"),
            Ty::Optional(t) => write!(f, "{t}?"),
            Ty::Fn(..) => write!(f, "Fn"),
            Ty::Named(n) => write!(f, "{n}"),
            Ty::Case(c) => write!(f, ".{c}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinOp {
    Add, Sub, Mul, Div, Rem,
    Eq, Ne, Lt, Gt, Le, Ge,
    And, Or,
    /// `a ?? b` — a, unless it is nil.
    Coalesce,
}

#[derive(Debug, Clone, Copy)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Debug, Clone)]
pub enum StrPart {
    Lit(String),
    Expr(Expr),
}

/// Call argument, optionally labeled: `ac(on: true, temp: 23)`.
#[derive(Debug, Clone)]
pub struct Arg {
    pub label: Option<String>,
    pub value: Expr,
}

/// Expressions. The trailing `usize` in each variant is the source line (for diagnostics).
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Str(Vec<StrPart>),
    Bool(bool),
    Nil,
    Var(String, usize),
    List(Vec<Expr>, usize),
    Map(Vec<(Expr, Expr)>, usize),
    Un(UnOp, Box<Expr>, usize),
    Bin(Box<Expr>, BinOp, Box<Expr>, usize),
    /// `a..<b` (exclusive) or `a...b` (inclusive).
    Range(Box<Expr>, Box<Expr>, bool, usize),
    Call(Box<Expr>, Vec<Arg>, usize),
    /// `a.b`, or `a?.b` when the flag is set (nil-safe).
    Field(Box<Expr>, String, bool, usize),
    Index(Box<Expr>, Box<Expr>, usize),
    /// `{ x in x * 2 }` / `{ $0 > 2 }`.
    Closure(Rc<FnDef>),
    /// `.cool` — an enum case.
    Case(String, usize),
    /// `$temp` — a two-way binding to a variable (used by views).
    Binding(String, usize),
}

#[derive(Debug)]
pub struct FnDef {
    pub name: String,
    pub params: Vec<String>,
    pub param_types: Vec<Option<Ty>>,
    pub ret: Option<Ty>,
    pub body: Vec<Stmt>,
    pub line: usize,
}

#[derive(Debug)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<Field>,
    pub methods: Vec<Rc<FnDef>>,
}

#[derive(Debug)]
pub struct Field {
    pub name: String,
    pub mutable: bool,
    pub ty: Option<Ty>,
    pub default: Option<Expr>,
}

#[derive(Debug)]
pub struct EnumDef {
    pub name: String,
    pub cases: Vec<String>,
}

/// Something that can be assigned to.
#[derive(Debug, Clone)]
pub enum Target {
    Var(String),
    Field(Expr, String),
    Index(Expr, Expr),
}

pub type Block = Rc<Vec<Stmt>>;

#[derive(Debug, Clone)]
pub enum Stmt {
    Let { name: String, mutable: bool, ty: Option<Ty>, value: Expr, line: usize },
    /// `x = v`, or `x += v` when `op` is set.
    Assign { target: Target, op: Option<BinOp>, value: Expr, line: usize },
    Expr(Expr),
    If { cond: Expr, then: Vec<Stmt>, els: Option<Vec<Stmt>>, line: usize },
    While { cond: Expr, body: Vec<Stmt>, line: usize },
    For { var: String, iter: Expr, body: Vec<Stmt>, line: usize },
    /// `match v` with `case` arms (several patterns each) and an optional `else`.
    Match { value: Expr, arms: Vec<(Vec<Expr>, Vec<Stmt>)>, els: Option<Vec<Stmt>>, line: usize },
    Fn(Rc<FnDef>),
    Struct(Rc<StructDef>),
    Enum(Rc<EnumDef>),
    Return(Option<Expr>, usize),
    Break,
    Continue,
    /// `after 3 min` — runs the block once, later.
    After { amount: Expr, unit_ms: f64, body: Block, line: usize },
    /// `every 2 sec [times 5]` — runs the block repeatedly.
    Every { amount: Expr, unit_ms: f64, times: Option<Expr>, body: Block, line: usize },
    /// `when cond` — runs the block each time cond becomes true.
    When { cond: Rc<Expr>, body: Block, line: usize },
    /// `view Name` — a SwiftUI-style screen: state plus a tree of components.
    View(Rc<ViewDef>),
}

#[derive(Debug)]
pub struct ViewDef {
    pub name: String,
    /// `state name = value` declarations (name, initial value, line).
    pub states: Vec<(String, Expr, usize)>,
    pub body: Vec<UiNode>,
    pub line: usize,
}

/// One element of a view body.
#[derive(Debug, Clone)]
pub enum UiNode {
    /// `Text("Hi", style: .title)`, `VStack(spacing: 8)` + children, `Button("Go")` + action.
    Comp { kind: String, args: Vec<Arg>, children: Vec<UiNode>, action: Option<Block>, line: usize },
    If { cond: Expr, then: Vec<UiNode>, els: Option<Vec<UiNode>>, line: usize },
    For { var: String, iter: Expr, body: Vec<UiNode>, line: usize },
}
