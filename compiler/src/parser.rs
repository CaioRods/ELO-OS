use std::rc::Rc;

use crate::ast::*;
use crate::error::EloError;
use crate::lexer::{lex_line, Tok, Token, LBRACE_LIT, RBRACE_LIT};

type R<T> = Result<T, EloError>;

pub struct Parser {
    toks: Vec<Token>,
    pos: usize,
}

impl Parser {
    pub fn new(toks: Vec<Token>) -> Self {
        Parser { toks, pos: 0 }
    }

    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }
    fn peek_at(&self, n: usize) -> &Tok {
        &self.toks[(self.pos + n).min(self.toks.len() - 1)].tok
    }
    fn line(&self) -> usize {
        self.toks[self.pos].line
    }
    fn next(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }
    fn is_sym(&self, s: &str) -> bool {
        matches!(self.peek(), Tok::Sym(x) if *x == s)
    }
    fn is_kw(&self, k: &str) -> bool {
        matches!(self.peek(), Tok::Ident(x) if x == k)
    }
    fn describe(&self) -> String {
        match self.peek() {
            Tok::Ident(s) => format!("'{s}'"),
            Tok::Num(n) => format!("number {n}"),
            Tok::Str(_) => "text".into(),
            Tok::Sym(s) => format!("'{s}'"),
            Tok::Newline => "end of line".into(),
            Tok::Indent => "indentation".into(),
            Tok::Dedent => "end of block".into(),
            Tok::Eof => "end of file".into(),
        }
    }
    fn expect_sym(&mut self, s: &str) -> R<()> {
        if self.is_sym(s) {
            self.next();
            Ok(())
        } else {
            Err(EloError::new(self.line(), format!("expected '{s}', found {}", self.describe())))
        }
    }
    fn expect_ident(&mut self, what: &str) -> R<String> {
        match self.peek().clone() {
            Tok::Ident(s) => {
                self.next();
                Ok(s)
            }
            _ => Err(EloError::new(self.line(), format!("expected {what}, found {}", self.describe()))),
        }
    }
    fn expect_newline(&mut self) -> R<()> {
        match self.peek() {
            Tok::Newline => {
                self.next();
                Ok(())
            }
            Tok::Eof | Tok::Dedent => Ok(()),
            _ => Err(EloError::new(self.line(), format!("unexpected {} at end of line", self.describe()))
                .hint("each statement goes on its own line")),
        }
    }

    pub fn program(&mut self) -> R<Vec<Stmt>> {
        let mut v = Vec::new();
        while *self.peek() != Tok::Eof {
            if *self.peek() == Tok::Indent {
                return Err(EloError::new(self.line(), "unexpected indentation"));
            }
            v.push(self.stmt()?);
        }
        Ok(v)
    }

    /// Opens an indented block after a header line.
    fn open_block(&mut self) -> R<()> {
        self.expect_newline()?;
        if *self.peek() != Tok::Indent {
            return Err(EloError::new(self.line(), "expected an indented block")
                .hint("indent the next line with 4 spaces"));
        }
        self.next();
        Ok(())
    }

    /// True (and consumes it) at the end of a block.
    fn close_block(&mut self) -> bool {
        match self.peek() {
            Tok::Dedent => {
                self.next();
                true
            }
            Tok::Eof => true,
            _ => false,
        }
    }

    fn block(&mut self) -> R<Vec<Stmt>> {
        self.open_block()?;
        let mut v = Vec::new();
        while !self.close_block() {
            v.push(self.stmt()?);
        }
        Ok(v)
    }

    /// A type annotation: `Num`, `Text?`, `[Num]`, `[Text: Num]`, `Device`.
    /// Swift spellings (`Int`, `Double`, `String`, `Void`) are accepted as aliases.
    fn parse_type(&mut self) -> R<Ty> {
        let mut t = if self.is_sym("[") {
            self.next();
            let a = self.parse_type()?;
            if self.is_sym(":") {
                self.next();
                let b = self.parse_type()?;
                self.expect_sym("]")?;
                Ty::Map(Box::new(a), Box::new(b))
            } else {
                self.expect_sym("]")?;
                Ty::List(Box::new(a))
            }
        } else {
            let n = self.expect_ident("a type")?;
            match n.as_str() {
                "Num" | "Int" | "Double" | "Float" => Ty::Num,
                "Text" | "String" => Ty::Text,
                "Bool" => Ty::Bool,
                "Nil" | "Void" => Ty::Nil,
                "Range" => Ty::Range,
                "Any" => Ty::Any,
                "Fn" => Ty::Fn(None, Box::new(Ty::Any)),
                _ => Ty::Named(n),
            }
        };
        while self.is_sym("?") {
            self.next();
            t = Ty::Optional(Box::new(t));
        }
        Ok(t)
    }

    fn opt_type(&mut self) -> R<Option<Ty>> {
        if self.is_sym(":") {
            self.next();
            return Ok(Some(self.parse_type()?));
        }
        Ok(None)
    }

    fn unit(&mut self) -> R<f64> {
        let line = self.line();
        let u = self.expect_ident("a time unit")?;
        Ok(match u.as_str() {
            "ms" => 1.0,
            "s" | "sec" | "second" | "seconds" => 1000.0,
            "min" | "minute" | "minutes" => 60_000.0,
            "h" | "hour" | "hours" => 3_600_000.0,
            _ => {
                return Err(EloError::new(line, format!("unknown time unit '{u}'"))
                    .hint("use ms, sec, min or h"))
            }
        })
    }

    /// `fn name(a: T, b: T) -> T` + block. Consumes the `fn` keyword.
    fn fn_def(&mut self) -> R<Rc<FnDef>> {
        let line = self.next().line;
        let name = self.expect_ident("a function name")?;
        self.expect_sym("(")?;
        let (mut params, mut param_types) = (Vec::new(), Vec::new());
        while !self.is_sym(")") {
            params.push(self.expect_ident("a parameter name")?);
            param_types.push(self.opt_type()?);
            if self.is_sym(",") {
                self.next();
            } else {
                break;
            }
        }
        self.expect_sym(")")?;
        let ret = if self.is_sym("->") {
            self.next();
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.block()?;
        Ok(Rc::new(FnDef { name, params, param_types, ret, body, line }))
    }

    fn stmt(&mut self) -> R<Stmt> {
        let line = self.line();
        if let Tok::Ident(k) = self.peek().clone() {
            match k.as_str() {
                "let" | "var" => {
                    self.next();
                    let name = self.expect_ident("a name")?;
                    let ty = self.opt_type()?;
                    self.expect_sym("=")?;
                    let value = self.expr()?;
                    self.expect_newline()?;
                    return Ok(Stmt::Let { name, mutable: k == "var", ty, value, line });
                }
                "fn" => return Ok(Stmt::Fn(self.fn_def()?)),
                "struct" => {
                    self.next();
                    let name = self.expect_ident("a struct name")?;
                    self.open_block()?;
                    let (mut fields, mut methods) = (Vec::new(), Vec::new());
                    while !self.close_block() {
                        if self.is_kw("let") || self.is_kw("var") {
                            let mutable = self.is_kw("var");
                            self.next();
                            let fname = self.expect_ident("a field name")?;
                            let ty = self.opt_type()?;
                            let default = if self.is_sym("=") {
                                self.next();
                                Some(self.expr()?)
                            } else {
                                None
                            };
                            self.expect_newline()?;
                            fields.push(Field { name: fname, mutable, ty, default });
                        } else if self.is_kw("fn") {
                            methods.push(self.fn_def()?);
                        } else {
                            return Err(EloError::new(self.line(), format!("unexpected {} in struct", self.describe()))
                                .hint("a struct holds 'let'/'var' fields and 'fn' methods"));
                        }
                    }
                    return Ok(Stmt::Struct(Rc::new(StructDef { name, fields, methods })));
                }
                "enum" => {
                    self.next();
                    let name = self.expect_ident("an enum name")?;
                    self.open_block()?;
                    let mut cases = Vec::new();
                    while !self.close_block() {
                        if !self.is_kw("case") {
                            return Err(EloError::new(self.line(), "expected 'case' in enum"));
                        }
                        self.next();
                        loop {
                            cases.push(self.expect_ident("a case name")?);
                            if !self.is_sym(",") {
                                break;
                            }
                            self.next();
                        }
                        self.expect_newline()?;
                    }
                    return Ok(Stmt::Enum(Rc::new(EnumDef { name, cases })));
                }
                "if" => return self.if_stmt(),
                "view" => return self.view(),
                "while" => {
                    self.next();
                    let cond = self.expr()?;
                    let body = self.block()?;
                    return Ok(Stmt::While { cond, body, line });
                }
                "for" => {
                    self.next();
                    let var = self.expect_ident("a loop variable")?;
                    if !self.is_kw("in") {
                        return Err(EloError::new(self.line(), "expected 'in'").hint("for item in list"));
                    }
                    self.next();
                    let iter = self.expr()?;
                    let body = self.block()?;
                    return Ok(Stmt::For { var, iter, body, line });
                }
                "match" => {
                    self.next();
                    let value = self.expr()?;
                    self.open_block()?;
                    let (mut arms, mut els) = (Vec::new(), None);
                    while !self.close_block() {
                        if self.is_kw("case") {
                            self.next();
                            let mut pats = vec![self.expr()?];
                            while self.is_sym(",") {
                                self.next();
                                pats.push(self.expr()?);
                            }
                            arms.push((pats, self.block()?));
                        } else if self.is_kw("else") {
                            self.next();
                            els = Some(self.block()?);
                        } else {
                            return Err(EloError::new(self.line(), "expected 'case' or 'else' in match"));
                        }
                    }
                    return Ok(Stmt::Match { value, arms, els, line });
                }
                "return" => {
                    self.next();
                    let v = if matches!(self.peek(), Tok::Newline | Tok::Dedent | Tok::Eof) {
                        None
                    } else {
                        Some(self.expr()?)
                    };
                    self.expect_newline()?;
                    return Ok(Stmt::Return(v, line));
                }
                "break" | "continue" => {
                    self.next();
                    self.expect_newline()?;
                    return Ok(if k == "break" { Stmt::Break } else { Stmt::Continue });
                }
                "after" => {
                    self.next();
                    let amount = self.expr()?;
                    let unit_ms = self.unit()?;
                    let body = Rc::new(self.block()?);
                    return Ok(Stmt::After { amount, unit_ms, body, line });
                }
                "every" => {
                    self.next();
                    let amount = self.expr()?;
                    let unit_ms = self.unit()?;
                    let times = if self.is_kw("times") {
                        self.next();
                        Some(self.expr()?)
                    } else {
                        None
                    };
                    let body = Rc::new(self.block()?);
                    return Ok(Stmt::Every { amount, unit_ms, times, body, line });
                }
                "when" => {
                    self.next();
                    let cond = Rc::new(self.expr()?);
                    let body = Rc::new(self.block()?);
                    return Ok(Stmt::When { cond, body, line });
                }
                _ => {}
            }
        }
        let e = self.expr()?;
        let op = match self.peek() {
            Tok::Sym("=") => Some(None),
            Tok::Sym("+=") => Some(Some(BinOp::Add)),
            Tok::Sym("-=") => Some(Some(BinOp::Sub)),
            Tok::Sym("*=") => Some(Some(BinOp::Mul)),
            Tok::Sym("/=") => Some(Some(BinOp::Div)),
            _ => None,
        };
        if let Some(op) = op {
            self.next();
            let target = match e {
                Expr::Var(n, _) => Target::Var(n),
                Expr::Field(obj, n, false, _) => Target::Field(*obj, n),
                Expr::Index(obj, i, _) => Target::Index(*obj, *i),
                _ => return Err(EloError::new(line, "cannot assign to this expression")),
            };
            let value = self.expr()?;
            self.expect_newline()?;
            return Ok(Stmt::Assign { target, op, value, line });
        }
        self.expect_newline()?;
        Ok(Stmt::Expr(e))
    }

    /// `view Name` + indented `state` lines and components.
    fn view(&mut self) -> R<Stmt> {
        let line = self.next().line;
        let name = self.expect_ident("a view name")?;
        self.open_block()?;
        let (mut states, mut body) = (Vec::new(), Vec::new());
        while !self.close_block() {
            if self.is_kw("state") {
                let l = self.next().line;
                let n = self.expect_ident("a state name")?;
                self.opt_type()?;
                self.expect_sym("=")?;
                let v = self.expr()?;
                self.expect_newline()?;
                states.push((n, v, l));
            } else {
                body.push(self.ui_node()?);
            }
        }
        Ok(Stmt::View(Rc::new(ViewDef { name, states, body, line })))
    }

    fn ui_block(&mut self) -> R<Vec<UiNode>> {
        self.open_block()?;
        let mut v = Vec::new();
        while !self.close_block() {
            v.push(self.ui_node()?);
        }
        Ok(v)
    }

    /// A component line, or `if`/`for` producing components.
    fn ui_node(&mut self) -> R<UiNode> {
        let line = self.line();
        if self.is_kw("if") {
            self.next();
            let cond = self.expr()?;
            let then = self.ui_block()?;
            let els = if self.is_kw("else") {
                self.next();
                if self.is_kw("if") {
                    Some(vec![self.ui_node()?])
                } else {
                    Some(self.ui_block()?)
                }
            } else {
                None
            };
            return Ok(UiNode::If { cond, then, els, line });
        }
        if self.is_kw("for") {
            self.next();
            let var = self.expect_ident("a loop variable")?;
            if !self.is_kw("in") {
                return Err(EloError::new(self.line(), "expected 'in'"));
            }
            self.next();
            let iter = self.expr()?;
            let body = self.ui_block()?;
            return Ok(UiNode::For { var, iter, body, line });
        }
        let kind = self.expect_ident("a component (Text, VStack, Button...)")?;
        if !kind.starts_with(char::is_uppercase) {
            return Err(EloError::new(line, format!("'{kind}' is not a component"))
                .hint("components start with a capital letter: Text, VStack, Toggle, Button..."));
        }
        let args = if self.is_sym("(") {
            self.next();
            self.args()?
        } else {
            Vec::new()
        };
        let has_block = matches!(self.peek(), Tok::Newline) && matches!(self.peek_at(1), Tok::Indent);
        let (mut children, mut action) = (Vec::new(), None);
        if has_block {
            // Buttons take an action (statements); every other component takes children.
            if kind == "Button" {
                action = Some(Rc::new(self.block()?));
            } else {
                children = self.ui_block()?;
            }
        } else {
            self.expect_newline()?;
        }
        Ok(UiNode::Comp { kind, args, children, action, line })
    }

    fn if_stmt(&mut self) -> R<Stmt> {
        let line = self.line();
        self.next(); // if
        let cond = self.expr()?;
        let then = self.block()?;
        let els = if self.is_kw("else") {
            self.next();
            if self.is_kw("if") {
                Some(vec![self.if_stmt()?])
            } else {
                Some(self.block()?)
            }
        } else {
            None
        };
        Ok(Stmt::If { cond, then, els, line })
    }

    // Precedence, lowest first: or, and, not, comparison, ??, range, + -, * / %, unary, postfix.

    pub fn expr(&mut self) -> R<Expr> {
        self.or()
    }

    fn or(&mut self) -> R<Expr> {
        let mut l = self.and()?;
        while self.is_kw("or") {
            let line = self.next().line;
            let r = self.and()?;
            l = Expr::Bin(Box::new(l), BinOp::Or, Box::new(r), line);
        }
        Ok(l)
    }

    fn and(&mut self) -> R<Expr> {
        let mut l = self.not()?;
        while self.is_kw("and") {
            let line = self.next().line;
            let r = self.not()?;
            l = Expr::Bin(Box::new(l), BinOp::And, Box::new(r), line);
        }
        Ok(l)
    }

    fn not(&mut self) -> R<Expr> {
        if self.is_kw("not") || self.is_sym("!") {
            let line = self.next().line;
            return Ok(Expr::Un(UnOp::Not, Box::new(self.not()?), line));
        }
        self.cmp()
    }

    fn cmp(&mut self) -> R<Expr> {
        let l = self.coalesce()?;
        let op = match self.peek() {
            Tok::Sym("==") => BinOp::Eq,
            Tok::Sym("!=") => BinOp::Ne,
            Tok::Sym("<") => BinOp::Lt,
            Tok::Sym(">") => BinOp::Gt,
            Tok::Sym("<=") => BinOp::Le,
            Tok::Sym(">=") => BinOp::Ge,
            _ => return Ok(l),
        };
        let line = self.next().line;
        let r = self.coalesce()?;
        Ok(Expr::Bin(Box::new(l), op, Box::new(r), line))
    }

    fn coalesce(&mut self) -> R<Expr> {
        let l = self.range()?;
        if self.is_sym("??") {
            let line = self.next().line;
            let r = self.coalesce()?;
            return Ok(Expr::Bin(Box::new(l), BinOp::Coalesce, Box::new(r), line));
        }
        Ok(l)
    }

    fn range(&mut self) -> R<Expr> {
        let l = self.add()?;
        let inclusive = match self.peek() {
            Tok::Sym("..<") => false,
            Tok::Sym("...") => true,
            _ => return Ok(l),
        };
        let line = self.next().line;
        let r = self.add()?;
        Ok(Expr::Range(Box::new(l), Box::new(r), inclusive, line))
    }

    fn add(&mut self) -> R<Expr> {
        let mut l = self.mul()?;
        loop {
            let op = match self.peek() {
                Tok::Sym("+") => BinOp::Add,
                Tok::Sym("-") => BinOp::Sub,
                _ => return Ok(l),
            };
            let line = self.next().line;
            let r = self.mul()?;
            l = Expr::Bin(Box::new(l), op, Box::new(r), line);
        }
    }

    fn mul(&mut self) -> R<Expr> {
        let mut l = self.unary()?;
        loop {
            let op = match self.peek() {
                Tok::Sym("*") => BinOp::Mul,
                Tok::Sym("/") => BinOp::Div,
                Tok::Sym("%") => BinOp::Rem,
                _ => return Ok(l),
            };
            let line = self.next().line;
            let r = self.unary()?;
            l = Expr::Bin(Box::new(l), op, Box::new(r), line);
        }
    }

    fn unary(&mut self) -> R<Expr> {
        if self.is_sym("-") {
            let line = self.next().line;
            return Ok(Expr::Un(UnOp::Neg, Box::new(self.unary()?), line));
        }
        self.postfix()
    }

    fn args(&mut self) -> R<Vec<Arg>> {
        let mut args = Vec::new();
        while !self.is_sym(")") {
            let label = match (self.peek().clone(), self.peek_at(1).clone()) {
                (Tok::Ident(n), Tok::Sym(":")) => {
                    self.next();
                    self.next();
                    Some(n)
                }
                _ => None,
            };
            args.push(Arg { label, value: self.expr()? });
            if self.is_sym(",") {
                self.next();
            } else {
                break;
            }
        }
        self.expect_sym(")")?;
        Ok(args)
    }

    fn postfix(&mut self) -> R<Expr> {
        let mut e = self.primary()?;
        loop {
            let line = self.line();
            if self.is_sym("(") {
                self.next();
                e = Expr::Call(Box::new(e), self.args()?, line);
            } else if self.is_sym(".") || self.is_sym("?.") {
                let optional = self.is_sym("?.");
                self.next();
                let name = self.expect_ident("a member name")?;
                e = Expr::Field(Box::new(e), name, optional, line);
            } else if self.is_sym("[") {
                self.next();
                let i = self.expr()?;
                self.expect_sym("]")?;
                e = Expr::Index(Box::new(e), Box::new(i), line);
            } else if self.is_sym("{") {
                // Trailing closure: `list.filter { $0 > 2 }`.
                let c = Arg { label: None, value: self.closure()? };
                e = match e {
                    Expr::Call(f, mut args, l) => {
                        args.push(c);
                        Expr::Call(f, args, l)
                    }
                    other => Expr::Call(Box::new(other), vec![c], line),
                };
            } else {
                return Ok(e);
            }
        }
    }

    /// `{ a, b in expr }` or `{ expr using $0, $1 }`.
    fn closure(&mut self) -> R<Expr> {
        let line = self.line();
        self.expect_sym("{")?;
        let mut params = Vec::new();
        let mut j = 0;
        let has_params = loop {
            match (self.peek_at(j), self.peek_at(j + 1)) {
                (Tok::Ident(_), Tok::Sym(",")) => j += 2,
                (Tok::Ident(_), Tok::Ident(k)) if k == "in" => break true,
                _ => break false,
            }
        };
        if has_params {
            while !self.is_kw("in") {
                params.push(self.expect_ident("a parameter")?);
                if self.is_sym(",") {
                    self.next();
                }
            }
            self.next();
        } else {
            params = vec!["$0".into(), "$1".into(), "$2".into()];
        }
        let body = self.expr()?;
        self.expect_sym("}")?;
        let param_types = vec![None; params.len()];
        Ok(Expr::Closure(Rc::new(FnDef {
            name: "closure".into(),
            params,
            param_types,
            ret: None,
            body: vec![Stmt::Return(Some(body), line)],
            line,
        })))
    }

    fn primary(&mut self) -> R<Expr> {
        let line = self.line();
        match self.peek().clone() {
            Tok::Num(n) => {
                self.next();
                Ok(Expr::Num(n))
            }
            Tok::Str(s) => {
                self.next();
                Ok(Expr::Str(parse_str(&s, line)?))
            }
            Tok::Ident(id) => {
                self.next();
                Ok(match id.as_str() {
                    "true" => Expr::Bool(true),
                    "false" => Expr::Bool(false),
                    "nil" => Expr::Nil,
                    _ => Expr::Var(id, line),
                })
            }
            Tok::Sym("(") => {
                self.next();
                let e = self.expr()?;
                self.expect_sym(")")?;
                Ok(e)
            }
            Tok::Sym("[") => {
                self.next();
                if self.is_sym(":") {
                    self.next();
                    self.expect_sym("]")?;
                    return Ok(Expr::Map(Vec::new(), line));
                }
                if self.is_sym("]") {
                    self.next();
                    return Ok(Expr::List(Vec::new(), line));
                }
                let first = self.expr()?;
                if self.is_sym(":") {
                    self.next();
                    let mut pairs = vec![(first, self.expr()?)];
                    while self.is_sym(",") {
                        self.next();
                        if self.is_sym("]") {
                            break;
                        }
                        let k = self.expr()?;
                        self.expect_sym(":")?;
                        pairs.push((k, self.expr()?));
                    }
                    self.expect_sym("]")?;
                    return Ok(Expr::Map(pairs, line));
                }
                let mut items = vec![first];
                while self.is_sym(",") {
                    self.next();
                    if self.is_sym("]") {
                        break;
                    }
                    items.push(self.expr()?);
                }
                self.expect_sym("]")?;
                Ok(Expr::List(items, line))
            }
            Tok::Sym("{") => self.closure(),
            Tok::Sym(".") => {
                self.next();
                Ok(Expr::Case(self.expect_ident("an enum case")?, line))
            }
            Tok::Sym("$") => {
                self.next();
                match self.peek().clone() {
                    Tok::Num(n) => {
                        self.next();
                        Ok(Expr::Var(format!("${n}"), line))
                    }
                    Tok::Ident(name) => {
                        self.next();
                        Ok(Expr::Binding(name, line))
                    }
                    _ => Err(EloError::new(line, "expected a number after '$'").hint("use $0, $1 inside a closure")),
                }
            }
            _ => Err(EloError::new(line, format!("expected a value, found {}", self.describe()))),
        }
    }
}

/// Byte index of the `}` closing the `{` at `open`, skipping nested braces and strings.
fn matching_brace(s: &str, open: usize) -> Option<usize> {
    let (mut depth, mut inner, mut escaped) = (0usize, false, false);
    for (i, c) in s[open..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '"' => inner = !inner,
            '{' if !inner => depth += 1,
            '}' if !inner => {
                depth -= 1;
                if depth == 0 {
                    return Some(open + i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Splits "Hello {name}!" into literal and expression parts.
fn parse_str(s: &str, line: usize) -> R<Vec<StrPart>> {
    let unescape = |t: &str| t.replace(LBRACE_LIT, "{").replace(RBRACE_LIT, "}");
    let mut parts = Vec::new();
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        let close = matching_brace(rest, open).ok_or_else(|| {
            EloError::new(line, "missing '}' in text").hint("write \\{ for a literal brace")
        })?;
        if open > 0 {
            parts.push(StrPart::Lit(unescape(&rest[..open])));
        }
        let mut toks = Vec::new();
        lex_line(&rest[open + 1..close], line, &mut toks)?;
        toks.push(Token { tok: Tok::Eof, line });
        let mut p = Parser::new(toks);
        let e = p.expr()?;
        if *p.peek() != Tok::Eof {
            return Err(EloError::new(line, "invalid expression inside {}"));
        }
        parts.push(StrPart::Expr(e));
        rest = &rest[close + 1..];
    }
    if !rest.is_empty() {
        parts.push(StrPart::Lit(unescape(rest)));
    }
    Ok(parts)
}
