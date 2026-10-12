use std::cell::RefCell;
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap};
use std::fmt;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::ast::*;
use crate::error::EloError;

type R<T> = Result<T, EloError>;

const BUILTINS: [&str; 13] = ["print", "text", "num", "round", "floor", "ceil", "abs", "sqrt", "min", "max", "type", "range", "clock"];

/// Program start, for clock().
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
const MAX_DEPTH: usize = 2000;

pub type List = Rc<RefCell<Vec<Value>>>;
pub type Map = Rc<RefCell<Vec<(Value, Value)>>>;

/// A callable: user function, method bound to an instance, or closure with captures.
#[derive(Debug)]
pub struct Func {
    def: Rc<FnDef>,
    captured: Option<Scope>,
    this: Option<Value>,
}

#[derive(Debug, Clone)]
pub struct Instance {
    def: Rc<StructDef>,
    fields: Vec<Value>,
}

#[derive(Clone, Debug)]
pub enum Value {
    Num(f64),
    Text(Rc<str>),
    Bool(bool),
    Nil,
    List(List),
    Map(Map),
    Range(f64, f64, bool),
    Fn(Rc<Func>),
    Builtin(&'static str),
    /// Built-in method bound to its receiver: `list.map`, `text.split`.
    Method(Box<Value>, &'static str),
    StructType(Rc<StructDef>),
    Instance(Rc<RefCell<Instance>>),
    EnumType(Rc<EnumDef>),
    Case(Rc<str>),
    /// `$name`: a two-way binding to a variable.
    Binding(Rc<str>),
}

/// A view evaluated for display: what the host (ELO UI) draws.
#[derive(Debug, Clone)]
pub struct UiTree {
    pub kind: String,
    /// Positional arguments: `Text("Hi")` → ["Hi"].
    pub args: Vec<Value>,
    /// Labeled arguments: `spacing: 8`, `value: $temp`.
    pub named: Vec<(String, Value)>,
    pub children: Vec<UiTree>,
    /// Button action, callable with `Interp::call_action`.
    pub action: Option<Value>,
}

impl UiTree {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.named.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }
}

impl Value {
    fn text(s: impl Into<Rc<str>>) -> Value {
        Value::Text(s.into())
    }

    fn type_name(&self) -> String {
        match self {
            Value::Num(_) => "Num".into(),
            Value::Text(_) => "Text".into(),
            Value::Bool(_) => "Bool".into(),
            Value::Nil => "Nil".into(),
            Value::List(_) => "List".into(),
            Value::Map(_) => "Map".into(),
            Value::Range(..) => "Range".into(),
            Value::Fn(_) | Value::Builtin(_) | Value::Method(..) => "Fn".into(),
            Value::StructType(d) => format!("type {}", d.name),
            Value::Instance(i) => i.borrow().def.name.clone(),
            Value::EnumType(d) => format!("enum {}", d.name),
            Value::Case(_) => "Case".into(),
            Value::Binding(_) => "Binding".into(),
        }
    }

    /// Value semantics (like Swift structs and arrays): storing a value copies it.
    fn copied(&self) -> Value {
        match self {
            Value::List(l) => Value::List(Rc::new(RefCell::new(l.borrow().clone()))),
            Value::Map(m) => Value::Map(Rc::new(RefCell::new(m.borrow().clone()))),
            Value::Instance(i) => Value::Instance(Rc::new(RefCell::new(i.borrow().clone()))),
            v => v.clone(),
        }
    }

    fn quoted(&self) -> String {
        match self {
            Value::Text(s) => format!("\"{s}\""),
            v => v.to_string(),
        }
    }
}

impl PartialEq for Value {
    fn eq(&self, o: &Value) -> bool {
        match (self, o) {
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Text(a), Value::Text(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Nil, Value::Nil) => true,
            (Value::List(a), Value::List(b)) => *a.borrow() == *b.borrow(),
            (Value::Map(a), Value::Map(b)) => *a.borrow() == *b.borrow(),
            (Value::Range(a, b, c), Value::Range(x, y, z)) => a == x && b == y && c == z,
            (Value::Fn(a), Value::Fn(b)) => Rc::ptr_eq(a, b),
            (Value::Builtin(a), Value::Builtin(b)) => a == b,
            (Value::Instance(a), Value::Instance(b)) => {
                let (a, b) = (a.borrow(), b.borrow());
                Rc::ptr_eq(&a.def, &b.def) && a.fields == b.fields
            }
            (Value::Case(a), Value::Case(b)) => a == b,
            _ => false,
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => write!(f, "{}", *n as i64),
            Value::Num(n) => write!(f, "{n}"),
            Value::Text(s) => write!(f, "{s}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Nil => write!(f, "nil"),
            Value::List(l) => {
                let items: Vec<String> = l.borrow().iter().map(|v| v.quoted()).collect();
                write!(f, "[{}]", items.join(", "))
            }
            Value::Map(m) => {
                let m = m.borrow();
                if m.is_empty() {
                    return write!(f, "[:]");
                }
                let items: Vec<String> = m.iter().map(|(k, v)| format!("{}: {}", k.quoted(), v.quoted())).collect();
                write!(f, "[{}]", items.join(", "))
            }
            Value::Range(a, b, inc) => write!(f, "{}{}{}", Value::Num(*a), if *inc { "..." } else { "..<" }, Value::Num(*b)),
            Value::Fn(func) => write!(f, "<fn {}>", func.def.name),
            Value::Builtin(n) => write!(f, "<fn {n}>"),
            Value::Method(_, n) => write!(f, "<method {n}>"),
            Value::StructType(d) => write!(f, "<type {}>", d.name),
            Value::Instance(i) => {
                let i = i.borrow();
                let fields: Vec<String> = i.def.fields.iter().zip(&i.fields).map(|(d, v)| format!("{}: {}", d.name, v.quoted())).collect();
                write!(f, "{}({})", i.def.name, fields.join(", "))
            }
            Value::EnumType(d) => write!(f, "<enum {}>", d.name),
            Value::Case(c) => write!(f, ".{c}"),
            Value::Binding(n) => write!(f, "${n}"),
        }
    }
}

#[derive(Clone, Debug)]
struct Slot {
    val: Value,
    mutable: bool,
}

/// FNV-1a: much faster than the default hasher for the short names used as variables.
#[derive(Default)]
pub struct Fnv(u64);

impl std::hash::Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 { 0xcbf2_9ce4_8422_2325 } else { self.0 };
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        self.0 = h;
    }
}

type Scope = HashMap<String, Slot, std::hash::BuildHasherDefault<Fnv>>;

struct Timer {
    due: f64,
    seq: u64,
    body: Block,
    scope: Scope,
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
    cond: Rc<Expr>,
    body: Block,
    last: bool,
}

enum Flow {
    Normal,
    Return(Value),
    Break,
    Continue,
}

pub struct Interp {
    globals: Scope,
    frames: Vec<Scope>,
    timers: BinaryHeap<Reverse<Timer>>,
    seq: u64,
    /// Program clock in ms since start (virtual in --fast mode).
    clock: f64,
    fast: bool,
    start: Instant,
    watchers: Vec<Watcher>,
    checking: bool,
    views: HashMap<String, Rc<ViewDef>>,
}

impl Interp {
    pub fn new(fast: bool) -> Self {
        Interp {
            globals: Scope::default(),
            frames: Vec::new(),
            timers: BinaryHeap::new(),
            seq: 0,
            clock: 0.0,
            fast,
            start: Instant::now(),
            watchers: Vec::new(),
            checking: false,
            views: HashMap::new(),
        }
    }

    // ── Host API (used by ELO UI to run views) ──────────────────────────────────────

    /// Runs the top-level statements (declaring views and their state), without timers.
    pub fn load(&mut self, prog: &[Stmt]) -> R<()> {
        self.exec_block(prog).map(|_| ())
    }

    /// Names of the views the program declared, in no particular order.
    pub fn view_names(&self) -> Vec<String> {
        self.views.keys().cloned().collect()
    }

    /// Evaluates a view body with the current state.
    pub fn render(&mut self, view: &str) -> R<Vec<UiTree>> {
        let def = self.views.get(view).cloned().ok_or_else(|| EloError::new(0, format!("no view named '{view}'")))?;
        self.ui_nodes(&def.body)
    }

    pub fn get_var(&self, name: &str) -> Option<Value> {
        self.lookup(name).map(|s| s.val.clone())
    }

    /// Sets a state variable (from a binding) and runs any `when` it triggers.
    pub fn set_var(&mut self, name: &str, val: Value) -> R<()> {
        match self.globals.get_mut(name) {
            Some(s) => s.val = val,
            None => return Err(EloError::new(0, format!("'{name}' is not defined"))),
        }
        self.check_watchers()
    }

    pub fn call_action(&mut self, action: &Value) -> R<()> {
        self.call(action.clone(), Vec::new(), 0)?;
        self.check_watchers()
    }

    fn ui_nodes(&mut self, nodes: &[UiNode]) -> R<Vec<UiTree>> {
        let mut out = Vec::new();
        for n in nodes {
            match n {
                UiNode::Comp { kind, args, children, action, .. } => {
                    let mut t = UiTree { kind: kind.clone(), args: Vec::new(), named: Vec::new(), children: Vec::new(), action: None };
                    for a in args {
                        let v = self.eval(&a.value)?;
                        match &a.label {
                            Some(l) => t.named.push((l.clone(), v)),
                            None => t.args.push(v),
                        }
                    }
                    t.children = self.ui_nodes(children)?;
                    if let Some(body) = action {
                        let def = Rc::new(FnDef { name: "action".into(), params: Vec::new(), param_types: Vec::new(), ret: None, body: (**body).clone(), line: 0 });
                        t.action = Some(Value::Fn(Rc::new(Func { def, captured: self.frames.last().cloned(), this: None })));
                    }
                    out.push(t);
                }
                UiNode::If { cond, then, els, line } => {
                    if self.bool(cond, *line)? {
                        out.extend(self.ui_nodes(then)?);
                    } else if let Some(e) = els {
                        out.extend(self.ui_nodes(e)?);
                    }
                }
                UiNode::For { var, iter, body, line } => {
                    let items: Vec<Value> = match self.eval(iter)? {
                        Value::List(l) => l.borrow().clone(),
                        Value::Range(a, b, inc) => {
                            let end = if inc { b + 1.0 } else { b };
                            let mut v = Vec::new();
                            let mut x = a;
                            while x < end {
                                v.push(Value::Num(x));
                                x += 1.0;
                            }
                            v
                        }
                        v => return Err(EloError::new(*line, format!("cannot loop over a {}", v.type_name()))),
                    };
                    for item in items {
                        self.declare(var, item, false);
                        out.extend(self.ui_nodes(body)?);
                    }
                }
            }
        }
        Ok(out)
    }

    pub fn run(&mut self, prog: &[Stmt]) -> R<()> {
        START.get_or_init(Instant::now);
        self.exec_block(prog)?;
        self.event_loop()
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
            self.frames.push(t.scope);
            let r = self.exec_block(&t.body);
            let scope = self.frames.pop().unwrap();
            r?;
            if let Some((every, remaining)) = t.repeat {
                let remaining = remaining.map(|n| n - 1);
                if remaining != Some(0) {
                    self.schedule(t.due + every, t.body, scope, Some((every, remaining)));
                }
            }
        }
        Ok(())
    }

    fn schedule(&mut self, due: f64, body: Block, scope: Scope, repeat: Option<(f64, Option<u64>)>) {
        self.seq += 1;
        self.timers.push(Reverse(Timer { due, seq: self.seq, body, scope, repeat }));
    }

    fn scope_mut(&mut self) -> &mut Scope {
        match self.frames.last_mut() {
            Some(f) => f,
            None => &mut self.globals,
        }
    }

    fn lookup(&self, name: &str) -> Option<&Slot> {
        self.frames.last().and_then(|f| f.get(name)).or_else(|| self.globals.get(name))
    }

    fn slot_mut(&mut self, name: &str) -> Option<&mut Slot> {
        let in_frame = self.frames.last().is_some_and(|f| f.contains_key(name));
        if in_frame {
            self.frames.last_mut().unwrap().get_mut(name)
        } else {
            self.globals.get_mut(name)
        }
    }

    fn undefined(&self, name: &str, line: usize) -> EloError {
        let mut names: Vec<&str> = self.globals.keys().map(|s| s.as_str()).collect();
        if let Some(f) = self.frames.last() {
            names.extend(f.keys().map(|s| s.as_str()));
        }
        names.extend(BUILTINS);
        let e = EloError::new(line, format!("'{name}' is not defined"));
        match names.into_iter().filter(|n| distance(n, name) <= 2).min_by_key(|n| distance(n, name)) {
            Some(s) => e.hint(format!("did you mean '{s}'?")),
            None => e.hint(format!("declare it first: let {name} = ...")),
        }
    }

    fn exec_block(&mut self, stmts: &[Stmt]) -> R<Flow> {
        for s in stmts {
            match self.exec(s)? {
                Flow::Normal => {}
                f => return Ok(f),
            }
        }
        Ok(Flow::Normal)
    }

    fn declare(&mut self, name: &str, val: Value, mutable: bool) {
        // Reuse the slot when it exists (loop variables): no allocation per iteration.
        let scope = self.scope_mut();
        match scope.get_mut(name) {
            Some(s) => *s = Slot { val, mutable },
            None => {
                scope.insert(name.to_string(), Slot { val, mutable });
            }
        }
    }

    fn exec(&mut self, s: &Stmt) -> R<Flow> {
        match s {
            Stmt::Let { name, mutable, value, .. } => {
                let val = self.eval(value)?.copied();
                self.declare(name, val, *mutable);
                self.check_watchers()?;
            }
            Stmt::Assign { target, op, value, line } => {
                let mut val = self.eval(value)?.copied();
                if let Some(op) = op {
                    let cur = self.read_target(target, *line)?;
                    val = binop(*op, cur, val, *line)?;
                }
                self.write_target(target, val, *line)?;
                self.check_watchers()?;
            }
            Stmt::Expr(e) => {
                self.eval(e)?;
            }
            Stmt::If { cond, then, els, line } => {
                if self.bool(cond, *line)? {
                    return self.exec_block(then);
                } else if let Some(e) = els {
                    return self.exec_block(e);
                }
            }
            Stmt::While { cond, body, line } => {
                while self.bool(cond, *line)? {
                    match self.exec_block(body)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                }
            }
            Stmt::For { var, iter, body, line } => {
                let items: Vec<Value> = match self.eval(iter)? {
                    Value::List(l) => l.borrow().clone(),
                    Value::Range(a, b, inc) => {
                        // Ranges are walked lazily, without building a list.
                        let end = if inc { b + 1.0 } else { b };
                        let mut x = a;
                        while x < end {
                            self.declare(var, Value::Num(x), false);
                            match self.exec_block(body)? {
                                Flow::Break => break,
                                Flow::Return(v) => return Ok(Flow::Return(v)),
                                _ => {}
                            }
                            x += 1.0;
                        }
                        return Ok(Flow::Normal);
                    }
                    Value::Text(s) => s.chars().map(|c| Value::text(c.to_string())).collect(),
                    Value::Map(m) => m.borrow().iter().map(|(k, _)| k.clone()).collect(),
                    v => return Err(EloError::new(*line, format!("cannot loop over a {}", v.type_name()))
                        .hint("loop over a list, a range like 0..<10, a text or a map")),
                };
                for item in items {
                    self.declare(var, item, false);
                    match self.exec_block(body)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                }
            }
            Stmt::Match { value, arms, els, line } => {
                let v = self.eval(value)?;
                for (pats, body) in arms {
                    for p in pats {
                        if self.matches(&v, p)? {
                            return self.exec_block(body);
                        }
                    }
                }
                match els {
                    Some(b) => return self.exec_block(b),
                    None => {
                        return Err(EloError::new(*line, format!("no case matches {v}"))
                            .hint("add a case for it, or an 'else'"))
                    }
                }
            }
            Stmt::Fn(def) => {
                let f = Value::Fn(Rc::new(Func { def: def.clone(), captured: None, this: None }));
                self.declare(&def.name, f, false);
            }
            Stmt::Struct(def) => self.declare(&def.name, Value::StructType(def.clone()), false),
            Stmt::Enum(def) => self.declare(&def.name, Value::EnumType(def.clone()), false),
            Stmt::View(def) => {
                for (name, value, _) in &def.states {
                    let v = self.eval(value)?.copied();
                    self.declare(name, v, true);
                }
                self.views.insert(def.name.clone(), def.clone());
            }
            Stmt::Return(e, _) => {
                let v = match e {
                    Some(e) => self.eval(e)?,
                    None => Value::Nil,
                };
                return Ok(Flow::Return(v));
            }
            Stmt::Break => return Ok(Flow::Break),
            Stmt::Continue => return Ok(Flow::Continue),
            Stmt::After { amount, unit_ms, body, line } => {
                let ms = self.num(amount, *line)? * unit_ms;
                let scope = self.frames.last().cloned().unwrap_or_default();
                self.schedule(self.clock + ms, body.clone(), scope, None);
            }
            Stmt::Every { amount, unit_ms, times, body, line } => {
                let ms = self.num(amount, *line)? * unit_ms;
                if ms <= 0.0 {
                    return Err(EloError::new(*line, "'every' needs an interval greater than zero"));
                }
                let times = match times {
                    Some(t) => Some(self.num(t, *line)?.max(0.0) as u64),
                    None => None,
                };
                if times != Some(0) {
                    let scope = self.frames.last().cloned().unwrap_or_default();
                    self.schedule(self.clock + ms, body.clone(), scope, Some((ms, times)));
                }
            }
            Stmt::When { cond, body, .. } => {
                self.watchers.push(Watcher { cond: cond.clone(), body: body.clone(), last: false });
                self.check_watchers()?;
            }
        }
        Ok(Flow::Normal)
    }

    fn matches(&mut self, v: &Value, pat: &Expr) -> R<bool> {
        if let Expr::Case(name, _) = pat {
            return Ok(matches!(v, Value::Case(c) if **c == **name));
        }
        Ok(match (self.eval(pat)?, v) {
            (Value::Range(a, b, inc), Value::Num(x)) => *x >= a && if inc { *x <= b } else { *x < b },
            (p, v) => p == *v,
        })
    }

    fn read_target(&mut self, t: &Target, line: usize) -> R<Value> {
        match t {
            Target::Var(n) => self.lookup(n).map(|s| s.val.clone()).ok_or_else(|| self.undefined(n, line)),
            Target::Field(obj, name) => {
                let o = self.eval(obj)?;
                self.member(o, name, line)
            }
            Target::Index(obj, i) => {
                let (o, i) = (self.eval(obj)?, self.eval(i)?);
                index(&o, &i, line)
            }
        }
    }

    fn write_target(&mut self, t: &Target, val: Value, line: usize) -> R<()> {
        // `let` bindings are fully immutable, including their fields and items.
        let root = match t {
            Target::Var(_) => None,
            Target::Field(obj, _) | Target::Index(obj, _) => root_var(obj),
        };
        if let Some(r) = root {
            if self.lookup(&r).is_some_and(|s| !s.mutable) && r != "self" {
                return Err(EloError::new(line, format!("'{r}' is a constant"))
                    .hint(format!("declare it with 'var {r}' to change it")));
            }
        }
        match t {
            Target::Var(name) => match self.slot_mut(name) {
                Some(s) if s.mutable => s.val = val,
                Some(_) => {
                    return Err(EloError::new(line, format!("'{name}' is a constant"))
                        .hint(format!("declare it with 'var {name}' to change it")))
                }
                None => return Err(self.undefined(name, line)),
            },
            Target::Field(obj, name) => match self.eval(obj)? {
                Value::Instance(i) => {
                    let mut i = i.borrow_mut();
                    let Some(k) = i.def.fields.iter().position(|f| f.name == *name) else {
                        return Err(EloError::new(line, format!("{} has no field '{name}'", i.def.name)));
                    };
                    if !i.def.fields[k].mutable {
                        return Err(EloError::new(line, format!("'{name}' is a 'let' field of {}", i.def.name))
                            .hint("declare the field with 'var' to change it"));
                    }
                    i.fields[k] = val;
                }
                v => return Err(EloError::new(line, format!("cannot set '{name}' on a {}", v.type_name()))),
            },
            Target::Index(obj, i) => {
                let (o, i) = (self.eval(obj)?, self.eval(i)?);
                match (o, i) {
                    (Value::List(l), Value::Num(n)) => {
                        let mut l = l.borrow_mut();
                        let len = l.len();
                        let slot = l.get_mut(n as usize).filter(|_| n >= 0.0).ok_or_else(|| {
                            EloError::new(line, format!("index {n} out of range (count is {len})"))
                        })?;
                        *slot = val;
                    }
                    (Value::Map(m), k) => {
                        let mut m = m.borrow_mut();
                        match m.iter_mut().find(|(key, _)| *key == k) {
                            Some(e) => e.1 = val,
                            None => m.push((k, val)),
                        }
                    }
                    (o, _) => return Err(EloError::new(line, format!("cannot index into a {}", o.type_name()))),
                }
            }
        }
        Ok(())
    }

    /// Runs each `when` block whose condition just changed from false to true.
    fn check_watchers(&mut self) -> R<()> {
        if self.checking || self.watchers.is_empty() {
            return Ok(());
        }
        self.checking = true;
        let r = (|| {
            for i in 0..self.watchers.len() {
                let cond = self.watchers[i].cond.clone();
                let now = match self.eval(&cond) {
                    Ok(Value::Bool(b)) => b,
                    Ok(v) => return Err(EloError::new(0, format!("'when' needs a Bool, got {}", v.type_name()))),
                    // Variables in the condition may not exist yet.
                    Err(_) => false,
                };
                let fire = now && !self.watchers[i].last;
                self.watchers[i].last = now;
                if fire {
                    let body = self.watchers[i].body.clone();
                    self.frames.push(Scope::default());
                    let r = self.exec_block(&body);
                    self.frames.pop();
                    r?;
                }
            }
            Ok(())
        })();
        self.checking = false;
        r
    }

    fn num(&mut self, e: &Expr, line: usize) -> R<f64> {
        match self.eval(e)? {
            Value::Num(n) => Ok(n),
            v => Err(EloError::new(line, format!("expected a Num, got {}", v.type_name()))),
        }
    }

    fn bool(&mut self, e: &Expr, line: usize) -> R<bool> {
        match self.eval(e)? {
            Value::Bool(b) => Ok(b),
            v => Err(EloError::new(line, format!("expected a Bool, got {}", v.type_name()))
                .hint("conditions must be true or false, e.g. x > 0")),
        }
    }

    fn eval(&mut self, e: &Expr) -> R<Value> {
        Ok(match e {
            Expr::Num(n) => Value::Num(*n),
            Expr::Bool(b) => Value::Bool(*b),
            Expr::Nil => Value::Nil,
            Expr::Str(parts) => {
                let mut s = String::new();
                for p in parts {
                    match p {
                        StrPart::Lit(t) => s.push_str(t),
                        StrPart::Expr(e) => s.push_str(&self.eval(e)?.to_string()),
                    }
                }
                Value::text(s)
            }
            Expr::Var(name, line) => match self.lookup(name) {
                Some(s) => s.val.clone(),
                None => match BUILTINS.iter().find(|b| **b == name) {
                    Some(b) => Value::Builtin(b),
                    None if name.starts_with('$') => Value::Nil,
                    None => return Err(self.undefined(name, *line)),
                },
            },
            Expr::List(items, _) => {
                let mut v = Vec::with_capacity(items.len());
                for i in items {
                    v.push(self.eval(i)?.copied());
                }
                Value::List(Rc::new(RefCell::new(v)))
            }
            Expr::Map(pairs, _) => {
                let mut v: Vec<(Value, Value)> = Vec::with_capacity(pairs.len());
                for (k, val) in pairs {
                    let (k, val) = (self.eval(k)?, self.eval(val)?.copied());
                    match v.iter_mut().find(|(key, _)| *key == k) {
                        Some(e) => e.1 = val,
                        None => v.push((k, val)),
                    }
                }
                Value::Map(Rc::new(RefCell::new(v)))
            }
            Expr::Range(a, b, inc, line) => Value::Range(self.num(a, *line)?, self.num(b, *line)?, *inc),
            Expr::Case(name, _) => Value::Case(name.as_str().into()),
            Expr::Binding(name, line) => {
                if self.lookup(name).is_none() {
                    return Err(self.undefined(name, *line));
                }
                Value::Binding(name.as_str().into())
            }
            Expr::Closure(def) => {
                let captured = self.frames.last().cloned();
                Value::Fn(Rc::new(Func { def: def.clone(), captured, this: None }))
            }
            Expr::Un(op, x, line) => match op {
                UnOp::Neg => Value::Num(-self.num(x, *line)?),
                UnOp::Not => Value::Bool(!self.bool(x, *line)?),
            },
            Expr::Bin(l, BinOp::And, r, line) => Value::Bool(self.bool(l, *line)? && self.bool(r, *line)?),
            Expr::Bin(l, BinOp::Or, r, line) => Value::Bool(self.bool(l, *line)? || self.bool(r, *line)?),
            Expr::Bin(l, BinOp::Coalesce, r, _) => match self.eval(l)? {
                Value::Nil => self.eval(r)?,
                v => v,
            },
            Expr::Bin(l, op, r, line) => {
                let a = self.eval(l)?;
                let b = self.eval(r)?;
                binop(*op, a, b, *line)?
            }
            Expr::Field(obj, name, optional, line) => {
                let o = self.eval(obj)?;
                if *optional && matches!(o, Value::Nil) {
                    return Ok(Value::Nil);
                }
                self.member(o, name, *line)?
            }
            Expr::Index(obj, i, line) => {
                let (o, i) = (self.eval(obj)?, self.eval(i)?);
                index(&o, &i, *line)?
            }
            Expr::Call(f, args, line) => {
                // Mutating methods are not allowed on `let` values: `let l = []; l.append(1)`.
                if let Expr::Field(obj, name, _, _) = &**f {
                    if matches!(name.as_str(), "append" | "insert" | "remove" | "removeValue") {
                        if let Some(r) = root_var(obj) {
                            if self.lookup(&r).is_some_and(|s| !s.mutable) && r != "self" {
                                return Err(EloError::new(*line, format!("'{r}' is a constant, '{name}' would change it"))
                                    .hint(format!("declare it with 'var {r}'")));
                            }
                        }
                    }
                }
                let fv = self.eval(f)?;
                let mut argv = Vec::with_capacity(args.len());
                for a in args {
                    argv.push((a.label.clone(), self.eval(&a.value)?.copied()));
                }
                self.call(fv, argv, *line)?
            }
        })
    }

    /// `value.name`: struct fields and methods, enum cases, built-in properties and methods.
    fn member(&mut self, o: Value, name: &str, line: usize) -> R<Value> {
        match &o {
            Value::Instance(i) => {
                let inst = i.borrow();
                if let Some(k) = inst.def.fields.iter().position(|f| f.name == name) {
                    return Ok(inst.fields[k].clone());
                }
                if let Some(m) = inst.def.methods.iter().find(|m| m.name == name) {
                    return Ok(Value::Fn(Rc::new(Func { def: m.clone(), captured: None, this: Some(o.clone()) })));
                }
                return Err(EloError::new(line, format!("{} has no member '{name}'", inst.def.name)));
            }
            Value::EnumType(d) => {
                return if d.cases.iter().any(|c| c == name) {
                    Ok(Value::Case(name.into()))
                } else {
                    Err(EloError::new(line, format!("{} has no case '{name}'", d.name))
                        .hint(format!("cases: {}", d.cases.join(", "))))
                };
            }
            _ => {}
        }
        // Built-in properties are computed right away; methods are bound for a later call.
        let prop = match (&o, name) {
            (Value::List(l), "count") => Some(Value::Num(l.borrow().len() as f64)),
            (Value::List(l), "isEmpty") => Some(Value::Bool(l.borrow().is_empty())),
            (Value::List(l), "first") => Some(l.borrow().first().cloned().unwrap_or(Value::Nil)),
            (Value::List(l), "last") => Some(l.borrow().last().cloned().unwrap_or(Value::Nil)),
            (Value::Text(s), "count") => Some(Value::Num(s.chars().count() as f64)),
            (Value::Text(s), "isEmpty") => Some(Value::Bool(s.is_empty())),
            (Value::Map(m), "count") => Some(Value::Num(m.borrow().len() as f64)),
            (Value::Map(m), "isEmpty") => Some(Value::Bool(m.borrow().is_empty())),
            (Value::Map(m), "keys") => Some(Value::List(Rc::new(RefCell::new(m.borrow().iter().map(|e| e.0.clone()).collect())))),
            (Value::Map(m), "values") => Some(Value::List(Rc::new(RefCell::new(m.borrow().iter().map(|e| e.1.clone()).collect())))),
            (Value::Range(a, b, inc), "count") => Some(Value::Num((b - a + if *inc { 1.0 } else { 0.0 }).max(0.0))),
            _ => None,
        };
        if let Some(p) = prop {
            return Ok(p);
        }
        const METHODS: [&str; 20] = [
            "append", "map", "filter", "reduce", "sorted", "contains", "joined", "reversed", "remove", "insert",
            "uppercased", "lowercased", "split", "trimmed", "hasPrefix", "hasSuffix", "replacing", "sum", "removeValue", "forEach",
        ];
        match METHODS.iter().find(|m| **m == name) {
            Some(m) if !matches!(o, Value::Num(_) | Value::Bool(_) | Value::Nil) => Ok(Value::Method(Box::new(o), m)),
            _ => Err(EloError::new(line, format!("a {} has no member '{name}'", o.type_name()))),
        }
    }

    fn call(&mut self, f: Value, args: Vec<(Option<String>, Value)>, line: usize) -> R<Value> {
        match f {
            Value::Builtin(name) => builtin(name, args.into_iter().map(|a| a.1).collect(), line),
            Value::Method(recv, name) => self.call_method(*recv, name, args.into_iter().map(|a| a.1).collect(), line),
            Value::StructType(def) => {
                // Memberwise init: Point(x: 1, y: 2), positional or labeled, defaults allowed.
                let mut fields: Vec<Option<Value>> = vec![None; def.fields.len()];
                for (k, (label, v)) in args.into_iter().enumerate() {
                    let pos = match label {
                        Some(l) => def.fields.iter().position(|f| f.name == l).ok_or_else(|| {
                            EloError::new(line, format!("{} has no field '{l}'", def.name))
                        })?,
                        None => k,
                    };
                    if pos >= fields.len() {
                        return Err(EloError::new(line, format!("too many arguments for {}", def.name)));
                    }
                    fields[pos] = Some(v);
                }
                let mut out = Vec::with_capacity(fields.len());
                for (f, v) in def.fields.iter().zip(fields) {
                    out.push(match (v, &f.default) {
                        (Some(v), _) => v,
                        (None, Some(d)) => self.eval(d)?,
                        (None, None) => {
                            return Err(EloError::new(line, format!("missing argument '{}' for {}", f.name, def.name)))
                        }
                    });
                }
                Ok(Value::Instance(Rc::new(RefCell::new(Instance { def, fields: out }))))
            }
            Value::Fn(func) => {
                let def = &func.def;
                let closure = def.name == "closure";
                if !closure && args.len() != def.params.len() {
                    return Err(EloError::new(
                        line,
                        format!("'{}' takes {} argument(s), got {}", def.name, def.params.len(), args.len()),
                    ));
                }
                if self.frames.len() >= MAX_DEPTH {
                    return Err(EloError::new(line, "too much recursion"));
                }
                let mut frame: Scope = func.captured.clone().unwrap_or_default();
                frame.reserve(def.params.len() + 1);
                // Functions can call themselves and other functions of the enclosing frame.
                if let Some(outer) = self.frames.last() {
                    for (k, s) in outer {
                        if matches!(s.val, Value::Fn(_)) && !frame.contains_key(k) {
                            frame.insert(k.clone(), s.clone());
                        }
                    }
                }
                if let Some(this) = &func.this {
                    frame.insert("self".into(), Slot { val: this.clone(), mutable: false });
                }
                // Labeled arguments go to the parameter with that name; the rest fill in order.
                let mut vals: Vec<Option<Value>> = vec![None; def.params.len()];
                let mut next = 0;
                for (label, v) in args {
                    let pos = match label.and_then(|l| def.params.iter().position(|p| *p == l)) {
                        Some(p) => p,
                        None => {
                            while next < vals.len() && vals[next].is_some() {
                                next += 1;
                            }
                            next
                        }
                    };
                    if pos < vals.len() {
                        vals[pos] = Some(v);
                    }
                }
                for (p, v) in def.params.iter().zip(vals) {
                    frame.insert(p.clone(), Slot { val: v.unwrap_or(Value::Nil), mutable: false });
                }
                self.frames.push(frame);
                let r = self.exec_block(&def.body);
                self.frames.pop();
                Ok(match r? {
                    Flow::Return(v) => v,
                    _ => Value::Nil,
                })
            }
            v => Err(EloError::new(line, format!("a {} is not a function", v.type_name()))),
        }
    }

    fn call_method(&mut self, recv: Value, name: &str, args: Vec<Value>, line: usize) -> R<Value> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Nil);
        let text_arg = |i: usize| match args.get(i) {
            Some(Value::Text(s)) => Ok(s.clone()),
            _ => Err(EloError::new(line, format!("'{name}' needs a Text argument"))),
        };
        let list = |v: Vec<Value>| Value::List(Rc::new(RefCell::new(v)));
        match (&recv, name) {
            (Value::List(l), "append") => {
                l.borrow_mut().push(arg(0));
                Ok(Value::Nil)
            }
            (Value::List(l), "insert") => {
                let at = match arg(1) {
                    Value::Num(n) => n as usize,
                    _ => 0,
                };
                let mut l = l.borrow_mut();
                let at = at.min(l.len());
                l.insert(at, arg(0));
                Ok(Value::Nil)
            }
            (Value::List(l), "remove") => {
                let Value::Num(n) = arg(0) else {
                    return Err(EloError::new(line, "'remove' needs an index").hint("list.remove(at: 0)"));
                };
                let mut l = l.borrow_mut();
                if n < 0.0 || n as usize >= l.len() {
                    return Err(EloError::new(line, format!("index {n} out of range (count is {})", l.len())));
                }
                Ok(l.remove(n as usize))
            }
            (Value::List(l), "map") => {
                let items = l.borrow().clone();
                let mut out = Vec::with_capacity(items.len());
                for v in items {
                    out.push(self.call(arg(0), vec![(None, v)], line)?);
                }
                Ok(list(out))
            }
            (Value::List(l), "forEach") => {
                for v in l.borrow().clone() {
                    self.call(arg(0), vec![(None, v)], line)?;
                }
                Ok(Value::Nil)
            }
            (Value::List(l), "filter") => {
                let items = l.borrow().clone();
                let mut out = Vec::new();
                for v in items {
                    match self.call(arg(0), vec![(None, v.clone())], line)? {
                        Value::Bool(true) => out.push(v),
                        Value::Bool(false) => {}
                        o => return Err(EloError::new(line, format!("filter needs a Bool, got {}", o.type_name()))),
                    }
                }
                Ok(list(out))
            }
            (Value::List(l), "reduce") => {
                let mut acc = arg(0);
                for v in l.borrow().clone() {
                    acc = self.call(arg(1), vec![(None, acc), (None, v)], line)?;
                }
                Ok(acc)
            }
            (Value::List(l), "sum") => {
                let mut s = 0.0;
                for v in l.borrow().iter() {
                    match v {
                        Value::Num(n) => s += n,
                        o => return Err(EloError::new(line, format!("sum needs numbers, found {}", o.type_name()))),
                    }
                }
                Ok(Value::Num(s))
            }
            (Value::List(l), "sorted") => {
                let mut items = l.borrow().clone();
                if args.is_empty() {
                    items.sort_by(|a, b| match (a, b) {
                        (Value::Num(x), Value::Num(y)) => x.total_cmp(y),
                        (Value::Text(x), Value::Text(y)) => x.cmp(y),
                        _ => Ordering::Equal,
                    });
                } else {
                    // Insertion sort with a user comparator `{ a, b in a < b }`.
                    let mut out: Vec<Value> = Vec::with_capacity(items.len());
                    for v in items {
                        let mut at = out.len();
                        for (k, o) in out.iter().enumerate() {
                            if matches!(self.call(arg(0), vec![(None, v.clone()), (None, o.clone())], line)?, Value::Bool(true)) {
                                at = k;
                                break;
                            }
                        }
                        out.insert(at, v);
                    }
                    items = out;
                }
                Ok(list(items))
            }
            (Value::List(l), "reversed") => Ok(list(l.borrow().iter().rev().cloned().collect())),
            (Value::List(l), "contains") => Ok(Value::Bool(l.borrow().contains(&arg(0)))),
            (Value::List(l), "joined") => {
                let sep = if args.is_empty() { "".into() } else { text_arg(0)? };
                let parts: Vec<String> = l.borrow().iter().map(|v| v.to_string()).collect();
                Ok(Value::text(parts.join(&sep)))
            }
            (Value::Text(s), "uppercased") => Ok(Value::text(s.to_uppercase())),
            (Value::Text(s), "lowercased") => Ok(Value::text(s.to_lowercase())),
            (Value::Text(s), "trimmed") => Ok(Value::text(s.trim())),
            (Value::Text(s), "contains") => Ok(Value::Bool(s.contains(&*text_arg(0)?))),
            (Value::Text(s), "hasPrefix") => Ok(Value::Bool(s.starts_with(&*text_arg(0)?))),
            (Value::Text(s), "hasSuffix") => Ok(Value::Bool(s.ends_with(&*text_arg(0)?))),
            (Value::Text(s), "replacing") => Ok(Value::text(s.replace(&*text_arg(0)?, &text_arg(1)?))),
            (Value::Text(s), "split") => {
                let sep = text_arg(0)?;
                Ok(list(s.split(&*sep).map(Value::text).collect()))
            }
            (Value::Text(s), "reversed") => Ok(Value::text(s.chars().rev().collect::<String>())),
            (Value::Map(m), "removeValue") => {
                let k = arg(0);
                let mut m = m.borrow_mut();
                Ok(match m.iter().position(|(key, _)| *key == k) {
                    Some(p) => m.remove(p).1,
                    None => Value::Nil,
                })
            }
            (Value::Map(m), "contains") => Ok(Value::Bool(m.borrow().iter().any(|(k, _)| *k == arg(0)))),
            _ => Err(EloError::new(line, format!("a {} has no method '{name}'", recv.type_name()))),
        }
    }
}

/// The variable at the root of `a.b[c].d`, if any.
fn root_var(e: &Expr) -> Option<String> {
    match e {
        Expr::Var(n, _) => Some(n.clone()),
        Expr::Field(o, ..) | Expr::Index(o, ..) => root_var(o),
        _ => None,
    }
}

fn index(o: &Value, i: &Value, line: usize) -> R<Value> {
    match (o, i) {
        (Value::List(l), Value::Num(n)) => {
            let l = l.borrow();
            l.get(*n as usize)
                .filter(|_| *n >= 0.0)
                .cloned()
                .ok_or_else(|| EloError::new(line, format!("index {n} out of range (count is {})", l.len())))
        }
        (Value::Text(s), Value::Num(n)) => s
            .chars()
            .nth(*n as usize)
            .map(|c| Value::text(c.to_string()))
            .ok_or_else(|| EloError::new(line, format!("index {n} out of range"))),
        // Missing keys give nil, like Swift dictionaries.
        (Value::Map(m), k) => Ok(m.borrow().iter().find(|(key, _)| key == k).map(|e| e.1.clone()).unwrap_or(Value::Nil)),
        (o, _) => Err(EloError::new(line, format!("cannot index into a {}", o.type_name()))),
    }
}

fn builtin(name: &str, args: Vec<Value>, line: usize) -> R<Value> {
    let num = |i: usize| match args.get(i) {
        Some(Value::Num(n)) => Ok(*n),
        _ => Err(EloError::new(line, format!("'{name}' takes a Num"))),
    };
    match name {
        "print" => {
            let s: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            println!("{}", s.join(" "));
            Ok(Value::Nil)
        }
        "text" => Ok(Value::text(args.first().map(|v| v.to_string()).unwrap_or_default())),
        "num" => Ok(match args.first() {
            Some(Value::Text(s)) => s.trim().parse::<f64>().map(Value::Num).unwrap_or(Value::Nil),
            Some(Value::Num(n)) => Value::Num(*n),
            _ => Value::Nil,
        }),
        "type" => Ok(Value::text(args.first().map(|v| v.type_name()).unwrap_or_else(|| "Nil".into()))),
        "round" => Ok(Value::Num(num(0)?.round())),
        "floor" => Ok(Value::Num(num(0)?.floor())),
        "ceil" => Ok(Value::Num(num(0)?.ceil())),
        "abs" => Ok(Value::Num(num(0)?.abs())),
        "sqrt" => Ok(Value::Num(num(0)?.sqrt())),
        "min" => Ok(Value::Num(num(0)?.min(num(1)?))),
        "max" => Ok(Value::Num(num(0)?.max(num(1)?))),
        "range" => Ok(Value::Range(num(0)?, num(1)?, false)),
        "clock" => Ok(Value::Num(START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0)),
        _ => unreachable!(),
    }
}

fn binop(op: BinOp, a: Value, b: Value, line: usize) -> R<Value> {
    use Value::*;
    let bad = |a: &Value, b: &Value, verb: &str| {
        EloError::new(line, format!("cannot {verb} {} and {}", a.type_name(), b.type_name()))
    };
    Ok(match op {
        BinOp::Eq => Bool(a == b),
        BinOp::Ne => Bool(a != b),
        BinOp::Add => match (&a, &b) {
            (Num(x), Num(y)) => Num(x + y),
            (List(x), List(y)) => {
                let mut v = x.borrow().clone();
                v.extend(y.borrow().iter().cloned());
                List(Rc::new(RefCell::new(v)))
            }
            (Text(_), _) | (_, Text(_)) => Value::text(format!("{a}{b}")),
            _ => return Err(bad(&a, &b, "add")),
        },
        BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => match (&a, &b) {
            (Num(x), Num(y)) => {
                if matches!(op, BinOp::Div | BinOp::Rem) && *y == 0.0 {
                    return Err(EloError::new(line, "division by zero"));
                }
                Num(match op {
                    BinOp::Sub => x - y,
                    BinOp::Mul => x * y,
                    BinOp::Div => x / y,
                    _ => x % y,
                })
            }
            _ => return Err(bad(&a, &b, "do math with")),
        },
        BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
            let ord = match (&a, &b) {
                (Num(x), Num(y)) => x.partial_cmp(y),
                (Text(x), Text(y)) => Some(x.cmp(y)),
                _ => None,
            }
            .ok_or_else(|| bad(&a, &b, "compare"))?;
            Bool(match op {
                BinOp::Lt => ord.is_lt(),
                BinOp::Gt => ord.is_gt(),
                BinOp::Le => ord.is_le(),
                _ => ord.is_ge(),
            })
        }
        BinOp::And | BinOp::Or | BinOp::Coalesce => unreachable!(),
    })
}

fn fmt_clock(ms: f64) -> String {
    let s = (ms / 1000.0) as u64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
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
