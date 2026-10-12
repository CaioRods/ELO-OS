//! Elo VM: compiles programs to compact bytecode and runs them on a stack machine.
//!
//! Variables become numbered slots (no name lookups at run time), calls to known functions
//! are direct, and loops over ranges run without building lists. The VM covers the whole
//! language — structs, enums, maps, match, closures, `?.`, and the time statements
//! (`after`, `every`, `when`). The only thing still left to the tree-walking interpreter is
//! a function declared inside another function; `compile` reports such features by name.

use std::cell::RefCell;
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::ast::*;
use crate::error::EloError;

type R<T> = Result<T, EloError>;

const MAX_DEPTH: usize = 2000;
const BUILTINS: [&str; 13] = ["print", "text", "num", "round", "floor", "ceil", "abs", "sqrt", "min", "max", "type", "range", "clock"];

static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

// ── Values ──────────────────────────────────────────────────────────────────────────

#[derive(Clone)]
pub enum V {
    Num(f64),
    Bool(bool),
    Nil,
    Text(Rc<str>),
    List(Rc<RefCell<Vec<V>>>),
    Map(Rc<RefCell<Vec<(V, V)>>>),
    Range(f64, f64, bool),
    Fn(u32),
    Closure(Rc<Closure>),
    Builtin(u8),
    /// A struct method bound to its instance: (self, function).
    Bound(Rc<(V, u32)>),
    Instance(Rc<RefCell<Inst>>),
    /// The struct type itself (callable: memberwise init).
    Type(u32),
    Enum(u32),
    Case(Rc<str>),
}

pub struct Closure {
    func: u32,
    captures: Vec<V>,
}

#[derive(Clone)]
pub struct Inst {
    def: u32,
    fields: Vec<V>,
}

impl V {
    fn list(v: Vec<V>) -> V {
        V::List(Rc::new(RefCell::new(v)))
    }

    fn text(s: impl Into<Rc<str>>) -> V {
        V::Text(s.into())
    }

    fn kind(&self) -> &'static str {
        match self {
            V::Num(_) => "Num",
            V::Bool(_) => "Bool",
            V::Nil => "Nil",
            V::Text(_) => "Text",
            V::List(_) => "List",
            V::Map(_) => "Map",
            V::Range(..) => "Range",
            V::Fn(_) | V::Closure(_) | V::Builtin(_) | V::Bound(_) => "Fn",
            V::Instance(_) => "struct",
            V::Type(_) => "type",
            V::Enum(_) => "enum",
            V::Case(_) => "Case",
        }
    }

    /// Value semantics: storing a list, map or struct stores a copy.
    fn copied(&self) -> V {
        match self {
            V::List(l) => V::list(l.borrow().clone()),
            V::Map(m) => V::Map(Rc::new(RefCell::new(m.borrow().clone()))),
            V::Instance(i) => V::Instance(Rc::new(RefCell::new(i.borrow().clone()))),
            v => v.clone(),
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
            (V::Map(a), V::Map(b)) => *a.borrow() == *b.borrow(),
            (V::Range(a, b, c), V::Range(x, y, z)) => a == x && b == y && c == z,
            (V::Fn(a), V::Fn(b)) => a == b,
            (V::Closure(a), V::Closure(b)) => Rc::ptr_eq(a, b),
            (V::Builtin(a), V::Builtin(b)) => a == b,
            (V::Instance(a), V::Instance(b)) => {
                let (a, b) = (a.borrow(), b.borrow());
                a.def == b.def && a.fields == b.fields
            }
            (V::Type(a), V::Type(b)) | (V::Enum(a), V::Enum(b)) => a == b,
            (V::Case(a), V::Case(b)) => a == b,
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
    Dup,
    Dup2,
    GetLocal(u32),
    SetLocal(u32),
    GetGlobal(u32),
    SetGlobal(u32),
    /// Value semantics: replace a list/map/struct on top of the stack by a copy.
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
    /// Pops a Bool; jumps when true.
    JumpIfTrue(u32),
    /// `and`: if the top is false, keep it and jump; otherwise pop it.
    AndJump(u32),
    /// `or`: if the top is true, keep it and jump; otherwise pop it.
    OrJump(u32),
    /// `??`: if the top is not nil, keep it and jump; otherwise pop it.
    NilJump(u32),
    /// `?.`: if the top is nil, keep it and jump past the member access.
    IfNilJump(u32),
    Call(u32),
    CallFn(u32, u32),
    CallBuiltin(u32, u32),
    /// CallMember(name, argc): `obj.name(args)` — struct methods and built-in methods.
    CallMember(u32, u32),
    GetMember(u32),
    SetField(u32),
    /// New(struct, argc, labels): memberwise init; `labels` maps each argument to a field.
    New(u32, u32, u32),
    Index,
    SetIndex,
    MakeList(u32),
    MakeMap(u32),
    MakeRange(bool),
    MakeClosure(u32, u32),
    Concat(u32),
    IterInit,
    /// ForNext(iterator slot, index slot, exit): pushes the next item or jumps to exit.
    ForNext(u32, u32, u32),
    /// Pops a pattern and a value; pushes whether the value matches (ranges contain numbers).
    Matches,
    /// Pops the value no `case` matched and fails.
    NoMatch,
    /// Schedule(every): [ms, body] for `after`, [ms, times, body] for `every`.
    Schedule(bool),
    /// [condition, body]: registers a `when`.
    When,
    /// Re-checks `when` conditions after a variable changed.
    Watch,
    Return,
    // Superinstructions (made by `optimize`): an operator applied to two operands read
    // directly, instead of three separate instructions. `kind` indexes ARITH.
    /// local (op) constant — `n - 1`, `i < 10`
    ArithLC(u8, u32, u32),
    /// global (op) constant — top-level loops
    ArithGC(u8, u32, u32),
    /// local (op) local — `a + b`
    ArithLL(u8, u32, u32),
}

const ARITH: [Op; 9] = [Op::Add, Op::Sub, Op::Mul, Op::Div, Op::Rem, Op::Lt, Op::Gt, Op::Le, Op::Ge];

fn arith_kind(op: &Op) -> Option<u8> {
    ARITH.iter().position(|a| std::mem::discriminant(a) == std::mem::discriminant(op)).map(|k| k as u8)
}

/// Number fast path of an arithmetic/comparison kind; None on division by zero.
#[inline(always)]
fn num_op(kind: u8, x: f64, y: f64) -> Option<V> {
    Some(match kind {
        0 => V::Num(x + y),
        1 => V::Num(x - y),
        2 => V::Num(x * y),
        3 if y == 0.0 => return None,
        3 => V::Num(x / y),
        4 if y == 0.0 => return None,
        4 => V::Num(x % y),
        5 => V::Bool(x < y),
        6 => V::Bool(x > y),
        7 => V::Bool(x <= y),
        _ => V::Bool(x >= y),
    })
}

fn jump_target(op: &mut Op) -> Option<&mut u32> {
    match op {
        Op::Jump(t) | Op::JumpIfFalse(t) | Op::JumpIfTrue(t) | Op::AndJump(t) | Op::OrJump(t) | Op::NilJump(t) | Op::IfNilJump(t) => Some(t),
        Op::ForNext(_, _, t) => Some(t),
        _ => None,
    }
}

/// Peephole pass: fuses `read, read, operator` into one superinstruction, then fixes jumps.
/// Sequences that a jump lands in the middle of are left alone.
fn optimize(f: &mut Func) {
    let n = f.code.len();
    let mut targeted = vec![false; n + 1];
    for op in f.code.iter_mut() {
        if let Some(t) = jump_target(op) {
            targeted[*t as usize] = true;
        }
    }
    let (mut code, mut lines, mut map) = (Vec::with_capacity(n), Vec::with_capacity(n), vec![0u32; n + 1]);
    let mut i = 0;
    while i < n {
        map[i] = code.len() as u32;
        if i + 2 < n && !targeted[i + 1] && !targeted[i + 2] {
            if let Some(k) = arith_kind(&f.code[i + 2]) {
                let fused = match (f.code[i], f.code[i + 1]) {
                    (Op::GetLocal(s), Op::Const(c)) => Some(Op::ArithLC(k, s, c)),
                    (Op::GetGlobal(g), Op::Const(c)) => Some(Op::ArithGC(k, g, c)),
                    (Op::GetLocal(a), Op::GetLocal(b)) => Some(Op::ArithLL(k, a, b)),
                    _ => None,
                };
                if let Some(op) = fused {
                    code.push(op);
                    lines.push(f.lines[i + 2]);
                    map[i + 1] = map[i];
                    map[i + 2] = map[i];
                    i += 3;
                    continue;
                }
            }
        }
        code.push(f.code[i]);
        lines.push(f.lines[i]);
        i += 1;
    }
    map[n] = code.len() as u32;
    for op in code.iter_mut() {
        if let Some(t) = jump_target(op) {
            *t = map[*t as usize];
        }
    }
    f.code = code;
    f.lines = lines;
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

struct StructInfo {
    name: String,
    fields: Vec<String>,
    index: HashMap<String, u32>,
    /// Function computing each field's default value, if it has one.
    defaults: Vec<Option<u32>>,
    methods: HashMap<String, u32>,
}

struct EnumInfo {
    name: String,
    cases: Vec<String>,
}

pub struct Program {
    funcs: Vec<Func>,
    nglobals: usize,
    main: u32,
    names: Vec<String>,
    structs: Vec<StructInfo>,
    enums: Vec<EnumInfo>,
    /// For each memberwise init site: the field each argument goes to.
    inits: Vec<Vec<u32>>,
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
    temps: u32,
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
    structs: Vec<StructInfo>,
    struct_ids: HashMap<String, u32>,
    enums: Vec<EnumInfo>,
    enum_ids: HashMap<String, u32>,
    names: Vec<String>,
    name_ids: HashMap<String, u32>,
    inits: Vec<Vec<u32>>,
    has_when: bool,
    line: u32,
}

type C<T> = Result<T, String>;

fn uses_when(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|s| match s {
        Stmt::When { .. } => true,
        Stmt::If { then, els, .. } => uses_when(then) || els.as_deref().is_some_and(uses_when),
        Stmt::While { body, .. } | Stmt::For { body, .. } => uses_when(body),
        Stmt::After { body, .. } | Stmt::Every { body, .. } => uses_when(body),
        Stmt::Match { arms, els, .. } => arms.iter().any(|(_, b)| uses_when(b)) || els.as_deref().is_some_and(uses_when),
        Stmt::Fn(d) => uses_when(&d.body),
        Stmt::Struct(d) => d.methods.iter().any(|m| uses_when(&m.body)),
        _ => false,
    })
}

/// Compiles a program for the VM, or names the first feature the VM does not cover yet.
pub fn compile(prog: &[Stmt]) -> C<Program> {
    let mut c = Compiler {
        stack: Vec::new(),
        globals: HashMap::new(),
        funcs: Vec::new(),
        top_fns: HashMap::new(),
        structs: Vec::new(),
        struct_ids: HashMap::new(),
        enums: Vec::new(),
        enum_ids: HashMap::new(),
        names: Vec::new(),
        name_ids: HashMap::new(),
        inits: Vec::new(),
        has_when: uses_when(prog),
        line: 0,
    };

    // Declarations are hoisted: functions, struct methods and enums are known up front.
    let mut methods: Vec<(u32, Rc<FnDef>)> = Vec::new();
    let mut defaults: Vec<(u32, usize, Expr)> = Vec::new();
    for s in prog {
        match s {
            Stmt::Fn(d) => {
                let idx = c.reserve();
                c.top_fns.insert(d.name.clone(), (idx, d.clone()));
                c.global(&d.name);
            }
            Stmt::Struct(d) => {
                let id = c.structs.len() as u32;
                let mut info = StructInfo {
                    name: d.name.clone(),
                    fields: d.fields.iter().map(|f| f.name.clone()).collect(),
                    index: d.fields.iter().enumerate().map(|(i, f)| (f.name.clone(), i as u32)).collect(),
                    defaults: vec![None; d.fields.len()],
                    methods: HashMap::new(),
                };
                for (i, f) in d.fields.iter().enumerate() {
                    if let Some(e) = &f.default {
                        let idx = c.reserve();
                        info.defaults[i] = Some(idx);
                        defaults.push((idx, i, e.clone()));
                    }
                }
                for m in &d.methods {
                    let idx = c.reserve();
                    info.methods.insert(m.name.clone(), idx);
                    methods.push((idx, m.clone()));
                }
                c.structs.push(info);
                c.struct_ids.insert(d.name.clone(), id);
                c.global(&d.name);
            }
            Stmt::Enum(d) => {
                c.enum_ids.insert(d.name.clone(), c.enums.len() as u32);
                c.enums.push(EnumInfo { name: d.name.clone(), cases: d.cases.clone() });
                c.global(&d.name);
            }
            _ => {}
        }
    }
    c.collect_globals(prog);

    // main: store functions, types and enums in their globals, then run the statements.
    c.begin(false, true, &[]);
    let mut decls: Vec<(String, V)> = c.top_fns.iter().map(|(n, (i, _))| (n.clone(), V::Fn(*i))).collect();
    decls.extend(c.struct_ids.iter().map(|(n, i)| (n.clone(), V::Type(*i))));
    decls.extend(c.enum_ids.iter().map(|(n, i)| (n.clone(), V::Enum(*i))));
    for (name, v) in decls {
        let k = c.konst(v);
        c.emit(Op::Const(k));
        let g = c.globals[&name];
        c.emit(Op::SetGlobal(g));
    }
    for s in prog {
        if !matches!(s, Stmt::Fn(_) | Stmt::Struct(_) | Stmt::Enum(_)) {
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
        let f = c.function(&def, &def.params)?;
        c.funcs[idx as usize] = Some(f);
    }
    for (idx, def) in methods {
        let mut params = vec!["self".to_string()];
        params.extend(def.params.iter().cloned());
        let f = c.function(&def, &params)?;
        c.funcs[idx as usize] = Some(f);
    }
    for (idx, field, e) in defaults {
        c.begin(false, false, &[]);
        c.expr(&e)?;
        c.emit(Op::Return);
        let mut f = c.end().func;
        f.name = format!("default #{field}");
        c.funcs[idx as usize] = Some(f);
    }
    let nglobals = c.globals.len();
    Ok(Program {
        funcs: c.funcs.into_iter().map(|f| f.expect("every function compiled")).collect(),
        nglobals,
        main: main_idx,
        names: c.names,
        structs: c.structs,
        enums: c.enums,
        inits: c.inits,
    })
}

impl Compiler {
    fn reserve(&mut self) -> u32 {
        self.funcs.push(None);
        (self.funcs.len() - 1) as u32
    }

    fn global(&mut self, name: &str) -> u32 {
        let n = self.globals.len() as u32;
        *self.globals.entry(name.to_string()).or_insert(n)
    }

    fn name(&mut self, n: &str) -> u32 {
        if let Some(&i) = self.name_ids.get(n) {
            return i;
        }
        self.names.push(n.to_string());
        let i = (self.names.len() - 1) as u32;
        self.name_ids.insert(n.to_string(), i);
        i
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
                Stmt::Match { arms, els, .. } => {
                    for (_, b) in arms {
                        self.collect_globals(b);
                    }
                    if let Some(e) = els {
                        self.collect_globals(e);
                    }
                }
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
            temps: 0,
        });
    }

    fn end(&mut self) -> FnState {
        let mut st = self.stack.pop().unwrap();
        st.func.capture_slots = st.captures.iter().map(|c| c.1).collect();
        optimize(&mut st.func);
        st
    }

    fn function(&mut self, def: &FnDef, params: &[String]) -> C<Func> {
        self.begin(false, false, params);
        for s in &def.body {
            self.stmt(s)?;
        }
        self.emit(Op::Nil);
        self.emit(Op::Return);
        let mut f = self.end().func;
        f.name = def.name.clone();
        Ok(f)
    }

    /// Compiles statements as a closure with no parameters (timer and `when` bodies).
    fn closure_of(&mut self, name: &str, params: &[String], body: &[Stmt]) -> C<()> {
        self.begin(true, false, params);
        for s in body {
            self.stmt(s)?;
        }
        self.emit(Op::Nil);
        self.emit(Op::Return);
        let st = self.end();
        let mut f = st.func;
        f.name = name.into();
        let idx = self.funcs.len() as u32;
        self.funcs.push(Some(f));
        for (_, _, parent_slot) in &st.captures {
            self.emit(Op::GetLocal(*parent_slot));
        }
        self.emit(Op::MakeClosure(idx, st.captures.len() as u32));
        Ok(())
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
            Op::JumpIfTrue(_) => Op::JumpIfTrue(to),
            Op::AndJump(_) => Op::AndJump(to),
            Op::OrJump(_) => Op::OrJump(to),
            Op::NilJump(_) => Op::NilJump(to),
            Op::IfNilJump(_) => Op::IfNilJump(to),
            Op::ForNext(a, b, _) => Op::ForNext(a, b, to),
            op => op,
        };
    }

    fn konst(&mut self, v: V) -> u32 {
        let f = &mut self.cur().func;
        f.consts.push(v);
        (f.consts.len() - 1) as u32
    }

    fn num(&mut self, n: f64) {
        let k = self.konst(V::Num(n));
        self.emit(Op::Const(k));
    }

    fn new_local(&mut self, name: &str) -> u32 {
        let st = self.cur();
        let slot = st.func.nlocals;
        st.func.nlocals += 1;
        st.locals.insert(name.to_string(), slot);
        slot
    }

    fn temp(&mut self) -> u32 {
        let n = self.cur().temps;
        self.cur().temps += 1;
        self.new_local(&format!("@t{n}"))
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

    /// Values read from variables are copied when stored (value semantics).
    fn value(&mut self, e: &Expr) -> C<()> {
        self.expr(e)?;
        if matches!(e, Expr::Var(..) | Expr::Index(..) | Expr::Field(..)) {
            self.emit(Op::Copy);
        }
        Ok(())
    }

    fn watch(&mut self) {
        if self.has_when {
            self.emit(Op::Watch);
        }
    }

    fn end_loop(&mut self) {
        let ctx = self.cur().loops.pop().unwrap();
        for b in ctx.breaks {
            self.patch(b);
        }
    }

    fn stmt(&mut self, s: &Stmt) -> C<()> {
        match s {
            Stmt::Let { name, value, line, .. } => {
                self.line = *line as u32;
                self.value(value)?;
                self.declare(name);
                self.watch();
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
                    Target::Field(obj, field) => {
                        let n = self.name(field);
                        self.expr(obj)?;
                        if let Some(op) = op {
                            self.emit(Op::Dup);
                            self.emit(Op::GetMember(n));
                            self.expr(value)?;
                            self.emit(arith(op)?);
                        } else {
                            self.value(value)?;
                        }
                        self.emit(Op::SetField(n));
                    }
                }
                self.watch();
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
                self.end_loop();
            }
            Stmt::For { var, iter, body, line } => {
                self.line = *line as u32;
                self.expr(iter)?;
                self.emit(Op::IterInit);
                let it = self.temp();
                let idx = self.temp();
                self.emit(Op::SetLocal(it));
                self.num(0.0);
                self.emit(Op::SetLocal(idx));
                let start = self.here();
                let next = self.emit(Op::ForNext(it, idx, 0));
                self.declare(var);
                self.cur().loops.push(LoopCtx { start, breaks: Vec::new() });
                self.block(body)?;
                self.emit(Op::Jump(start));
                self.patch(next);
                self.end_loop();
            }
            Stmt::Match { value, arms, els, line } => {
                self.line = *line as u32;
                self.expr(value)?;
                let v = self.temp();
                self.emit(Op::SetLocal(v));
                let mut ends = Vec::new();
                for (pats, body) in arms {
                    let mut hits = Vec::new();
                    for p in pats {
                        self.emit(Op::GetLocal(v));
                        match p {
                            Expr::Case(c, _) => {
                                let k = self.konst(V::Case(c.as_str().into()));
                                self.emit(Op::Const(k));
                            }
                            p => self.expr(p)?,
                        }
                        self.emit(Op::Matches);
                        hits.push(self.emit(Op::JumpIfTrue(0)));
                    }
                    let skip = self.emit(Op::Jump(0));
                    for h in hits {
                        self.patch(h);
                    }
                    self.block(body)?;
                    ends.push(self.emit(Op::Jump(0)));
                    self.patch(skip);
                }
                match els {
                    Some(b) => self.block(b)?,
                    None => {
                        self.emit(Op::GetLocal(v));
                        self.emit(Op::NoMatch);
                    }
                }
                for e in ends {
                    self.patch(e);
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
            Stmt::After { amount, unit_ms, body, line } => {
                self.line = *line as u32;
                self.expr(amount)?;
                self.num(*unit_ms);
                self.emit(Op::Mul);
                self.closure_of("after", &[], body)?;
                self.line = *line as u32;
                self.emit(Op::Schedule(false));
            }
            Stmt::Every { amount, unit_ms, times, body, line } => {
                self.line = *line as u32;
                self.expr(amount)?;
                self.num(*unit_ms);
                self.emit(Op::Mul);
                match times {
                    Some(t) => self.expr(t)?,
                    None => {
                        self.emit(Op::Nil);
                    }
                }
                self.closure_of("every", &[], body)?;
                self.line = *line as u32;
                self.emit(Op::Schedule(true));
            }
            Stmt::When { cond, body, line } => {
                self.line = *line as u32;
                self.closure_of("when", &[], &[Stmt::Return(Some((**cond).clone()), *line)])?;
                self.closure_of("when", &[], body)?;
                self.line = *line as u32;
                self.emit(Op::When);
            }
            Stmt::Fn(_) => return Err("functions declared inside functions or blocks".into()),
            Stmt::Struct(_) | Stmt::Enum(_) => return Err("types declared inside functions or blocks".into()),
            Stmt::View(_) => return Err("views (they run in ELO UI)".into()),
        }
        Ok(())
    }

    fn args(&mut self, args: &[Arg]) -> C<()> {
        for a in args {
            self.value(&a.value)?;
        }
        Ok(())
    }

    fn expr(&mut self, e: &Expr) -> C<()> {
        match e {
            Expr::Num(n) => self.num(*n),
            Expr::Bool(b) => {
                self.emit(if *b { Op::True } else { Op::False });
            }
            Expr::Nil => {
                self.emit(Op::Nil);
            }
            Expr::Str(parts) => {
                if let [StrPart::Lit(s)] = parts.as_slice() {
                    let k = self.konst(V::text(s.as_str()));
                    self.emit(Op::Const(k));
                    return Ok(());
                }
                for p in parts {
                    match p {
                        StrPart::Lit(s) => {
                            let k = self.konst(V::text(s.as_str()));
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
            Expr::Map(pairs, _) => {
                for (k, v) in pairs {
                    self.expr(k)?;
                    self.value(v)?;
                }
                self.emit(Op::MakeMap(pairs.len() as u32));
            }
            Expr::Case(c, _) => {
                let k = self.konst(V::Case(c.as_str().into()));
                self.emit(Op::Const(k));
            }
            Expr::Binding(..) => return Err("bindings".into()),
            Expr::Range(a, b, inc, line) => {
                self.line = *line as u32;
                self.expr(a)?;
                self.expr(b)?;
                self.emit(Op::MakeRange(*inc));
            }
            Expr::Closure(def) => self.closure_of("closure", &def.params, &def.body)?,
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
                let n = self.name(name);
                self.expr(obj)?;
                self.line = *line as u32;
                if *optional {
                    let j = self.emit(Op::IfNilJump(0));
                    self.emit(Op::GetMember(n));
                    self.patch(j);
                } else {
                    self.emit(Op::GetMember(n));
                }
            }
            Expr::Index(obj, i, line) => {
                self.expr(obj)?;
                self.expr(i)?;
                self.line = *line as u32;
                self.emit(Op::Index);
            }
            Expr::Call(f, args, line) => {
                // Method: struct methods and built-ins (list.map { ... }, text.split(" ")).
                if let Expr::Field(obj, name, false, _) = &**f {
                    let n = self.name(name);
                    self.expr(obj)?;
                    self.args(args)?;
                    self.line = *line as u32;
                    self.emit(Op::CallMember(n, args.len() as u32));
                    return Ok(());
                }
                if let Expr::Var(name, _) = &**f {
                    let loc = self.resolve(name);
                    if let Some(Loc::Global(_)) = loc {
                        // Memberwise init of a struct: Device(name: "LED", room: "Bedroom").
                        if let Some(&sid) = self.struct_ids.get(name) {
                            let info = &self.structs[sid as usize];
                            let mut map = Vec::with_capacity(args.len());
                            for (k, a) in args.iter().enumerate() {
                                map.push(match &a.label {
                                    Some(l) => *info.index.get(l).ok_or_else(|| format!("field '{l}'"))?,
                                    None => k as u32,
                                });
                            }
                            self.inits.push(map);
                            let init = (self.inits.len() - 1) as u32;
                            self.args(args)?;
                            self.line = *line as u32;
                            self.emit(Op::New(sid, args.len() as u32, init));
                            return Ok(());
                        }
                        // Direct call to a top-level function (labels must follow parameter order).
                        if let Some((idx, def)) = self.top_fns.get(name).cloned() {
                            for (k, a) in args.iter().enumerate() {
                                if let Some(l) = &a.label {
                                    if def.params.get(k) != Some(l) {
                                        return Err("labeled arguments out of order".into());
                                    }
                                }
                            }
                            self.args(args)?;
                            self.line = *line as u32;
                            self.emit(Op::CallFn(idx, args.len() as u32));
                            return Ok(());
                        }
                    }
                    if let Some(Loc::Builtin(b)) = loc {
                        self.args(args)?;
                        self.line = *line as u32;
                        self.emit(Op::CallBuiltin(b as u32, args.len() as u32));
                        return Ok(());
                    }
                }
                self.expr(f)?;
                self.args(args)?;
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
    /// Return to native code (a method calling a closure, a timer) instead of continuing.
    stop: bool,
}

struct Timer {
    due: f64,
    seq: u64,
    body: V,
    /// (interval in ms, remaining runs — None means forever)
    repeat: Option<(f64, Option<u64>)>,
}

impl PartialEq for Timer {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Timer {}
impl PartialOrd for Timer {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Timer {
    fn cmp(&self, o: &Self) -> Ordering {
        self.due.total_cmp(&o.due).then(self.seq.cmp(&o.seq))
    }
}

struct Watcher {
    cond: V,
    body: V,
    last: bool,
}

pub struct Vm<'p> {
    p: &'p Program,
    stack: Vec<V>,
    frames: Vec<Frame>,
    globals: Vec<V>,
    timers: BinaryHeap<Reverse<Timer>>,
    seq: u64,
    /// Program clock in ms since start (virtual in --fast mode).
    clock: f64,
    fast: bool,
    start: Instant,
    watchers: Vec<Watcher>,
    checking: bool,
}

pub fn run(p: &Program, fast: bool) -> R<()> {
    START.get_or_init(Instant::now);
    // ELO_DUMP=1 prints the bytecode of every function (debugging the compiler).
    if std::env::var_os("ELO_DUMP").is_some() {
        for (i, f) in p.funcs.iter().enumerate() {
            eprintln!("fn #{i} {} (arity {}, locals {})", f.name, f.arity, f.nlocals);
            for (k, op) in f.code.iter().enumerate() {
                eprintln!("  {k:3}  {op:?}");
            }
        }
    }
    let mut vm = Vm {
        p,
        stack: Vec::with_capacity(1024),
        frames: Vec::with_capacity(64),
        globals: vec![V::Nil; p.nglobals],
        timers: BinaryHeap::new(),
        seq: 0,
        clock: 0.0,
        fast,
        start: Instant::now(),
        watchers: Vec::new(),
        checking: false,
    };
    vm.enter(p.main, None, 0, false, true, 0)?;
    vm.exec()?;
    vm.event_loop()
}

/// Numbers (the common case) are copied without going through the full `clone`.
#[inline(always)]
fn fast_clone(v: &V) -> V {
    match v {
        V::Num(n) => V::Num(*n),
        v => v.clone(),
    }
}

fn err(line: u32, msg: impl Into<String>) -> EloError {
    EloError::new(line as usize, msg)
}

fn fmt_clock(ms: f64) -> String {
    let s = (ms / 1000.0) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

impl<'p> Vm<'p> {
    fn show(&self, v: &V) -> String {
        let quoted = |x: &V| match x {
            V::Text(s) => format!("\"{s}\""),
            x => self.show(x),
        };
        match v {
            V::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", *n as i64),
            V::Num(n) => format!("{n}"),
            V::Bool(b) => format!("{b}"),
            V::Nil => "nil".into(),
            V::Text(s) => s.to_string(),
            V::List(l) => {
                let items: Vec<String> = l.borrow().iter().map(quoted).collect();
                format!("[{}]", items.join(", "))
            }
            V::Map(m) => {
                let m = m.borrow();
                if m.is_empty() {
                    return "[:]".into();
                }
                let items: Vec<String> = m.iter().map(|(k, v)| format!("{}: {}", quoted(k), quoted(v))).collect();
                format!("[{}]", items.join(", "))
            }
            V::Range(a, b, inc) => format!("{}{}{}", self.show(&V::Num(*a)), if *inc { "..." } else { "..<" }, self.show(&V::Num(*b))),
            V::Fn(i) => format!("<fn {}>", self.p.funcs[*i as usize].name),
            V::Closure(_) => "<fn closure>".into(),
            V::Bound(b) => format!("<fn {}>", self.p.funcs[b.1 as usize].name),
            V::Builtin(b) => format!("<fn {}>", BUILTINS[*b as usize]),
            V::Instance(i) => {
                let i = i.borrow();
                let s = &self.p.structs[i.def as usize];
                let fields: Vec<String> = s.fields.iter().zip(&i.fields).map(|(n, v)| format!("{n}: {}", quoted(v))).collect();
                format!("{}({})", s.name, fields.join(", "))
            }
            V::Type(t) => format!("<type {}>", self.p.structs[*t as usize].name),
            V::Enum(e) => format!("<enum {}>", self.p.enums[*e as usize].name),
            V::Case(c) => format!(".{c}"),
        }
    }

    fn type_name(&self, v: &V) -> String {
        match v {
            V::Instance(i) => self.p.structs[i.borrow().def as usize].name.clone(),
            V::Type(t) => format!("type {}", self.p.structs[*t as usize].name),
            V::Enum(e) => format!("enum {}", self.p.enums[*e as usize].name),
            v => v.kind().into(),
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
            self.stack.truncate(base + argc.min(f.arity as usize));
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

    /// Calls a value with `argc` arguments on the stack (callee just below them when `callee`).
    /// Returns true when a new frame was entered; built-ins and inits finish immediately.
    fn call_value(&mut self, f: V, argc: usize, callee: bool, stop: bool, line: u32) -> R<bool> {
        match f {
            V::Fn(i) => self.enter(i, None, argc, callee, stop, line).map(|_| true),
            V::Closure(c) => self.enter(c.func, Some(&c), argc, callee, stop, line).map(|_| true),
            V::Bound(b) => {
                // Put `self` in front of the arguments (in the callee slot, if there is one).
                let at = self.stack.len() - argc;
                if callee {
                    self.stack[at - 1] = b.0.clone();
                } else {
                    self.stack.insert(at, b.0.clone());
                }
                self.enter(b.1, None, argc + 1, false, stop, line).map(|_| true)
            }
            V::Builtin(b) => {
                let args = self.stack.split_off(self.stack.len() - argc);
                if callee {
                    self.stack.pop();
                }
                let v = self.builtin(BUILTINS[b as usize], args, line)?;
                self.stack.push(v);
                Ok(false)
            }
            V::Type(t) => {
                let args = self.stack.split_off(self.stack.len() - argc);
                if callee {
                    self.stack.pop();
                }
                let map: Vec<u32> = (0..argc as u32).collect();
                let v = self.new_instance(t, args, &map, line)?;
                self.stack.push(v);
                Ok(false)
            }
            v => Err(err(line, format!("a {} is not a function", self.type_name(&v)))),
        }
    }

    /// Calls a function value from native code and returns its result.
    fn invoke(&mut self, f: &V, args: Vec<V>, line: u32) -> R<V> {
        let argc = args.len();
        self.stack.extend(args);
        if self.call_value(f.clone(), argc, false, true, line)? {
            self.exec()
        } else {
            Ok(self.stack.pop().unwrap())
        }
    }

    /// Like `invoke`, but leaves the machine clean if the call fails.
    fn try_invoke(&mut self, f: &V, args: Vec<V>) -> R<V> {
        let (frames, stack) = (self.frames.len(), self.stack.len());
        let r = self.invoke(f, args, 0);
        if r.is_err() {
            self.frames.truncate(frames);
            self.stack.truncate(stack);
        }
        r
    }

    fn new_instance(&mut self, sid: u32, args: Vec<V>, map: &[u32], line: u32) -> R<V> {
        let info = &self.p.structs[sid as usize];
        let mut fields: Vec<Option<V>> = vec![None; info.fields.len()];
        for (v, &pos) in args.into_iter().zip(map) {
            match fields.get_mut(pos as usize) {
                Some(slot) => *slot = Some(v),
                None => return Err(err(line, format!("too many arguments for {}", info.name))),
            }
        }
        let mut out = Vec::with_capacity(fields.len());
        for (i, v) in fields.into_iter().enumerate() {
            out.push(match (v, info.defaults[i]) {
                (Some(v), _) => v,
                (None, Some(f)) => self.invoke(&V::Fn(f), Vec::new(), line)?,
                (None, None) => return Err(err(line, format!("missing argument '{}' for {}", info.fields[i], info.name))),
            });
        }
        Ok(V::Instance(Rc::new(RefCell::new(Inst { def: sid, fields: out }))))
    }

    fn schedule(&mut self, due: f64, body: V, repeat: Option<(f64, Option<u64>)>) {
        self.seq += 1;
        self.timers.push(Reverse(Timer { due, seq: self.seq, body, repeat }));
    }

    /// Runs `when` bodies whose condition just turned true. A condition that fails (for
    /// example, a variable not declared yet) counts as false.
    fn check_watchers(&mut self) -> R<()> {
        if self.checking || self.watchers.is_empty() {
            return Ok(());
        }
        self.checking = true;
        let mut r = Ok(());
        for i in 0..self.watchers.len() {
            let cond = self.watchers[i].cond.clone();
            let now = matches!(self.try_invoke(&cond, Vec::new()), Ok(V::Bool(true)));
            let fire = now && !self.watchers[i].last;
            self.watchers[i].last = now;
            if fire {
                let body = self.watchers[i].body.clone();
                if let Err(e) = self.invoke(&body, Vec::new(), 0) {
                    r = Err(e);
                    break;
                }
            }
        }
        self.checking = false;
        r
    }

    fn event_loop(&mut self) -> R<()> {
        while let Some(Reverse(t)) = self.timers.pop() {
            if self.fast {
                println!("[+{}]", fmt_clock(t.due));
            } else {
                let target = self.start + Duration::from_secs_f64(t.due / 1000.0);
                let now = Instant::now();
                if target > now {
                    std::thread::sleep(target - now);
                }
            }
            self.clock = t.due;
            self.invoke(&t.body, Vec::new(), 0)?;
            if let Some((every, remaining)) = t.repeat {
                let remaining = remaining.map(|n| n - 1);
                if remaining != Some(0) {
                    self.schedule(t.due + every, t.body, Some((every, remaining)));
                }
            }
        }
        Ok(())
    }

    /// The interpreter loop. Only the frequent instructions live here (numbers, variables,
    /// jumps, calls) so it stays small and fast; everything else goes through `cold_op`.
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
        macro_rules! save {
            () => {
                self.frames.last_mut().unwrap().ip = ip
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
                Op::Const(k) => {
                    let v = fast_clone(&f.consts[k as usize]);
                    self.stack.push(v);
                }
                Op::Nil => self.stack.push(V::Nil),
                Op::True => self.stack.push(V::Bool(true)),
                Op::False => self.stack.push(V::Bool(false)),
                Op::Pop => {
                    self.stack.pop();
                }
                Op::GetLocal(s) => {
                    let v = fast_clone(&self.stack[base + s as usize]);
                    self.stack.push(v);
                }
                Op::SetLocal(s) => {
                    let v = pop!();
                    self.stack[base + s as usize] = v;
                }
                Op::GetGlobal(g) => {
                    let v = fast_clone(&self.globals[g as usize]);
                    self.stack.push(v);
                }
                Op::SetGlobal(g) => self.globals[g as usize] = pop!(),
                Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Rem | Op::Lt | Op::Gt | Op::Le | Op::Ge => {
                    let n = self.stack.len();
                    if let (V::Num(x), V::Num(y)) = (&self.stack[n - 2], &self.stack[n - 1]) {
                        let (x, y) = (*x, *y);
                        let v = match op {
                            Op::Add => V::Num(x + y),
                            Op::Sub => V::Num(x - y),
                            Op::Mul => V::Num(x * y),
                            Op::Lt => V::Bool(x < y),
                            Op::Gt => V::Bool(x > y),
                            Op::Le => V::Bool(x <= y),
                            Op::Ge => V::Bool(x >= y),
                            _ if y == 0.0 => return Err(err(ln!(), "division by zero")),
                            Op::Div => V::Num(x / y),
                            _ => V::Num(x % y),
                        };
                        self.stack.truncate(n - 1);
                        self.stack[n - 2] = v;
                    } else {
                        let b = pop!();
                        let a = pop!();
                        let v = self.slow_binop(op, a, b, ln!())?;
                        self.stack.push(v);
                    }
                }
                Op::Eq | Op::Ne => {
                    let b = pop!();
                    let a = pop!();
                    self.stack.push(V::Bool((a == b) == matches!(op, Op::Eq)));
                }
                Op::Jump(t) => ip = t as usize,
                Op::JumpIfFalse(t) => match pop!() {
                    V::Bool(false) => ip = t as usize,
                    V::Bool(true) => {}
                    v => return Err(self.not_bool(&v, ln!())),
                },
                Op::JumpIfTrue(t) => match pop!() {
                    V::Bool(true) => ip = t as usize,
                    V::Bool(false) => {}
                    v => return Err(self.not_bool(&v, ln!())),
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
                Op::IfNilJump(t) => {
                    if matches!(self.stack.last(), Some(V::Nil)) {
                        ip = t as usize;
                    }
                }
                Op::CallFn(func, argc) => {
                    save!();
                    self.enter(func, None, argc as usize, false, false, ln!())?;
                    reload!();
                }
                Op::Call(argc) => {
                    save!();
                    let callee = self.stack[self.stack.len() - argc as usize - 1].clone();
                    if self.call_value(callee, argc as usize, true, false, ln!())? {
                        reload!();
                    }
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
                Op::ArithLC(k, s, c) | Op::ArithGC(k, s, c) | Op::ArithLL(k, s, c) => {
                    let (a, b) = match op {
                        Op::ArithLC(..) => (&self.stack[base + s as usize], &f.consts[c as usize]),
                        Op::ArithGC(..) => (&self.globals[s as usize], &f.consts[c as usize]),
                        _ => (&self.stack[base + s as usize], &self.stack[base + c as usize]),
                    };
                    let v = match (a, b) {
                        (V::Num(x), V::Num(y)) => match num_op(k, *x, *y) {
                            Some(v) => v,
                            None => return Err(err(ln!(), "division by zero")),
                        },
                        (a, b) => {
                            let (a, b) = (a.clone(), b.clone());
                            self.slow_binop(ARITH[k as usize], a, b, ln!())?
                        }
                    };
                    self.stack.push(v);
                }
                op => {
                    save!();
                    if self.cold_op(op, ln!())? {
                        reload!();
                    }
                }
            }
        }
    }

    #[cold]
    fn not_bool(&self, v: &V, line: u32) -> EloError {
        err(line, format!("expected a Bool, got {}", self.type_name(v))).hint("conditions must be true or false, e.g. x > 0")
    }

    /// Less frequent instructions. Returns true when it entered a new call frame.
    #[inline(never)]
    fn cold_op(&mut self, op: Op, line: u32) -> R<bool> {
        let p = self.p;
        macro_rules! pop {
            () => {
                self.stack.pop().unwrap()
            };
        }
        match op {
            Op::Dup => {
                let v = self.stack.last().unwrap().clone();
                self.stack.push(v);
            }
            Op::Dup2 => {
                let n = self.stack.len();
                let (a, b) = (self.stack[n - 2].clone(), self.stack[n - 1].clone());
                self.stack.push(a);
                self.stack.push(b);
            }
            Op::Copy => {
                let top = self.stack.last_mut().unwrap();
                if matches!(top, V::List(_) | V::Map(_) | V::Instance(_)) {
                    *top = top.copied();
                }
            }
            Op::Neg => match pop!() {
                V::Num(n) => self.stack.push(V::Num(-n)),
                v => return Err(err(line, format!("expected a Num, got {}", self.type_name(&v)))),
            },
            Op::Not => match pop!() {
                V::Bool(b) => self.stack.push(V::Bool(!b)),
                v => return Err(err(line, format!("expected a Bool, got {}", self.type_name(&v)))),
            },
            Op::CallBuiltin(b, argc) => {
                let args = self.stack.split_off(self.stack.len() - argc as usize);
                let v = self.builtin(BUILTINS[b as usize], args, line)?;
                self.stack.push(v);
            }
            Op::CallMember(n, argc) => {
                let name = p.names[n as usize].as_str();
                let at = self.stack.len() - argc as usize - 1;
                // Struct method: the receiver becomes `self`, the first parameter.
                let method = match &self.stack[at] {
                    V::Instance(i) => {
                        let def = i.borrow().def;
                        let info = &p.structs[def as usize];
                        match info.methods.get(name) {
                            Some(&m) => Some(Ok(m)),
                            // A field holding a function: call it.
                            None => info.index.get(name).map(|&k| Err(i.borrow().fields[k as usize].clone())),
                        }
                    }
                    _ => None,
                };
                match method {
                    Some(Ok(m)) => {
                        self.enter(m, None, argc as usize + 1, false, false, line)?;
                        return Ok(true);
                    }
                    Some(Err(fv)) => {
                        self.stack[at] = fv.clone();
                        return self.call_value(fv, argc as usize, true, false, line);
                    }
                    None => {
                        let args = self.stack.split_off(self.stack.len() - argc as usize);
                        let recv = pop!();
                        let v = self.method(recv, name, args, line)?;
                        self.stack.push(v);
                    }
                }
            }
            Op::GetMember(n) => {
                let o = pop!();
                let v = self.member(o, p.names[n as usize].as_str(), line)?;
                self.stack.push(v);
            }
            Op::SetField(n) => {
                let val = pop!();
                let o = pop!();
                let name = p.names[n as usize].as_str();
                match &o {
                    V::Instance(i) => {
                        let mut i = i.borrow_mut();
                        let info = &p.structs[i.def as usize];
                        match info.index.get(name) {
                            Some(&k) => i.fields[k as usize] = val,
                            None => return Err(err(line, format!("{} has no field '{name}'", info.name))),
                        }
                    }
                    o => return Err(err(line, format!("cannot set '{name}' on a {}", self.type_name(o)))),
                }
            }
            Op::New(sid, argc, init) => {
                let args = self.stack.split_off(self.stack.len() - argc as usize);
                let v = self.new_instance(sid, args, &p.inits[init as usize], line)?;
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
                            .ok_or_else(|| err(line, format!("index {} out of range (count is {})", self.show(&i), l.len())))?
                    }
                    (V::Text(s), V::Num(n)) => s
                        .chars()
                        .nth(*n as usize)
                        .map(|c| V::text(c.to_string()))
                        .ok_or_else(|| err(line, format!("index {} out of range", self.show(&i))))?,
                    // Missing keys give nil, like Swift dictionaries.
                    (V::Map(m), k) => m.borrow().iter().find(|(key, _)| key == k).map(|e| e.1.clone()).unwrap_or(V::Nil),
                    (o, _) => return Err(err(line, format!("cannot index into a {}", self.type_name(o)))),
                };
                self.stack.push(v);
            }
            Op::SetIndex => {
                let val = pop!();
                let i = pop!();
                let o = pop!();
                match (&o, i) {
                    (V::List(l), V::Num(n)) => {
                        let mut l = l.borrow_mut();
                        let len = l.len();
                        match l.get_mut(n as usize).filter(|_| n >= 0.0) {
                            Some(slot) => *slot = val,
                            None => return Err(err(line, format!("index {} out of range (count is {len})", self.show(&V::Num(n))))),
                        }
                    }
                    (V::Map(m), k) => {
                        let mut m = m.borrow_mut();
                        match m.iter_mut().find(|(key, _)| *key == k) {
                            Some(e) => e.1 = val,
                            None => m.push((k, val)),
                        }
                    }
                    (o, _) => return Err(err(line, format!("cannot index into a {}", self.type_name(o)))),
                }
            }
            Op::MakeList(n) => {
                let items = self.stack.split_off(self.stack.len() - n as usize);
                self.stack.push(V::list(items));
            }
            Op::MakeMap(n) => {
                let flat = self.stack.split_off(self.stack.len() - 2 * n as usize);
                let mut pairs: Vec<(V, V)> = Vec::with_capacity(n as usize);
                let mut it = flat.into_iter();
                while let (Some(k), Some(v)) = (it.next(), it.next()) {
                    match pairs.iter_mut().find(|(key, _)| *key == k) {
                        Some(e) => e.1 = v,
                        None => pairs.push((k, v)),
                    }
                }
                self.stack.push(V::Map(Rc::new(RefCell::new(pairs))));
            }
            Op::MakeRange(inc) => {
                let b = pop!();
                let a = pop!();
                match (a, b) {
                    (V::Num(a), V::Num(b)) => self.stack.push(V::Range(a, b, inc)),
                    (a, b) => return Err(err(line, format!("range bounds must be Num, got {} and {}", a.kind(), b.kind()))),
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
                self.stack.push(V::text(s));
            }
            Op::IterInit => {
                let v = pop!();
                let it = match v {
                    V::Range(..) => v,
                    // Loops walk a snapshot, so changing the list inside the loop is safe.
                    V::List(l) => V::list(l.borrow().clone()),
                    V::Text(s) => V::list(s.chars().map(|c| V::text(c.to_string())).collect()),
                    V::Map(m) => V::list(m.borrow().iter().map(|e| e.0.clone()).collect()),
                    v => {
                        return Err(err(line, format!("cannot loop over a {}", self.type_name(&v)))
                            .hint("loop over a list, a range like 0..<10, a text or a map"))
                    }
                };
                self.stack.push(it);
            }
            Op::Matches => {
                let pat = pop!();
                let v = pop!();
                let m = match (&pat, &v) {
                    (V::Range(a, b, inc), V::Num(x)) => *x >= *a && if *inc { *x <= *b } else { *x < *b },
                    _ => pat == v,
                };
                self.stack.push(V::Bool(m));
            }
            Op::NoMatch => {
                let v = pop!();
                return Err(err(line, format!("no case matches {}", self.show(&v))).hint("add a case for it, or an 'else'"));
            }
            Op::Schedule(every) => {
                let body = pop!();
                let times = if every { Some(pop!()) } else { None };
                let ms = match pop!() {
                    V::Num(n) => n,
                    v => return Err(err(line, format!("expected a Num, got {}", self.type_name(&v)))),
                };
                if every {
                    if ms <= 0.0 {
                        return Err(err(line, "'every' needs an interval greater than zero"));
                    }
                    let times = match times {
                        Some(V::Num(n)) => Some(n.max(0.0) as u64),
                        _ => None,
                    };
                    if times != Some(0) {
                        self.schedule(self.clock + ms, body, Some((ms, times)));
                    }
                } else {
                    self.schedule(self.clock + ms, body, None);
                }
            }
            Op::When => {
                let body = pop!();
                let cond = pop!();
                self.watchers.push(Watcher { cond, body, last: false });
                self.check_watchers()?;
            }
            Op::Watch => {
                if !self.watchers.is_empty() && !self.checking {
                    self.check_watchers()?;
                }
            }
            op => unreachable!("hot op in cold path: {op:?}"),
        }
        Ok(false)
    }

    fn member(&mut self, o: V, name: &str, line: u32) -> R<V> {
        let p = self.p;
        Ok(match (&o, name) {
            (V::Instance(i), _) => {
                let inst = i.borrow();
                let info = &p.structs[inst.def as usize];
                if let Some(&k) = info.index.get(name) {
                    inst.fields[k as usize].clone()
                } else if let Some(&m) = info.methods.get(name) {
                    drop(inst);
                    V::Bound(Rc::new((o.clone(), m)))
                } else {
                    return Err(err(line, format!("{} has no member '{name}'", info.name)));
                }
            }
            (V::Enum(e), _) => {
                let info = &p.enums[*e as usize];
                if !info.cases.iter().any(|c| c == name) {
                    return Err(err(line, format!("{} has no case '{name}'", info.name)).hint(format!("cases: {}", info.cases.join(", "))));
                }
                V::Case(name.into())
            }
            (V::List(l), "count") => V::Num(l.borrow().len() as f64),
            (V::List(l), "isEmpty") => V::Bool(l.borrow().is_empty()),
            (V::List(l), "first") => l.borrow().first().cloned().unwrap_or(V::Nil),
            (V::List(l), "last") => l.borrow().last().cloned().unwrap_or(V::Nil),
            (V::Text(s), "count") => V::Num(s.chars().count() as f64),
            (V::Text(s), "isEmpty") => V::Bool(s.is_empty()),
            (V::Map(m), "count") => V::Num(m.borrow().len() as f64),
            (V::Map(m), "isEmpty") => V::Bool(m.borrow().is_empty()),
            (V::Map(m), "keys") => V::list(m.borrow().iter().map(|e| e.0.clone()).collect()),
            (V::Map(m), "values") => V::list(m.borrow().iter().map(|e| e.1.clone()).collect()),
            (V::Range(a, b, inc), "count") => V::Num((b - a + if *inc { 1.0 } else { 0.0 }).max(0.0)),
            (o, name) => return Err(err(line, format!("a {} has no member '{name}'", self.type_name(o)))),
        })
    }

    fn slow_binop(&self, op: Op, a: V, b: V, line: u32) -> R<V> {
        let bad = |verb: &str| err(line, format!("cannot {verb} {} and {}", self.type_name(&a), self.type_name(&b)));
        Ok(match op {
            Op::Add => match (&a, &b) {
                (V::List(x), V::List(y)) => {
                    let mut v = x.borrow().clone();
                    v.extend(y.borrow().iter().cloned());
                    V::list(v)
                }
                (V::Text(_), _) | (_, V::Text(_)) => V::text(format!("{}{}", self.show(&a), self.show(&b))),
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
                        o => return Err(err(line, format!("filter needs a Bool, got {}", o.kind()))),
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
                        o => return Err(err(line, format!("sum needs numbers, found {}", o.kind()))),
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
                        _ => Ordering::Equal,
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
                Ok(V::text(parts.join(&sep)))
            }
            (V::Text(s), "uppercased") => Ok(V::text(s.to_uppercase())),
            (V::Text(s), "lowercased") => Ok(V::text(s.to_lowercase())),
            (V::Text(s), "trimmed") => Ok(V::text(s.trim())),
            (V::Text(s), "contains") => Ok(V::Bool(s.contains(&*text_arg(0)?))),
            (V::Text(s), "hasPrefix") => Ok(V::Bool(s.starts_with(&*text_arg(0)?))),
            (V::Text(s), "hasSuffix") => Ok(V::Bool(s.ends_with(&*text_arg(0)?))),
            (V::Text(s), "replacing") => Ok(V::text(s.replace(&*text_arg(0)?, &text_arg(1)?))),
            (V::Text(s), "split") => {
                let sep = text_arg(0)?;
                Ok(V::list(s.split(&*sep).map(V::text).collect()))
            }
            (V::Text(s), "reversed") => Ok(V::text(s.chars().rev().collect::<String>())),
            (V::Map(m), "removeValue") => {
                let k = arg(0);
                let mut m = m.borrow_mut();
                Ok(match m.iter().position(|(key, _)| *key == k) {
                    Some(p) => m.remove(p).1,
                    None => V::Nil,
                })
            }
            (V::Map(m), "contains") => Ok(V::Bool(m.borrow().iter().any(|(k, _)| *k == arg(0)))),
            _ => Err(err(line, format!("a {} has no method '{name}'", self.type_name(&recv)))),
        }
    }

    fn builtin(&self, name: &str, args: Vec<V>, line: u32) -> R<V> {
        let num = |i: usize| match args.get(i) {
            Some(V::Num(n)) => Ok(*n),
            _ => Err(err(line, format!("'{name}' takes a Num"))),
        };
        Ok(match name {
            "print" => {
                let s: Vec<String> = args.iter().map(|a| self.show(a)).collect();
                println!("{}", s.join(" "));
                V::Nil
            }
            "text" => V::text(args.first().map(|v| self.show(v)).unwrap_or_default()),
            "num" => match args.first() {
                Some(V::Text(s)) => s.trim().parse::<f64>().map(V::Num).unwrap_or(V::Nil),
                Some(V::Num(n)) => V::Num(*n),
                _ => V::Nil,
            },
            "type" => V::text(args.first().map(|v| self.type_name(v)).unwrap_or_else(|| "Nil".into())),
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
}
