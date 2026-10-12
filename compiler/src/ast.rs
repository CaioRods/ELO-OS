use std::rc::Rc;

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
}

#[derive(Debug)]
pub struct FnDef {
    pub name: String,
    pub params: Vec<String>,
    pub body: Vec<Stmt>,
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
    Let { name: String, mutable: bool, value: Expr },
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
    Return(Option<Expr>),
    Break,
    Continue,
    /// `after 3 min` — runs the block once, later.
    After { amount: Expr, unit_ms: f64, body: Block, line: usize },
    /// `every 2 sec [times 5]` — runs the block repeatedly.
    Every { amount: Expr, unit_ms: f64, times: Option<Expr>, body: Block, line: usize },
    /// `when cond` — runs the block each time cond becomes true.
    When { cond: Rc<Expr>, body: Block },
}
