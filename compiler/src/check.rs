//! Static checker: reads the whole program before it runs and reports every problem it can
//! prove — undefined names, wrong types, missing fields, constants being changed, wrong
//! returns, non-exhaustive matches. Typing is gradual: annotations are enforced, missing
//! ones are inferred, and anything unknown is `Any` (accepted everywhere).

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;
use crate::error::EloError;

const BUILTINS: [&str; 13] = ["print", "text", "num", "round", "floor", "ceil", "abs", "sqrt", "min", "max", "type", "range", "clock"];

#[derive(Clone)]
struct Var {
    ty: Ty,
    mutable: bool,
}

struct Checker {
    scopes: Vec<HashMap<String, Var>>,
    structs: HashMap<String, Rc<StructDef>>,
    enums: HashMap<String, Rc<EnumDef>>,
    fns: HashMap<String, Rc<FnDef>>,
    /// Expected return type of each enclosing function (None = not annotated).
    rets: Vec<Option<Ty>>,
    loops: usize,
    errors: Vec<EloError>,
}

/// Checks a program; returns its errors sorted by line (empty = OK).
pub fn check(prog: &[Stmt]) -> Vec<EloError> {
    let mut c = Checker {
        scopes: vec![HashMap::new()],
        structs: HashMap::new(),
        enums: HashMap::new(),
        fns: HashMap::new(),
        rets: Vec::new(),
        loops: 0,
        errors: Vec::new(),
    };
    c.block(prog);
    c.errors.sort_by_key(|e| e.line);
    c.errors
}

fn fn_ty(def: &FnDef) -> Ty {
    let params = def.param_types.iter().map(|t| t.clone().unwrap_or(Ty::Any)).collect();
    Ty::Fn(Some(params), Box::new(def.ret.clone().unwrap_or(Ty::Any)))
}

fn unwrap_opt(t: &Ty) -> &Ty {
    match t {
        Ty::Optional(i) => i,
        t => t,
    }
}

/// Common type of two values (list items, `??` sides); Any when they differ.
fn unify(a: &Ty, b: &Ty) -> Ty {
    if a == b {
        a.clone()
    } else {
        Ty::Any
    }
}

/// Statements that always end in `return` on every path.
fn always_returns(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|s| match s {
        Stmt::Return(..) => true,
        Stmt::If { then, els: Some(e), .. } => always_returns(then) && always_returns(e),
        Stmt::Match { arms, els: Some(e), .. } => arms.iter().all(|(_, b)| always_returns(b)) && always_returns(e),
        _ => false,
    })
}

impl Checker {
    fn err(&mut self, line: usize, msg: impl Into<String>) {
        self.errors.push(EloError::new(line, msg));
    }

    fn err_hint(&mut self, line: usize, msg: impl Into<String>, hint: impl Into<String>) {
        self.errors.push(EloError::new(line, msg).hint(hint));
    }

    fn lookup(&self, name: &str) -> Option<&Var> {
        self.scopes.iter().rev().find_map(|s| s.get(name))
    }

    fn declare(&mut self, name: &str, ty: Ty, mutable: bool) {
        self.scopes.last_mut().unwrap().insert(name.to_string(), Var { ty, mutable });
    }

    fn scoped<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.scopes.push(HashMap::new());
        let r = f(self);
        self.scopes.pop();
        r
    }

    fn undefined(&mut self, name: &str, line: usize) {
        let mut names: Vec<String> = self.scopes.iter().flat_map(|s| s.keys().cloned()).collect();
        names.extend(BUILTINS.iter().map(|s| s.to_string()));
        names.extend(self.structs.keys().cloned());
        names.extend(self.enums.keys().cloned());
        let best = names.into_iter().filter(|n| distance(n, name) <= 2).min_by_key(|n| distance(n, name));
        let hint = match best {
            Some(s) => format!("did you mean '{s}'?"),
            None => format!("declare it first: let {name} = ..."),
        };
        self.err_hint(line, format!("'{name}' is not defined"), hint);
    }

    /// Can a value of type `a` go where `e` is expected?
    fn compat(&self, e: &Ty, a: &Ty) -> bool {
        match (e, a) {
            (Ty::Any, _) | (_, Ty::Any) => true,
            (Ty::Optional(_), Ty::Nil) => true,
            (Ty::Optional(x), Ty::Optional(y)) => self.compat(x, y),
            (Ty::Optional(x), y) => self.compat(x, y),
            (Ty::Named(n), Ty::Case(c)) => self.enums.get(n).is_some_and(|d| d.cases.contains(c)),
            (Ty::Case(_), Ty::Named(n)) => self.enums.contains_key(n),
            (Ty::List(x), Ty::List(y)) => self.compat(x, y),
            (Ty::Map(a, b), Ty::Map(c, d)) => self.compat(a, c) && self.compat(b, d),
            (Ty::Fn(..), Ty::Fn(..)) => true,
            (x, y) => x == y,
        }
    }

    /// Declares the functions, structs and enums of a block up front, so order doesn't matter.
    fn hoist(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            match s {
                Stmt::Fn(d) => {
                    self.fns.insert(d.name.clone(), d.clone());
                    self.declare(&d.name, fn_ty(d), false);
                }
                Stmt::Struct(d) => {
                    self.structs.insert(d.name.clone(), d.clone());
                }
                Stmt::Enum(d) => {
                    self.enums.insert(d.name.clone(), d.clone());
                }
                _ => {}
            }
        }
    }

    fn block(&mut self, stmts: &[Stmt]) {
        self.hoist(stmts);
        for s in stmts {
            self.stmt(s);
        }
    }

    fn cond(&mut self, e: &Expr, line: usize, what: &str) {
        let t = self.infer(e);
        if !self.compat(&Ty::Bool, &t) {
            self.err_hint(line, format!("{what} must be a Bool, got {t}"), "compare it, e.g. x > 0 or x == nil");
        }
    }

    fn func(&mut self, def: &FnDef, this: Option<&str>) {
        self.scoped(|c| {
            if let Some(s) = this {
                c.declare("self", Ty::Named(s.to_string()), false);
            }
            for (p, t) in def.params.iter().zip(&def.param_types) {
                c.declare(p, t.clone().unwrap_or(Ty::Any), false);
            }
            c.rets.push(def.ret.clone());
            let saved = std::mem::replace(&mut c.loops, 0);
            c.block(&def.body);
            c.loops = saved;
            c.rets.pop();
        });
        if let Some(r) = &def.ret {
            if *r != Ty::Nil && *r != Ty::Any && !always_returns(&def.body) {
                self.err_hint(def.line, format!("'{}' must return a {r} on every path", def.name), "add a return at the end");
            }
        }
    }

    fn root_var(e: &Expr) -> Option<&str> {
        match e {
            Expr::Var(n, _) => Some(n),
            Expr::Field(o, ..) | Expr::Index(o, ..) => Self::root_var(o),
            _ => None,
        }
    }

    fn check_root_mutable(&mut self, obj: &Expr, line: usize) {
        if let Some(r) = Self::root_var(obj) {
            if r != "self" && self.lookup(r).is_some_and(|v| !v.mutable) {
                let r = r.to_string();
                self.err_hint(line, format!("'{r}' is a constant"), format!("declare it with 'var {r}' to change it"));
            }
        }
    }

    fn target_ty(&mut self, t: &Target, line: usize) -> Ty {
        match t {
            Target::Var(n) => match self.lookup(n).cloned() {
                Some(v) => {
                    if !v.mutable {
                        self.err_hint(line, format!("'{n}' is a constant"), format!("declare it with 'var {n}' to change it"));
                    }
                    v.ty
                }
                None => {
                    self.undefined(n, line);
                    Ty::Any
                }
            },
            Target::Field(obj, name) => {
                self.check_root_mutable(obj, line);
                match self.infer(obj) {
                    Ty::Named(s) if self.structs.contains_key(&s) => {
                        let def = self.structs[&s].clone();
                        match def.fields.iter().find(|f| f.name == *name) {
                            Some(f) if !f.mutable => {
                                self.err_hint(line, format!("'{name}' is a 'let' field of {s}"), "declare the field with 'var' to change it");
                                f.ty.clone().unwrap_or(Ty::Any)
                            }
                            Some(f) => f.ty.clone().unwrap_or(Ty::Any),
                            None => {
                                self.err(line, format!("{s} has no field '{name}'"));
                                Ty::Any
                            }
                        }
                    }
                    Ty::Any => Ty::Any,
                    t => {
                        self.err(line, format!("cannot set '{name}' on a {t}"));
                        Ty::Any
                    }
                }
            }
            Target::Index(obj, i) => {
                self.check_root_mutable(obj, line);
                let it = self.infer(i);
                match self.infer(obj) {
                    Ty::List(t) => {
                        if !self.compat(&Ty::Num, &it) {
                            self.err(line, format!("list index must be a Num, got {it}"));
                        }
                        *t
                    }
                    Ty::Map(_, v) => *v,
                    Ty::Any => Ty::Any,
                    t => {
                        self.err(line, format!("cannot index into a {t}"));
                        Ty::Any
                    }
                }
            }
        }
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let { name, mutable, ty, value, line } => {
                let t = self.infer(value);
                let declared = match ty {
                    Some(ann) => {
                        if !self.compat(ann, &t) {
                            self.err(*line, format!("cannot use a {t} as '{name}: {ann}'"));
                        }
                        ann.clone()
                    }
                    None => match t {
                        Ty::Nil => Ty::Optional(Box::new(Ty::Any)),
                        Ty::Case(_) => Ty::Any,
                        t => t,
                    },
                };
                self.declare(name, declared, *mutable);
            }
            Stmt::Assign { target, op, value, line } => {
                let tt = self.target_ty(target, *line);
                let vt = self.infer(value);
                let result = match op {
                    Some(op) => self.binop_ty(*op, unwrap_opt(&tt).clone(), vt, *line),
                    None => vt,
                };
                if !self.compat(&tt, &result) {
                    self.err(*line, format!("cannot assign a {result} where a {tt} is expected"));
                }
            }
            Stmt::Expr(e) => {
                self.infer(e);
            }
            Stmt::If { cond, then, els, line } => {
                self.cond(cond, *line, "an if condition");
                self.scoped(|c| c.block(then));
                if let Some(e) = els {
                    self.scoped(|c| c.block(e));
                }
            }
            Stmt::While { cond, body, line } => {
                self.cond(cond, *line, "a while condition");
                self.loops += 1;
                self.scoped(|c| c.block(body));
                self.loops -= 1;
            }
            Stmt::For { var, iter, body, line } => {
                let item = match self.infer(iter) {
                    Ty::List(t) => *t,
                    Ty::Range => Ty::Num,
                    Ty::Text => Ty::Text,
                    Ty::Map(k, _) => *k,
                    Ty::Any => Ty::Any,
                    t => {
                        self.err_hint(*line, format!("cannot loop over a {t}"), "loop over a list, a range like 0..<10, a text or a map");
                        Ty::Any
                    }
                };
                self.loops += 1;
                self.scoped(|c| {
                    c.declare(var, item, false);
                    c.block(body);
                });
                self.loops -= 1;
            }
            Stmt::Match { value, arms, els, line } => {
                let vt = self.infer(value);
                let enum_def = match &vt {
                    Ty::Named(n) => self.enums.get(n).cloned(),
                    _ => None,
                };
                let mut seen: Vec<String> = Vec::new();
                for (pats, body) in arms {
                    for p in pats {
                        match (p, &enum_def) {
                            (Expr::Case(c, l), Some(d)) => {
                                if !d.cases.contains(c) {
                                    self.err_hint(*l, format!("{} has no case '.{c}'", d.name), format!("cases: {}", d.cases.join(", ")));
                                }
                                seen.push(c.clone());
                            }
                            _ => {
                                let pt = self.infer(p);
                                let ok = (pt == Ty::Range && self.compat(&Ty::Num, &vt)) || self.compat(&vt, &pt) || self.compat(&pt, &vt);
                                if !ok {
                                    self.err(*line, format!("a case of type {pt} can never match a {vt}"));
                                }
                            }
                        }
                    }
                    self.scoped(|c| c.block(body));
                }
                match els {
                    Some(b) => self.scoped(|c| c.block(b)),
                    None => {
                        if let Some(d) = enum_def {
                            let missing: Vec<String> = d.cases.iter().filter(|c| !seen.contains(c)).map(|c| format!(".{c}")).collect();
                            if !missing.is_empty() {
                                self.err_hint(*line, format!("match on {} is missing {}", d.name, missing.join(", ")), "add those cases, or an 'else'");
                            }
                        } else {
                            self.err_hint(*line, format!("match on a {vt} needs an 'else'"), "only enums can be matched without 'else'");
                        }
                    }
                }
            }
            Stmt::Fn(def) => {
                if !self.fns.contains_key(&def.name) || self.lookup(&def.name).is_none() {
                    self.fns.insert(def.name.clone(), def.clone());
                    self.declare(&def.name, fn_ty(def), false);
                }
                self.func(def, None);
            }
            Stmt::Struct(def) => {
                self.structs.insert(def.name.clone(), def.clone());
                for f in &def.fields {
                    if let (Some(d), Some(t)) = (&f.default, &f.ty) {
                        let dt = self.infer(d);
                        if !self.compat(t, &dt) {
                            self.err(def.methods.first().map_or(0, |m| m.line), format!("default of '{}' is a {dt}, not a {t}", f.name));
                        }
                    }
                }
                for m in &def.methods {
                    self.func(m, Some(&def.name));
                }
            }
            Stmt::Enum(def) => {
                self.enums.insert(def.name.clone(), def.clone());
            }
            Stmt::Return(e, line) => {
                let t = match e {
                    Some(e) => self.infer(e),
                    None => Ty::Nil,
                };
                match self.rets.last().cloned() {
                    None => self.err(*line, "'return' outside a function"),
                    Some(Some(exp)) => {
                        if !self.compat(&exp, &t) {
                            self.err(*line, format!("this function returns {exp}, not {t}"));
                        }
                    }
                    Some(None) => {}
                }
            }
            Stmt::Break | Stmt::Continue => {
                if self.loops == 0 {
                    self.err(0, "'break'/'continue' outside a loop");
                }
            }
            Stmt::After { amount, body, line, .. } | Stmt::Every { amount, body, line, .. } => {
                let t = self.infer(amount);
                if !self.compat(&Ty::Num, &t) {
                    self.err(*line, format!("a time amount must be a Num, got {t}"));
                }
                if let Stmt::Every { times: Some(n), .. } = s {
                    let t = self.infer(n);
                    if !self.compat(&Ty::Num, &t) {
                        self.err(*line, format!("'times' must be a Num, got {t}"));
                    }
                }
                self.scoped(|c| c.block(body));
            }
            Stmt::When { cond, body, line } => {
                self.cond(cond, *line, "a when condition");
                self.scoped(|c| c.block(body));
            }
            Stmt::View(def) => {
                // State variables are mutable and visible to the rest of the program.
                for (name, value, _) in &def.states {
                    let t = match self.infer(value) {
                        Ty::Nil => Ty::Optional(Box::new(Ty::Any)),
                        t => t,
                    };
                    self.declare(name, t, true);
                }
                self.scoped(|c| c.ui(&def.body));
            }
        }
    }

    fn ui(&mut self, nodes: &[UiNode]) {
        const KNOWN: [&str; 16] = [
            "VStack", "HStack", "Text", "Section", "Divider", "Toggle", "Slider", "Button", "Segmented",
            "Checkbox", "Stepper", "Spinner", "Progress", "Spacer", "Chips", "Swatches",
        ];
        for n in nodes {
            match n {
                UiNode::Comp { kind, args, children, action, line } => {
                    if !KNOWN.contains(&kind.as_str()) {
                        self.err_hint(*line, format!("unknown component '{kind}'"), format!("components: {}", KNOWN.join(", ")));
                    }
                    for a in args {
                        self.infer(&a.value);
                    }
                    self.ui(children);
                    if let Some(body) = action {
                        self.rets.push(None);
                        self.scoped(|c| c.block(body));
                        self.rets.pop();
                    }
                }
                UiNode::If { cond, then, els, line } => {
                    self.cond(cond, *line, "an if condition");
                    self.ui(then);
                    if let Some(e) = els {
                        self.ui(e);
                    }
                }
                UiNode::For { var, iter, body, line } => {
                    let item = match self.infer(iter) {
                        Ty::List(t) => *t,
                        Ty::Range => Ty::Num,
                        Ty::Any => Ty::Any,
                        t => {
                            self.err(*line, format!("cannot loop over a {t}"));
                            Ty::Any
                        }
                    };
                    self.scoped(|c| {
                        c.declare(var, item, false);
                        c.ui(body);
                    });
                }
            }
        }
    }

    fn binop_ty(&mut self, op: BinOp, a: Ty, b: Ty, line: usize) -> Ty {
        use Ty::*;
        let nil_hint = |t: &Ty| matches!(t, Optional(_));
        let fail = |c: &mut Self, verb: &str| {
            if nil_hint(&a) || nil_hint(&b) {
                c.err_hint(line, format!("cannot {verb} {a} and {b}"), "the value may be nil — use ?? to give a default");
            } else {
                c.err(line, format!("cannot {verb} {a} and {b}"));
            }
            Any
        };
        match op {
            BinOp::Eq | BinOp::Ne => Bool,
            BinOp::And | BinOp::Or => {
                for t in [&a, &b] {
                    if !self.compat(&Bool, t) {
                        self.err(line, format!("'and'/'or' need Bool values, got {t}"));
                    }
                }
                Bool
            }
            BinOp::Coalesce => match &a {
                Optional(t) => unify(t, &b),
                Nil => b,
                _ => a,
            },
            BinOp::Add => match (&a, &b) {
                (Any, _) | (_, Any) => Any,
                (Num, Num) => Num,
                (List(x), List(y)) => List(Box::new(unify(x, y))),
                (Text, _) | (_, Text) => Text,
                _ => fail(self, "add"),
            },
            BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => match (&a, &b) {
                (Num | Any, Num | Any) => Num,
                _ => fail(self, "do math with"),
            },
            BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => match (&a, &b) {
                (Any, _) | (_, Any) | (Num, Num) | (Text, Text) => Bool,
                _ => {
                    fail(self, "compare");
                    Bool
                }
            },
        }
    }

    /// Types a closure body, given the types of its parameters.
    fn closure_ty(&mut self, def: &FnDef, params: &[Ty]) -> Ty {
        let body = match def.body.first() {
            Some(Stmt::Return(Some(e), _)) => e.clone(),
            _ => return Ty::Fn(None, Box::new(Ty::Any)),
        };
        let r = self.scoped(|c| {
            for (i, p) in def.params.iter().enumerate() {
                c.declare(p, params.get(i).cloned().unwrap_or(Ty::Any), false);
            }
            c.rets.push(None);
            let t = c.infer(&body);
            c.rets.pop();
            t
        });
        Ty::Fn(None, Box::new(r))
    }

    fn member_ty(&mut self, obj: &Ty, name: &str, line: usize) -> Ty {
        use Ty::*;
        let f = |ret: Ty| Fn(None, Box::new(ret));
        match obj {
            Any => Any,
            Named(n) if n.starts_with("enum:") => {
                let e = &n[5..];
                let d = self.enums[e].clone();
                if !d.cases.iter().any(|c| c == name) {
                    self.err_hint(line, format!("{e} has no case '{name}'"), format!("cases: {}", d.cases.join(", ")));
                }
                Named(e.to_string())
            }
            Named(n) if self.structs.contains_key(n) => {
                let d = self.structs[n].clone();
                if let Some(fl) = d.fields.iter().find(|fl| fl.name == name) {
                    return fl.ty.clone().unwrap_or(Any);
                }
                if let Some(m) = d.methods.iter().find(|m| m.name == name) {
                    return fn_ty(m);
                }
                self.err(line, format!("{n} has no member '{name}'"));
                Any
            }
            Optional(t) => {
                self.err_hint(line, format!("'{name}' of a {t}? that may be nil"), format!("use ?.{name} or give a default with ??"));
                self.member_ty(t, name, line)
            }
            List(t) => match name {
                "count" => Num,
                "isEmpty" => Bool,
                "first" | "last" => Optional(t.clone()),
                "append" => Fn(Some(vec![(**t).clone()]), Box::new(Nil)),
                "insert" | "forEach" => f(Nil),
                "remove" => f((**t).clone()),
                "map" => f(List(Box::new(Any))),
                "filter" | "sorted" | "reversed" => f(List(t.clone())),
                "reduce" => f(Any),
                "contains" => f(Bool),
                "joined" => f(Text),
                "sum" => f(Num),
                _ => self.no_member(obj, name, line),
            },
            Text => match name {
                "count" => Num,
                "isEmpty" => Bool,
                "uppercased" | "lowercased" | "trimmed" | "replacing" | "reversed" => f(Text),
                "split" => f(List(Box::new(Text))),
                "contains" | "hasPrefix" | "hasSuffix" => f(Bool),
                _ => self.no_member(obj, name, line),
            },
            Map(k, v) => match name {
                "count" => Num,
                "isEmpty" => Bool,
                "keys" => List(k.clone()),
                "values" => List(v.clone()),
                "contains" => f(Bool),
                "removeValue" => f(Optional(v.clone())),
                _ => self.no_member(obj, name, line),
            },
            Range => match name {
                "count" => Num,
                _ => self.no_member(obj, name, line),
            },
            _ => self.no_member(obj, name, line),
        }
    }

    fn no_member(&mut self, obj: &Ty, name: &str, line: usize) -> Ty {
        self.err(line, format!("a {obj} has no member '{name}'"));
        Ty::Any
    }

    fn call_ty(&mut self, f: &Expr, args: &[Arg], line: usize) -> Ty {
        // Higher-order list methods: type the closure with the list's item type.
        if let Expr::Field(obj, name, _, _) = f {
            if let Ty::List(item) = self.infer(obj) {
                let item = *item;
                let closure_at = |k: usize| match args.get(k).map(|a| &a.value) {
                    Some(Expr::Closure(d)) => Some(d.clone()),
                    _ => None,
                };
                match name.as_str() {
                    "map" => {
                        if let Some(d) = closure_at(0) {
                            if let Ty::Fn(_, r) = self.closure_ty(&d, &[item.clone()]) {
                                return Ty::List(r);
                            }
                        }
                    }
                    "filter" | "sorted" | "forEach" => {
                        if let Some(d) = closure_at(0) {
                            let ret = self.closure_ty(&d, &[item.clone(), item.clone()]);
                            if name == "filter" {
                                if let Ty::Fn(_, r) = &ret {
                                    if !self.compat(&Ty::Bool, r) {
                                        self.err(line, format!("filter needs a Bool, the closure gives {r}"));
                                    }
                                }
                            }
                        }
                    }
                    "reduce" => {
                        if let Some(d) = closure_at(1) {
                            let init = self.infer(&args[0].value);
                            self.closure_ty(&d, &[init, item.clone()]);
                        }
                    }
                    _ => {}
                }
            }
        }

        // Struct memberwise init.
        if let Expr::Var(name, _) = f {
            if let Some(def) = self.structs.get(name).cloned() {
                if self.lookup(name).is_none() {
                    let mut given = vec![false; def.fields.len()];
                    for (k, a) in args.iter().enumerate() {
                        let pos = match &a.label {
                            Some(l) => match def.fields.iter().position(|fl| fl.name == *l) {
                                Some(p) => p,
                                None => {
                                    self.err(line, format!("{} has no field '{l}'", def.name));
                                    continue;
                                }
                            },
                            None => k,
                        };
                        let at = self.infer(&a.value);
                        if let Some(fl) = def.fields.get(pos) {
                            given[pos] = true;
                            if let Some(t) = &fl.ty {
                                if !self.compat(t, &at) {
                                    self.err(line, format!("'{}' of {} is a {t}, not a {at}", fl.name, def.name));
                                }
                            }
                        } else {
                            self.err(line, format!("too many arguments for {}", def.name));
                        }
                    }
                    for (fl, g) in def.fields.iter().zip(given) {
                        if !g && fl.default.is_none() {
                            self.err(line, format!("missing argument '{}' for {}", fl.name, def.name));
                        }
                    }
                    return Ty::Named(def.name.clone());
                }
            }
            // Direct call to a declared function: check labels and arity.
            if let Some(def) = self.fns.get(name).cloned() {
                if args.len() != def.params.len() {
                    self.err(line, format!("'{}' takes {} argument(s), got {}", def.name, def.params.len(), args.len()));
                }
                for a in args {
                    if let Some(l) = &a.label {
                        if !def.params.contains(l) {
                            let hint = format!("parameters: {}", def.params.join(", "));
                            self.err_hint(line, format!("'{}' has no parameter '{l}'", def.name), hint);
                        }
                    }
                }
            }
        }

        let ft = self.infer(f);
        let arg_tys: Vec<Ty> = args.iter().map(|a| self.infer(&a.value)).collect();
        match ft {
            Ty::Fn(Some(params), ret) => {
                // Labeled args go to their parameter; others fill in order.
                let names = match f {
                    Expr::Var(n, _) => self.fns.get(n).map(|d| d.params.clone()),
                    _ => None,
                };
                let mut next = 0;
                for (a, at) in args.iter().zip(&arg_tys) {
                    let pos = match (&a.label, &names) {
                        (Some(l), Some(ns)) => ns.iter().position(|n| n == l),
                        _ => None,
                    }
                    .unwrap_or_else(|| {
                        let p = next;
                        next += 1;
                        p
                    });
                    if let Some(pt) = params.get(pos) {
                        if !self.compat(pt, at) {
                            match (pt, at) {
                                (Ty::Named(n), Ty::Case(c)) if self.enums.contains_key(n) => {
                                    let cases = self.enums[n].cases.join(", ");
                                    self.err_hint(line, format!("{n} has no case '.{c}'"), format!("cases: {cases}"));
                                }
                                _ => self.err(line, format!("argument {} should be a {pt}, not a {at}", pos + 1)),
                            }
                        }
                    }
                }
                *ret
            }
            Ty::Fn(None, ret) => *ret,
            Ty::Any => Ty::Any,
            Ty::Named(n) if n.starts_with("builtin:") => {
                let num_args = |c: &mut Self| {
                    for at in &arg_tys {
                        if !c.compat(&Ty::Num, at) {
                            c.err(line, format!("'{}' takes a Num, got {at}", &n[8..]));
                        }
                    }
                };
                match &n[8..] {
                    "print" => Ty::Nil,
                    "text" | "type" => Ty::Text,
                    "num" => Ty::Optional(Box::new(Ty::Num)),
                    "range" => {
                        num_args(self);
                        Ty::Range
                    }
                    _ => {
                        num_args(self);
                        Ty::Num
                    }
                }
            }
            t => {
                self.err(line, format!("a {t} is not a function"));
                Ty::Any
            }
        }
    }

    fn infer(&mut self, e: &Expr) -> Ty {
        match e {
            Expr::Num(_) => Ty::Num,
            Expr::Bool(_) => Ty::Bool,
            Expr::Nil => Ty::Nil,
            Expr::Str(parts) => {
                for p in parts {
                    if let StrPart::Expr(e) = p {
                        self.infer(e);
                    }
                }
                Ty::Text
            }
            Expr::Var(name, line) => {
                if let Some(v) = self.lookup(name) {
                    return v.ty.clone();
                }
                if self.structs.contains_key(name) {
                    return Ty::Fn(None, Box::new(Ty::Named(name.clone())));
                }
                if self.enums.contains_key(name) {
                    return Ty::Named(format!("enum:{name}"));
                }
                if BUILTINS.contains(&name.as_str()) {
                    return Ty::Named(format!("builtin:{name}"));
                }
                if name.starts_with('$') {
                    return Ty::Any;
                }
                self.undefined(name, *line);
                Ty::Any
            }
            Expr::List(items, _) => {
                let tys: Vec<Ty> = items.iter().map(|i| self.infer(i)).collect();
                let item = tys.iter().skip(1).fold(tys.first().cloned().unwrap_or(Ty::Any), |a, b| unify(&a, b));
                Ty::List(Box::new(item))
            }
            Expr::Map(pairs, _) => {
                let mut k: Option<Ty> = None;
                let mut v: Option<Ty> = None;
                for (pk, pv) in pairs {
                    let (tk, tv) = (self.infer(pk), self.infer(pv));
                    k = Some(k.map_or(tk.clone(), |a| unify(&a, &tk)));
                    v = Some(v.map_or(tv.clone(), |a| unify(&a, &tv)));
                }
                Ty::Map(Box::new(k.unwrap_or(Ty::Any)), Box::new(v.unwrap_or(Ty::Any)))
            }
            Expr::Range(a, b, _, line) => {
                for x in [a, b] {
                    let t = self.infer(x);
                    if !self.compat(&Ty::Num, &t) {
                        self.err(*line, format!("range bounds must be Num, got {t}"));
                    }
                }
                Ty::Range
            }
            Expr::Case(c, _) => Ty::Case(c.clone()),
            Expr::Binding(name, line) => match self.lookup(name).cloned() {
                Some(v) if v.mutable => v.ty,
                Some(_) => {
                    self.err_hint(*line, format!("'${name}' binds to a constant"), format!("declare it with 'var' or 'state'"));
                    Ty::Any
                }
                None => {
                    self.undefined(name, *line);
                    Ty::Any
                }
            },
            Expr::Closure(def) => self.closure_ty(def, &[]),
            Expr::Un(op, x, line) => {
                let t = self.infer(x);
                let (want, name) = match op {
                    UnOp::Neg => (Ty::Num, "-"),
                    UnOp::Not => (Ty::Bool, "not"),
                };
                if !self.compat(&want, &t) {
                    self.err(*line, format!("'{name}' needs a {want}, got {t}"));
                }
                want
            }
            Expr::Bin(l, op, r, line) => {
                let (a, b) = (self.infer(l), self.infer(r));
                self.binop_ty(*op, a, b, *line)
            }
            Expr::Field(obj, name, optional, line) => {
                let t = self.infer(obj);
                if *optional {
                    return match t {
                        Ty::Optional(inner) => Ty::Optional(Box::new(self.member_ty(&inner, name, *line))),
                        Ty::Nil => Ty::Nil,
                        t => self.member_ty(&t, name, *line),
                    };
                }
                self.member_ty(&t, name, *line)
            }
            Expr::Index(obj, i, line) => {
                let (ot, it) = (self.infer(obj), self.infer(i));
                match ot {
                    Ty::List(t) => {
                        if !self.compat(&Ty::Num, &it) {
                            self.err(*line, format!("list index must be a Num, got {it}"));
                        }
                        *t
                    }
                    Ty::Text => Ty::Text,
                    Ty::Map(k, v) => {
                        if !self.compat(&k, &it) {
                            self.err(*line, format!("this map's keys are {k}, not {it}"));
                        }
                        Ty::Optional(v)
                    }
                    Ty::Any => Ty::Any,
                    t => {
                        self.err(*line, format!("cannot index into a {t}"));
                        Ty::Any
                    }
                }
            }
            Expr::Call(f, args, line) => self.call_ty(f, args, *line),
        }
    }
}

fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let c = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + c);
        }
        prev = cur;
    }
    prev[b.len()]
}
