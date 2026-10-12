//! Elo VM: compiles programs to compact bytecode and runs them on a stack machine.
//!
//! Variables become numbered slots (no name lookups at run time), calls to known functions
//! are direct, and loops over ranges run without building lists. This first stage covers the
//! core language — numbers, text, lists, functions, closures, loops, `??`. Programs that use
//! other features (structs, enums, maps, match, timers) run on the tree-walking interpreter;
//! `compile` returns the name of the missing feature.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use crate::ast::*;
use crate::error::EloError;

type R<T> = Result<T, EloError>;

const MAX_DEPTH: usize = 2000;
const BUILTINS: [&str; 13] = ["print", "text", "num", "round", "floor", "ceil", "abs", "sqrt", "min", "max", "type", "range", "clock"];
const PROPS: [&str; 4] = ["count", "isEmpty", "first", "last"];
const METHODS: [&str; 19] = [
    "append", "insert", "remove", "map", "filter", "reduce", "forEach", "sum", "sorted", "reversed",
    "contains", "joined", "uppercased", "lowercased", "trimmed", "split", "hasPrefix", "hasSuffix", "replacing",
];

static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

// ── Values ──────────────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub enum V {
    Num(f64),
    Bool(bool),
    Nil,
    Text(Rc<str>),
    List(Rc<RefCell<Vec<V>>>),
    Range(f64, f64, bool),
    Fn(u32),
    Closure(Rc<Closure>),
    Builtin(u8),
}

pub struct Closure {
    func: u32,
    captures: Vec<V>,
}

impl V {
    fn list(v: Vec<V>) -> V {
        V::List(Rc::new(RefCell::new(v)))
    }

    fn type_name(&self) -> &'static str {
        match self {
            V::Num(_) => "Num",
            V::Bool(_) => "Bool",
            V::Nil => "Nil",
            V::Text(_) => "Text",
            V::List(_) => "List",
            V::Range(..) => "Range",
            V::Fn(_) | V::Closure(_) | V::Builtin(_) => "Fn",
        }
    }
}

impl PartialEq for V {
    fn eq(&self, o: &V) -> bool {
        match (self, o) {
            (V::Num(a), V::Num(b)) => a == b,
            (V::Bool(a), V::Bool(b)) => a == b,
            (V::Nil, V::Nil) => true,
            (V::Text(a), V::Text(b)) => a == b,
            (V::List(a), V::List(b)) => *a.borrow() == *b.borrow(),
            (V::Range(a, b, c), V::Range(x, y, z)) => a == x && b == y && c == z,
            (V::Fn(a), V::Fn(b)) => a == b,
            (V::Closure(a), V::Closure(b)) => Rc::ptr_eq(a, b),
            (V::Builtin(a), V::Builtin(b)) => a == b,
            _ => false,
        }
    }
}

// ── Bytecode ────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
enum Op {
    Const(u32),
    Nil,
    True,
    False,
    Pop,
    Dup2,
    GetLocal(u32),
    SetLocal(u32),
    GetGlobal(u32),
    SetGlobal(u32),
    /// Value semantics: replace a list on top of the stack by a copy.
    Copy,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Neg,
    Not,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    Jump(u32),
    /// Pops a Bool; jumps when false.
    JumpIfFalse(u32),
    /// `and`: if the top is false, keep it and jump; otherwise pop it.
    AndJump(u32),
    /// `or`: if the top is true, keep it and jump; otherwise pop it.
    OrJump(u32),
    /// `??`: if the top is not nil, keep it and jump; otherwise pop it.
    NilJump(u32),
    Call(u32),
    CallFn(u32, u32),
    CallBuiltin(u32, u32),
    CallMethod(u32, u32),
    GetProp(u32),
    Index,
    SetIndex,
    MakeList(u32),
    MakeRange(bool),
    MakeClosure(u32, u32),
    Concat(u32),
    IterInit,
    /// ForNext(iterator slot, index slot, exit): pushes the next item or jumps to exit.
    ForNext(u32, u32, u32),
    Return,
}

struct Func {
    name: String,
    arity: u32,
    nlocals: u32,
    /// Closures accept any number of arguments (missing ones are nil), like `$0`/`$1`.
    flexible: bool,
    capture_slots: Vec<u32>,
    code: Vec<Op>,
    lines: Vec<u32>,
    consts: Vec<V>,
}

pub struct Program {
    funcs: Vec<Func>,
    nglobals: usize,
    main: u32,
}

// ── Compiler ────────────────────────────────────────────────────────────────────────

struct FnState {
    func: Func,
    locals: HashMap<String, u32>,
    /// (name, slot in this function, slot in the parent function).
    captures: Vec<(String, u32, u32)>,
    closure: bool,
    /// The top-level code: its variables are globals.
    main: bool,
    loops: Vec<LoopCtx>,
}

struct LoopCtx {
    start: u32,
    breaks: Vec<usize>,
}

enum Loc {
    Local(u32),
    Global(u32),
    Builtin(u8),
}

struct Compiler {
    stack: Vec<FnState>,
    globals: HashMap<String, u32>,
    funcs: Vec<Option<Func>>,
    top_fns: HashMap<String, (u32, Rc<FnDef>)>,
    line: u32,
}

type C<T> = Result<T, String>;

/// Compiles a program for the VM, or names the first feature the VM does not cover yet.
pub fn compile(prog: &[Stmt]) -> C<Program> {
    let mut c = Compiler { stack: Vec::new(), globals: HashMap::new(), funcs: Vec::new(), top_fns: HashMap::new(), line: 0 };
    for s in prog {
        if let Stmt::Fn(d) = s {
            let idx = c.funcs.len() as u32;
            c.funcs.push(None);
            c.top_fns.insert(d.name.clone(), (idx, d.clone()));
            c.global(&d.name);
        }
    }
    c.collect_globals(prog);

    // main: store the top-level functions in their globals, then run the statements.
    c.begin(false, true, &[]);
    let fns: Vec<(String, u32)> = c.top_fns.iter().map(|(n, (i, _))| (n.clone(), *i)).collect();
    for (name, idx) in fns {
        let k = c.konst(V::Fn(idx));
        c.emit(Op::Const(k));
        let g = c.globals[&name];
        c.emit(Op::SetGlobal(g));
    }
    for s in prog {
        if !matches!(s, Stmt::Fn(_)) {
            c.stmt(s)?;
        }
    }
    c.emit(Op::Nil);
    c.emit(Op::Return);
    let mut main = c.end().func;
    main.name = "main".into();
    let main_idx = c.funcs.len() as u32;
    c.funcs.push(Some(main));

    let defs: Vec<(u32, Rc<FnDef>)> = c.top_fns.values().cloned().collect();
    for (idx, def) in defs {
        let f = c.function(&def, false)?;
        c.funcs[idx as usize] = Some(f);
    }
    let nglobals = c.globals.len();
    Ok(Program { funcs: c.funcs.into_iter().map(|f| f.expect("every function compiled")).collect(), nglobals, main: main_idx })
}

impl Compiler {
    fn global(&mut self, name: &str) -> u32 {
        let n = self.globals.len() as u32;
        *self.globals.entry(name.to_string()).or_insert(n)
    }

    /// Top-level variables (including those declared inside top-level blocks) are globals.
    fn collect_globals(&mut self, stmts: &[Stmt]) {
        for s in stmts {
            match s {
                Stmt::Let { name, .. } => {
                    self.global(name);
                }
                Stmt::For { var, body, .. } => {
                    self.global(var);
                    self.collect_globals(body);
                }
                Stmt::If { then, els, .. } => {
                    self.collect_globals(then);
                    if let Some(e) = els {
                        self.collect_globals(e);
                    }
                }
                Stmt::While { body, .. } => self.collect_globals(body),
                _ => {}
            }
        }
    }

    fn begin(&mut self, closure: bool, main: bool, params: &[String]) {
        let mut locals = HashMap::new();
        for (i, p) in params.iter().enumerate() {
            locals.insert(p.clone(), i as u32);
        }
        self.stack.push(FnState {
            func: Func {
                name: String::new(),
                arity: params.len() as u32,
                nlocals: params.len() as u32,
                flexible: closure,
                capture_slots: Vec::new(),
                code: Vec::new(),
                lines: Vec::new(),
                consts: Vec::new(),
            },
            locals,
            captures: Vec::new(),
            closure,
            main,
            loops: Vec::new(),
        });
    }

    fn end(&mut self) -> FnState {
        let mut st = self.stack.pop().unwrap();
        st.func.capture_slots = st.captures.iter().map(|c| c.1).collect();
        st
    }

    fn function(&mut self, def: &FnDef, closure: bool) -> C<Func> {
        self.begin(closure, false, &def.params);
        for s in &def.body {
            self.stmt(s)?;
        }
        self.emit(Op::Nil);
        self.emit(Op::Return);
        let mut f = self.end().func;
        f.name = def.name.clone();
        Ok(f)
    }

    fn cur(&mut self) -> &mut FnState {
        self.stack.last_mut().unwrap()
    }

    fn emit(&mut self, op: Op) -> usize {
        let line = self.line;
        let f = &mut self.cur().func;
        f.code.push(op);
        f.lines.push(line);
        f.code.len() - 1
    }

    fn here(&mut self) -> u32 {
        self.cur().func.code.len() as u32
    }

    fn patch(&mut self, at: usize) {
        let to = self.here();
        let f = &mut self.cur().func;
        f.code[at] = match f.code[at] {
            Op::Jump(_) => Op::Jump(to),
            Op::JumpIfFalse(_) => Op::JumpIfFalse(to),
            Op::AndJump(_) => Op::AndJump(to),
            Op::OrJump(_) => Op::OrJump(to),
            Op::NilJump(_) => Op::NilJump(to),
            Op::ForNext(a, b, _) => Op::ForNext(a, b, to),
            op => op,
        };
    }

    fn konst(&mut self, v: V) -> u32 {
        let f = &mut self.cur().func;
        f.consts.push(v);
        (f.consts.len() - 1) as u32
    }

    fn new_local(&mut self, name: &str) -> u32 {
        let st = self.cur();
        let slot = st.func.nlocals;
        st.func.nlocals += 1;
        st.locals.insert(name.to_string(), slot);
        slot
    }

    /// Local slot for `name` at `level`, capturing it from enclosing closures if needed.
    fn local_at(&mut self, level: usize, name: &str) -> Option<u32> {
        if let Some(&s) = self.stack[level].locals.get(name) {
            return Some(s);
        }
        if !self.stack[level].closure || level == 0 {
            return None;
        }
        let parent = self.local_at(level - 1, name)?;
        let st = &mut self.stack[level];
        let slot = st.func.nlocals;
        st.func.nlocals += 1;
        st.locals.insert(name.to_string(), slot);
        st.captures.push((name.to_string(), slot, parent));
        Some(slot)
    }

    fn resolve(&mut self, name: &str) -> Option<Loc> {
        let top = self.stack.len() - 1;
        if let Some(s) = self.local_at(top, name) {
            return Some(Loc::Local(s));
        }
        if let Some(&g) = self.globals.get(name) {
            return Some(Loc::Global(g));
        }
        BUILTINS.iter().position(|b| *b == name).map(|i| Loc::Builtin(i as u8))
    }

    /// Stores the value on top of the stack into a variable being declared.
    fn declare(&mut self, name: &str) {
        if self.cur().main {
            let g = self.global(name);
            self.emit(Op::SetGlobal(g));
        } else {
            let slot = match self.cur().locals.get(name) {
                Some(&s) => s,
                None => self.new_local(name),
            };
            self.emit(Op::SetLocal(slot));
        }
    }

    fn store(&mut self, name: &str) -> C<()> {
        match self.resolve(name) {
            Some(Loc::Local(s)) => {
                self.emit(Op::SetLocal(s));
            }
            Some(Loc::Global(g)) => {
                self.emit(Op::SetGlobal(g));
            }
            _ => return Err(format!("assignment to '{name}'")),
        }
        Ok(())
    }

    fn load(&mut self, name: &str) -> C<()> {
        match self.resolve(name) {
            Some(Loc::Local(s)) => {
                self.emit(Op::GetLocal(s));
            }
            Some(Loc::Global(g)) => {
                self.emit(Op::GetGlobal(g));
            }
            Some(Loc::Builtin(b)) => {
                let k = self.konst(V::Builtin(b));
                self.emit(Op::Const(k));
            }
            None if name.starts_with('$') => {
                self.emit(Op::Nil);
            }
            None => return Err(format!("unknown name '{name}'")),
        }
        Ok(())
    }

    fn block(&mut self, stmts: &[Stmt]) -> C<()> {
        for s in stmts {
            self.stmt(s)?;
        }
        Ok(())
    }

    /// Values read from variables are copied when stored (value semantics for lists).
    fn value(&mut self, e: &Expr) -> C<()> {
        self.expr(e)?;
        if matches!(e, Expr::Var(..) | Expr::Index(..) | Expr::Field(..)) {
            self.emit(Op::Copy);
        }
        Ok(())
    }

    fn stmt(&mut self, s: &Stmt) -> C<()> {
        match s {
            Stmt::Let { name, value, line, .. } => {
                self.line = *line as u32;
                self.value(value)?;
                self.declare(name);
            }
            Stmt::Assign { target, op, value, line } => {
                self.line = *line as u32;
                let arith = |op: &BinOp| match op {
                    BinOp::Add => Ok(Op::Add),
                    BinOp::Sub => Ok(Op::Sub),
                    BinOp::Mul => Ok(Op::Mul),
                    BinOp::Div => Ok(Op::Div),
                    _ => Err("compound operator".to_string()),
                };
                match target {
                    Target::Var(name) => {
                        if let Some(op) = op {
                            self.load(name)?;
                            self.expr(value)?;
                            self.emit(arith(op)?);
                        } else {
                            self.value(value)?;
                        }
                        self.store(name)?;
                    }
                    Target::Index(obj, i) => {
                        self.expr(obj)?;
                        self.expr(i)?;
                        if let Some(op) = op {
                            self.emit(Op::Dup2);
                            self.emit(Op::Index);
                            self.expr(value)?;
                            self.emit(arith(op)?);
                        } else {
                            self.value(value)?;
                        }
                        self.emit(Op::SetIndex);
                    }
                    Target::Field(..) => return Err("struct fields".into()),
                }
            }
            Stmt::Expr(e) => {
                self.expr(e)?;
                self.emit(Op::Pop);
            }
            Stmt::If { cond, then, els, line } => {
                self.line = *line as u32;
                self.expr(cond)?;
                let jf = self.emit(Op::JumpIfFalse(0));
                self.block(then)?;
                match els {
                    Some(e) => {
                        let j = self.emit(Op::Jump(0));
                        self.patch(jf);
                        self.block(e)?;
                        self.patch(j);
                    }
                    None => self.patch(jf),
                }
            }
            Stmt::While { cond, body, line } => {
                self.line = *line as u32;
                let start = self.here();
                self.expr(cond)?;
                let exit = self.emit(Op::JumpIfFalse(0));
                self.cur().loops.push(LoopCtx { start, breaks: Vec::new() });
                self.block(body)?;
                self.emit(Op::Jump(start));
                self.patch(exit);
                let ctx = self.cur().loops.pop().unwrap();
                for b in ctx.breaks {
                    self.patch(b);
                }
            }
            Stmt::For { var, iter, body, line } => {
                self.line = *line as u32;
                self.expr(iter)?;
                self.emit(Op::IterInit);
                let n = self.cur().loops.len();
                let it = self.new_local(&format!("@it{n}"));
                let idx = self.new_local(&format!("@i{n}"));
                self.emit(Op::SetLocal(it));
                let k = self.konst(V::Num(0.0));
                self.emit(Op::Const(k));
                self.emit(Op::SetLocal(idx));
                let start = self.here();
                let next = self.emit(Op::ForNext(it, idx, 0));
                self.declare(var);
                self.cur().loops.push(LoopCtx { start, breaks: Vec::new() });
                self.block(body)?;
                self.emit(Op::Jump(start));
                self.patch(next);
                let ctx = self.cur().loops.pop().unwrap();
                for b in ctx.breaks {
                    self.patch(b);
                }
            }
            Stmt::Return(e, line) => {
                self.line = *line as u32;
                match e {
                    Some(e) => self.expr(e)?,
                    None => {
                        self.emit(Op::Nil);
                    }
                }
                self.emit(Op::Return);
            }
            Stmt::Break => {
                let j = self.emit(Op::Jump(0));
                match self.cur().loops.last_mut() {
                    Some(l) => l.breaks.push(j),
                    None => return Err("break outside a loop".into()),
                }
            }
            Stmt::Continue => {
                let start = match self.cur().loops.last() {
                    Some(l) => l.start,
                    None => return Err("continue outside a loop".into()),
                };
                self.emit(Op::Jump(start));
            }
            Stmt::Fn(_) => return Err("nested functions".into()),
            Stmt::Struct(_) => return Err("structs".into()),
            Stmt::Enum(_) => return Err("enums".into()),
            Stmt::Match { .. } => return Err("match".into()),
            Stmt::After { .. } | Stmt::Every { .. } | Stmt::When { .. } => return Err("after/every/when".into()),
        }
        Ok(())
    }

    fn expr(&mut self, e: &Expr) -> C<()> {
        match e {
            Expr::Num(n) => {
                let k = self.konst(V::Num(*n));
                self.emit(Op::Const(k));
            }
            Expr::Bool(b) => {
                self.emit(if *b { Op::True } else { Op::False });
            }
            Expr::Nil => {
                self.emit(Op::Nil);
            }
            Expr::Str(parts) => {
                if let [StrPart::Lit(s)] = parts.as_slice() {
                    let k = self.konst(V::Text(s.as_str().into()));
                    self.emit(Op::Const(k));
                    return Ok(());
                }
                for p in parts {
                    match p {
                        StrPart::Lit(s) => {
                            let k = self.konst(V::Text(s.as_str().into()));
                            self.emit(Op::Const(k));
                        }
                        StrPart::Expr(e) => self.expr(e)?,
                    }
                }
                self.emit(Op::Concat(parts.len() as u32));
            }
            Expr::Var(name, line) => {
                self.line = *line as u32;
                self.load(name)?;
            }
            Expr::List(items, _) => {
                for i in items {
                    self.value(i)?;
                }
                self.emit(Op::MakeList(items.len() as u32));
            }
            Expr::Map(..) => return Err("maps".into()),
            Expr::Case(..) => return Err("enum cases".into()),
            Expr::Range(a, b, inc, line) => {
                self.line = *line as u32;
                self.expr(a)?;
                self.expr(b)?;
                self.emit(Op::MakeRange(*inc));
            }
            Expr::Closure(def) => {
                self.begin(true, false, &def.params);
                for s in &def.body {
                    self.stmt(s)?;
                }
                self.emit(Op::Nil);
                self.emit(Op::Return);
                let st = self.end();
                let mut f = st.func;
                f.name = "closure".into();
                let idx = self.funcs.len() as u32;
                self.funcs.push(Some(f));
                for (_, _, parent_slot) in &st.captures {
                    self.emit(Op::GetLocal(*parent_slot));
                }
                self.emit(Op::MakeClosure(idx, st.captures.len() as u32));
            }
            Expr::Un(op, x, line) => {
                self.expr(x)?;
                self.line = *line as u32;
                self.emit(match op {
                    UnOp::Neg => Op::Neg,
                    UnOp::Not => Op::Not,
                });
            }
            Expr::Bin(l, op, r, line) => {
                self.expr(l)?;
                self.line = *line as u32;
                let short = match op {
                    BinOp::And => Some(Op::AndJump(0)),
                    BinOp::Or => Some(Op::OrJump(0)),
                    BinOp::Coalesce => Some(Op::NilJump(0)),
                    _ => None,
                };
                if let Some(j) = short {
                    let at = self.emit(j);
                    self.expr(r)?;
                    self.patch(at);
                    return Ok(());
                }
                self.expr(r)?;
                self.line = *line as u32;
                self.emit(match op {
                    BinOp::Add => Op::Add,
                    BinOp::Sub => Op::Sub,
                    BinOp::Mul => Op::Mul,
                    BinOp::Div => Op::Div,
                    BinOp::Rem => Op::Rem,
                    BinOp::Eq => Op::Eq,
                    BinOp::Ne => Op::Ne,
                    BinOp::Lt => Op::Lt,
                    BinOp::Gt => Op::Gt,
                    BinOp::Le => Op::Le,
                    _ => Op::Ge,
                });
            }
            Expr::Field(obj, name, optional, line) => {
                if *optional {
                    return Err("optional chaining".into());
                }
                let Some(p) = PROPS.iter().position(|p| p == name) else {
                    return Err(format!("member '{name}'"));
                };
                self.expr(obj)?;
                self.line = *line as u32;
                self.emit(Op::GetProp(p as u32));
            }
            Expr::Index(obj, i, line) => {
                self.expr(obj)?;
                self.expr(i)?;
                self.line = *line as u32;
                self.emit(Op::Index);
            }
            Expr::Call(f, args, line) => {
                // Built-in method: list.map { ... }, text.split(" ").
                if let Expr::Field(obj, name, false, _) = &**f {
                    let Some(m) = METHODS.iter().position(|m| m == name) else {
                        return Err(format!("method '{name}'"));
                    };
                    self.expr(obj)?;
                    for a in args {
                        self.value(&a.value)?;
                    }
                    self.line = *line as u32;
                    self.emit(Op::CallMethod(m as u32, args.len() as u32));
                    return Ok(());
                }
                if let Expr::Var(name, _) = &**f {
                    let loc = self.resolve(name);
                    // Direct call to a top-level function (labels must follow parameter order).
                    if let (Some(Loc::Global(_)), Some((idx, def))) = (&loc, self.top_fns.get(name).cloned()) {
                        for (k, a) in args.iter().enumerate() {
                            if let Some(l) = &a.label {
                                if def.params.get(k) != Some(l) {
                                    return Err("labeled arguments out of order".into());
                                }
                            }
                        }
                        for a in args {
                            self.value(&a.value)?;
                        }
                        self.line = *line as u32;
                        self.emit(Op::CallFn(idx, args.len() as u32));
                        return Ok(());
                    }
                    if let Some(Loc::Builtin(b)) = loc {
                        for a in args {
                            self.value(&a.value)?;
                        }
                        self.line = *line as u32;
                        self.emit(Op::CallBuiltin(b as u32, args.len() as u32));
                        return Ok(());
                    }
                }
                self.expr(f)?;
                for a in args {
                    self.value(&a.value)?;
                }
                self.line = *line as u32;
                self.emit(Op::Call(args.len() as u32));
            }
        }
        Ok(())
    }
}

// ── Machine ─────────────────────────────────────────────────────────────────────────

struct Frame {
    func: u32,
    ip: usize,
    base: usize,
    /// The called value sits just below the arguments and is removed on return.
    callee: bool,
    /// Return to native code (a method calling a closure) instead of continuing.
    stop: bool,
}

pub struct Vm<'p> {
    p: &'p Program,
    stack: Vec<V>,
    frames: Vec<Frame>,
    globals: Vec<V>,
}

pub fn run(p: &Program) -> R<()> {
    START.get_or_init(Instant::now);
    let mut vm = Vm { p, stack: Vec::with_capacity(1024), frames: Vec::with_capacity(64), globals: vec![V::Nil; p.nglobals] };
    vm.enter(p.main, None, 0, false, true, 0)?;
    vm.exec()?;
    Ok(())
}

fn err(line: u32, msg: impl Into<String>) -> EloError {
    EloError::new(line as usize, msg)
}

impl<'p> Vm<'p> {
    fn show(&self, v: &V) -> String {
        match v {
            V::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", *n as i64),
            V::Num(n) => format!("{n}"),
            V::Bool(b) => format!("{b}"),
            V::Nil => "nil".into(),
            V::Text(s) => s.to_string(),
            V::List(l) => {
                let items: Vec<String> = l
                    .borrow()
                    .iter()
                    .map(|x| match x {
                        V::Text(s) => format!("\"{s}\""),
                        x => self.show(x),
                    })
                    .collect();
                format!("[{}]", items.join(", "))
            }
            V::Range(a, b, inc) => format!("{}{}{}", self.show(&V::Num(*a)), if *inc { "..." } else { "..<" }, self.show(&V::Num(*b))),
            V::Fn(i) => format!("<fn {}>", self.p.funcs[*i as usize].name),
            V::Closure(_) => "<fn closure>".into(),
            V::Builtin(b) => format!("<fn {}>", BUILTINS[*b as usize]),
        }
    }

    /// Sets up a call frame for `func` with `argc` arguments already on the stack.
    fn enter(&mut self, func: u32, captures: Option<&Closure>, argc: usize, callee: bool, stop: bool, line: u32) -> R<()> {
        let f = &self.p.funcs[func as usize];
        if self.frames.len() >= MAX_DEPTH {
            return Err(err(line, "too much recursion"));
        }
        let base = self.stack.len() - argc;
        if argc != f.arity as usize {
            if !f.flexible {
                return Err(err(line, format!("'{}' takes {} argument(s), got {argc}", f.name, f.arity)));
            }
            self.stack.truncate(base + (argc.min(f.arity as usize)));
        }
        self.stack.resize(base + f.nlocals as usize, V::Nil);
        if let Some(c) = captures {
            for (k, slot) in f.capture_slots.iter().enumerate() {
                self.stack[base + *slot as usize] = c.captures[k].clone();
            }
        }
        self.frames.push(Frame { func, ip: 0, base, callee, stop });
        Ok(())
    }

    /// Calls a value with `argc` arguments on the stack (callee below them when `callee`).
    /// Returns true when a new frame was entered; built-ins finish immediately.
    fn call_value(&mut self, f: V, argc: usize, callee: bool, stop: bool, line: u32) -> R<bool> {
        match f {
            V::Fn(i) => self.enter(i, None, argc, callee, stop, line).map(|_| true),
            V::Closure(c) => self.enter(c.func, Some(&c), argc, callee, stop, line).map(|_| true),
            V::Builtin(b) => {
                let args = self.stack.split_off(self.stack.len() - argc);
                if callee {
                    self.stack.pop();
                }
                let v = builtin(BUILTINS[b as usize], args, line, self)?;
                self.stack.push(v);
                Ok(false)
            }
            v => Err(err(line, format!("a {} is not a function", v.type_name()))),
        }
    }

    /// Calls a function value from native code (list.map) and returns its result.
    fn invoke(&mut self, f: &V, args: Vec<V>, line: u32) -> R<V> {
        let argc = args.len();
        self.stack.extend(args);
        if self.call_value(f.clone(), argc, false, true, line)? {
            self.exec()
        } else {
            Ok(self.stack.pop().unwrap())
        }
    }

    fn exec(&mut self) -> R<V> {
        let p = self.p;
        let fr = self.frames.last().unwrap();
        let mut f = &p.funcs[fr.func as usize];
        let mut ip = fr.ip;
        let mut base = fr.base;
        macro_rules! ln {
            () => {
                f.lines[ip - 1]
            };
        }
        macro_rules! pop {
            () => {
                self.stack.pop().unwrap()
            };
        }
        macro_rules! reload {
            () => {{
                let fr = self.frames.last().unwrap();
                f = &p.funcs[fr.func as usize];
                ip = fr.ip;
                base = fr.base;
            }};
        }
        loop {
            let op = f.code[ip];
            ip += 1;
            match op {
                Op::Const(k) => self.stack.push(f.consts[k as usize].clone()),
                Op::Nil => self.stack.push(V::Nil),
                Op::True => self.stack.push(V::Bool(true)),
                Op::False => self.stack.push(V::Bool(false)),
                Op::Pop => {
                    self.stack.pop();
                }
                Op::Dup2 => {
                    let n = self.stack.len();
                    let (a, b) = (self.stack[n - 2].clone(), self.stack[n - 1].clone());
                    self.stack.push(a);
                    self.stack.push(b);
                }
                Op::GetLocal(s) => {
                    let v = self.stack[base + s as usize].clone();
                    self.stack.push(v);
                }
                Op::SetLocal(s) => {
                    let v = pop!();
                    self.stack[base + s as usize] = v;
                }
                Op::GetGlobal(g) => self.stack.push(self.globals[g as usize].clone()),
                Op::SetGlobal(g) => self.globals[g as usize] = pop!(),
                Op::Copy => {
                    if let Some(V::List(l)) = self.stack.last() {
                        let copy = V::list(l.borrow().clone());
                        *self.stack.last_mut().unwrap() = copy;
                    }
                }
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem | Op::Lt | Op::Gt | Op::Le | Op::Ge => {
                    let b = pop!();
                    let a = pop!();
                    let v = match (&a, &b) {
                        // Fast path: numbers.
                        (V::Num(x), V::Num(y)) => match op {
                            Op::Add => V::Num(x + y),
                            Op::Sub => V::Num(x - y),
                            Op::Mul => V::Num(x * y),
                            Op::Div | Op::Rem if *y == 0.0 => return Err(err(ln!(), "division by zero")),
                            Op::Div => V::Num(x / y),
                            Op::Rem => V::Num(x % y),
                            Op::Lt => V::Bool(x < y),
                            Op::Gt => V::Bool(x > y),
                            Op::Le => V::Bool(x <= y),
                            _ => V::Bool(x >= y),
                        },
                        _ => self.slow_binop(op, a, b, ln!())?,
                    };
                    self.stack.push(v);
                }
                Op::Eq => {
                    let b = pop!();
                    let a = pop!();
                    self.stack.push(V::Bool(a == b));
                }
                Op::Ne => {
                    let b = pop!();
                    let a = pop!();
                    self.stack.push(V::Bool(a != b));
                }
                Op::Neg => match pop!() {
                    V::Num(n) => self.stack.push(V::Num(-n)),
                    v => return Err(err(ln!(), format!("expected a Num, got {}", v.type_name()))),
                },
                Op::Not => match pop!() {
                    V::Bool(b) => self.stack.push(V::Bool(!b)),
                    v => return Err(err(ln!(), format!("expected a Bool, got {}", v.type_name()))),
                },
                Op::Jump(t) => ip = t as usize,
                Op::JumpIfFalse(t) => match pop!() {
                    V::Bool(false) => ip = t as usize,
                    V::Bool(true) => {}
                    v => {
                        return Err(err(ln!(), format!("expected a Bool, got {}", v.type_name()))
                            .hint("conditions must be true or false, e.g. x > 0"))
                    }
                },
                Op::AndJump(t) | Op::OrJump(t) => {
                    let jump_on = matches!(op, Op::OrJump(_));
                    match self.stack.last() {
                        Some(V::Bool(b)) if *b == jump_on => ip = t as usize,
                        Some(V::Bool(_)) => {
                            self.stack.pop();
                        }
                        _ => return Err(err(ln!(), "'and'/'or' need Bool values")),
                    }
                }
                Op::NilJump(t) => {
                    if matches!(self.stack.last(), Some(V::Nil)) {
                        self.stack.pop();
                    } else {
                        ip = t as usize;
                    }
                }
                Op::CallFn(func, argc) => {
                    self.frames.last_mut().unwrap().ip = ip;
                    self.enter(func, None, argc as usize, false, false, ln!())?;
                    reload!();
                }
                Op::Call(argc) => {
                    self.frames.last_mut().unwrap().ip = ip;
                    let callee = self.stack[self.stack.len() - argc as usize - 1].clone();
                    if self.call_value(callee, argc as usize, true, false, ln!())? {
                        reload!();
                    }
                }
                Op::CallBuiltin(b, argc) => {
                    let args = self.stack.split_off(self.stack.len() - argc as usize);
                    let v = builtin(BUILTINS[b as usize], args, ln!(), self)?;
                    self.stack.push(v);
                }
                Op::CallMethod(m, argc) => {
                    self.frames.last_mut().unwrap().ip = ip;
                    let args = self.stack.split_off(self.stack.len() - argc as usize);
                    let recv = pop!();
                    let v = self.method(recv, METHODS[m as usize], args, ln!())?;
                    self.stack.push(v);
                }
                Op::GetProp(prop) => {
                    let o = pop!();
                    let v = match (&o, PROPS[prop as usize]) {
                        (V::List(l), "count") => V::Num(l.borrow().len() as f64),
                        (V::List(l), "isEmpty") => V::Bool(l.borrow().is_empty()),
                        (V::List(l), "first") => l.borrow().first().cloned().unwrap_or(V::Nil),
                        (V::List(l), "last") => l.borrow().last().cloned().unwrap_or(V::Nil),
                        (V::Text(s), "count") => V::Num(s.chars().count() as f64),
                        (V::Text(s), "isEmpty") => V::Bool(s.is_empty()),
                        (V::Range(a, b, inc), "count") => V::Num((b - a + if *inc { 1.0 } else { 0.0 }).max(0.0)),
                        (o, name) => return Err(err(ln!(), format!("a {} has no member '{name}'", o.type_name()))),
                    };
                    self.stack.push(v);
                }
                Op::Index => {
                    let i = pop!();
                    let o = pop!();
                    let v = match (&o, &i) {
                        (V::List(l), V::Num(n)) => {
                            let l = l.borrow();
                            l.get(*n as usize)
                                .filter(|_| *n >= 0.0)
                                .cloned()
                                .ok_or_else(|| err(ln!(), format!("index {} out of range (count is {})", self.show(&i), l.len())))?
                        }
                        (V::Text(s), V::Num(n)) => s
                            .chars()
                            .nth(*n as usize)
                            .map(|c| V::Text(c.to_string().into()))
                            .ok_or_else(|| err(ln!(), format!("index {} out of range", self.show(&i))))?,
                        (o, _) => return Err(err(ln!(), format!("cannot index into a {}", o.type_name()))),
                    };
                    self.stack.push(v);
                }
                Op::SetIndex => {
                    let val = pop!();
                    let i = pop!();
                    let o = pop!();
                    match (&o, &i) {
                        (V::List(l), V::Num(n)) => {
                            let mut l = l.borrow_mut();
                            let len = l.len();
                            match l.get_mut(*n as usize).filter(|_| *n >= 0.0) {
                                Some(slot) => *slot = val,
                                None => return Err(err(ln!(), format!("index {} out of range (count is {len})", self.show(&i)))),
                            }
                        }
                        (o, _) => return Err(err(ln!(), format!("cannot index into a {}", o.type_name()))),
                    }
                }
                Op::MakeList(n) => {
                    let items = self.stack.split_off(self.stack.len() - n as usize);
                    self.stack.push(V::list(items));
                }
                Op::MakeRange(inc) => {
                    let b = pop!();
                    let a = pop!();
                    match (a, b) {
                        (V::Num(a), V::Num(b)) => self.stack.push(V::Range(a, b, inc)),
                        (a, b) => return Err(err(ln!(), format!("range bounds must be Num, got {} and {}", a.type_name(), b.type_name()))),
                    }
                }
                Op::MakeClosure(func, n) => {
                    let captures = self.stack.split_off(self.stack.len() - n as usize);
                    self.stack.push(V::Closure(Rc::new(Closure { func, captures })));
                }
                Op::Concat(n) => {
                    let parts = self.stack.split_off(self.stack.len() - n as usize);
                    let mut s = String::new();
                    for v in &parts {
                        s.push_str(&self.show(v));
                    }
                    self.stack.push(V::Text(s.into()));
                }
                Op::IterInit => {
                    let v = pop!();
                    let it = match v {
                        V::Range(..) => v,
                        // Loops walk a snapshot, so changing the list inside the loop is safe.
                        V::List(l) => V::list(l.borrow().clone()),
                        V::Text(s) => V::list(s.chars().map(|c| V::Text(c.to_string().into())).collect()),
                        v => {
                            return Err(err(ln!(), format!("cannot loop over a {}", v.type_name()))
                                .hint("loop over a list, a range like 0..<10, or a text"))
                        }
                    };
                    self.stack.push(it);
                }
                Op::ForNext(it, idx, exit) => {
                    let i = match self.stack[base + idx as usize] {
                        V::Num(i) => i,
                        _ => 0.0,
                    };
                    let next = match &self.stack[base + it as usize] {
                        V::Range(a, b, inc) => {
                            let x = a + i;
                            let end = if *inc { b + 1.0 } else { *b };
                            (x < end).then_some(V::Num(x))
                        }
                        V::List(l) => l.borrow().get(i as usize).cloned(),
                        _ => None,
                    };
                    match next {
                        Some(v) => {
                            self.stack[base + idx as usize] = V::Num(i + 1.0);
                            self.stack.push(v);
                        }
                        None => ip = exit as usize,
                    }
                }
                Op::Return => {
                    let v = pop!();
                    let fr = self.frames.pop().unwrap();
                    self.stack.truncate(fr.base - fr.callee as usize);
                    if fr.stop {
                        return Ok(v);
                    }
                    self.stack.push(v);
                    reload!();
                }
            }
        }
    }

    fn slow_binop(&self, op: Op, a: V, b: V, line: u32) -> R<V> {
        let bad = |verb: &str| err(line, format!("cannot {verb} {} and {}", a.type_name(), b.type_name()));
        Ok(match op {
            Op::Add => match (&a, &b) {
                (V::List(x), V::List(y)) => {
                    let mut v = x.borrow().clone();
                    v.extend(y.borrow().iter().cloned());
                    V::list(v)
                }
                (V::Text(_), _) | (_, V::Text(_)) => V::Text(format!("{}{}", self.show(&a), self.show(&b)).into()),
                _ => return Err(bad("add")),
            },
            Op::Lt | Op::Gt | Op::Le | Op::Ge => match (&a, &b) {
                (V::Text(x), V::Text(y)) => {
                    let o = x.cmp(y);
                    V::Bool(match op {
                        Op::Lt => o.is_lt(),
                        Op::Gt => o.is_gt(),
                        Op::Le => o.is_le(),
                        _ => o.is_ge(),
                    })
                }
                _ => return Err(bad("compare")),
            },
            _ => return Err(bad("do math with")),
        })
    }

    fn method(&mut self, recv: V, name: &str, args: Vec<V>, line: u32) -> R<V> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(V::Nil);
        let text_arg = |i: usize| match args.get(i) {
            Some(V::Text(s)) => Ok(s.clone()),
            _ => Err(err(line, format!("'{name}' needs a Text argument"))),
        };
        let text = |s: String| V::Text(s.into());
        match (&recv, name) {
            (V::List(l), "append") => {
                l.borrow_mut().push(arg(0));
                Ok(V::Nil)
            }
            (V::List(l), "insert") => {
                let at = match arg(1) {
                    V::Num(n) => n as usize,
                    _ => 0,
                };
                let mut l = l.borrow_mut();
                let at = at.min(l.len());
                l.insert(at, arg(0));
                Ok(V::Nil)
            }
            (V::List(l), "remove") => {
                let V::Num(n) = arg(0) else {
                    return Err(err(line, "'remove' needs an index").hint("list.remove(at: 0)"));
                };
                let mut l = l.borrow_mut();
                if n < 0.0 || n as usize >= l.len() {
                    return Err(err(line, format!("index {n} out of range (count is {})", l.len())));
                }
                Ok(l.remove(n as usize))
            }
            (V::List(l), "map") => {
                let items = l.borrow().clone();
                let f = arg(0);
                let mut out = Vec::with_capacity(items.len());
                for v in items {
                    out.push(self.invoke(&f, vec![v], line)?);
                }
                Ok(V::list(out))
            }
            (V::List(l), "forEach") => {
                let f = arg(0);
                for v in l.borrow().clone() {
                    self.invoke(&f, vec![v], line)?;
                }
                Ok(V::Nil)
            }
            (V::List(l), "filter") => {
                let items = l.borrow().clone();
                let f = arg(0);
                let mut out = Vec::new();
                for v in items {
                    match self.invoke(&f, vec![v.clone()], line)? {
                        V::Bool(true) => out.push(v),
                        V::Bool(false) => {}
                        o => return Err(err(line, format!("filter needs a Bool, got {}", o.type_name()))),
                    }
                }
                Ok(V::list(out))
            }
            (V::List(l), "reduce") => {
                let (mut acc, f) = (arg(0), arg(1));
                for v in l.borrow().clone() {
                    acc = self.invoke(&f, vec![acc, v], line)?;
                }
                Ok(acc)
            }
            (V::List(l), "sum") => {
                let mut s = 0.0;
                for v in l.borrow().iter() {
                    match v {
                        V::Num(n) => s += n,
                        o => return Err(err(line, format!("sum needs numbers, found {}", o.type_name()))),
                    }
                }
                Ok(V::Num(s))
            }
            (V::List(l), "sorted") => {
                let mut items = l.borrow().clone();
                if args.is_empty() {
                    items.sort_by(|a, b| match (a, b) {
                        (V::Num(x), V::Num(y)) => x.total_cmp(y),
                        (V::Text(x), V::Text(y)) => x.cmp(y),
                        _ => std::cmp::Ordering::Equal,
                    });
                } else {
                    let f = arg(0);
                    let mut out: Vec<V> = Vec::with_capacity(items.len());
                    for v in items {
                        let mut at = out.len();
                        for (k, o) in out.iter().enumerate() {
                            if matches!(self.invoke(&f, vec![v.clone(), o.clone()], line)?, V::Bool(true)) {
                                at = k;
                                break;
                            }
                        }
                        out.insert(at, v);
                    }
                    items = out;
                }
                Ok(V::list(items))
            }
            (V::List(l), "reversed") => Ok(V::list(l.borrow().iter().rev().cloned().collect())),
            (V::List(l), "contains") => Ok(V::Bool(l.borrow().contains(&arg(0)))),
            (V::List(l), "joined") => {
                let sep = if args.is_empty() { "".into() } else { text_arg(0)? };
                let parts: Vec<String> = l.borrow().iter().map(|v| self.show(v)).collect();
                Ok(text(parts.join(&sep)))
            }
            (V::Text(s), "uppercased") => Ok(text(s.to_uppercase())),
            (V::Text(s), "lowercased") => Ok(text(s.to_lowercase())),
            (V::Text(s), "trimmed") => Ok(text(s.trim().to_string())),
            (V::Text(s), "contains") => Ok(V::Bool(s.contains(&*text_arg(0)?))),
            (V::Text(s), "hasPrefix") => Ok(V::Bool(s.starts_with(&*text_arg(0)?))),
            (V::Text(s), "hasSuffix") => Ok(V::Bool(s.ends_with(&*text_arg(0)?))),
            (V::Text(s), "replacing") => Ok(text(s.replace(&*text_arg(0)?, &text_arg(1)?))),
            (V::Text(s), "split") => {
                let sep = text_arg(0)?;
                Ok(V::list(s.split(&*sep).map(|p| V::Text(p.into())).collect()))
            }
            (V::Text(s), "reversed") => Ok(text(s.chars().rev().collect())),
            _ => Err(err(line, format!("a {} has no method '{name}'", recv.type_name()))),
        }
    }
}

fn builtin(name: &str, args: Vec<V>, line: u32, vm: &Vm) -> R<V> {
    let num = |i: usize| match args.get(i) {
        Some(V::Num(n)) => Ok(*n),
        _ => Err(err(line, format!("'{name}' takes a Num"))),
    };
    Ok(match name {
        "print" => {
            let s: Vec<String> = args.iter().map(|a| vm.show(a)).collect();
            println!("{}", s.join(" "));
            V::Nil
        }
        "text" => V::Text(args.first().map(|v| vm.show(v)).unwrap_or_default().into()),
        "num" => match args.first() {
            Some(V::Text(s)) => s.trim().parse::<f64>().map(V::Num).unwrap_or(V::Nil),
            Some(V::Num(n)) => V::Num(*n),
            _ => V::Nil,
        },
        "type" => V::Text(args.first().map(|v| v.type_name()).unwrap_or("Nil").into()),
        "round" => V::Num(num(0)?.round()),
        "floor" => V::Num(num(0)?.floor()),
        "ceil" => V::Num(num(0)?.ceil()),
        "abs" => V::Num(num(0)?.abs()),
        "sqrt" => V::Num(num(0)?.sqrt()),
        "min" => V::Num(num(0)?.min(num(1)?)),
        "max" => V::Num(num(0)?.max(num(1)?)),
        "range" => V::Range(num(0)?, num(1)?, false),
        "clock" => V::Num(START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0),
        _ => unreachable!(),
    })
}
