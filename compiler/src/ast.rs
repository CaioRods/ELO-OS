use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinOp {
    Add, Sub, Mul, Div, Rem,
    Eq, Ne, Lt, Gt, Le, Ge,
    And, Or,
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

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    Str(Vec<StrPart>),
    Bool(bool),
    Nil,
    Var(String, usize),
    Un(UnOp, Box<Expr>, usize),
    Bin(Box<Expr>, BinOp, Box<Expr>, usize),
    Call(Box<Expr>, Vec<Expr>, usize),
}

#[derive(Debug)]
pub struct FnDef {
    pub name: String,
    pub params: Vec<String>,
    pub body: Vec<Stmt>,
}

pub type Block = Rc<Vec<Stmt>>;

#[derive(Debug, Clone)]
pub enum Stmt {
    Let { name: String, mutable: bool, value: Expr },
    Assign { name: String, value: Expr, line: usize },
    Expr(Expr),
    If { cond: Expr, then: Vec<Stmt>, els: Option<Vec<Stmt>>, line: usize },
    While { cond: Expr, body: Vec<Stmt>, line: usize },
    Fn(Rc<FnDef>),
    Return(Option<Expr>),
    /// `after 3 min` — runs the block once, later.
    After { amount: Expr, unit_ms: f64, body: Block, line: usize },
    /// `every 2 sec [times 5]` — runs the block repeatedly.
    Every { amount: Expr, unit_ms: f64, times: Option<Expr>, body: Block, line: usize },
    /// `when cond` — runs the block each time cond becomes true.
    When { cond: Expr, body: Block },
}
