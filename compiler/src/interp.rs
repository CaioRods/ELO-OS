use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap};
use std::fmt;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::ast::*;
use crate::error::EloError;

type R<T> = Result<T, EloError>;

const BUILTINS: [&str; 3] = ["print", "text", "round"];
const MAX_DEPTH: usize = 2000;

#[derive(Clone)]
pub enum Value {
    Num(f64),
    Text(String),
    Bool(bool),
    Fn(Rc<FnDef>),
    Builtin(&'static str),
    Nil,
}

impl Value {
    fn type_name(&self) -> &'static str {
        match self {
            Value::Num(_) => "Num",
            Value::Text(_) => "Text",
            Value::Bool(_) => "Bool",
            Value::Fn(_) | Value::Builtin(_) => "Fn",
            Value::Nil => "Nil",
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
            (Value::Fn(a), Value::Fn(b)) => Rc::ptr_eq(a, b),
            (Value::Builtin(a), Value::Builtin(b)) => a == b,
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
            Value::Fn(d) => write!(f, "<fn {}>", d.name),
            Value::Builtin(n) => write!(f, "<fn {n}>"),
            Value::Nil => write!(f, "nil"),
        }
    }
}

#[derive(Clone)]
struct Slot {
    val: Value,
    mutable: bool,
}

type Scope = HashMap<String, Slot>;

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
    cond: Expr,
    body: Block,
    last: bool,
}

enum Flow {
    Normal,
    Return(Value),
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
}

impl Interp {
    pub fn new(fast: bool) -> Self {
        Interp {
            globals: HashMap::new(),
            frames: Vec::new(),
            timers: BinaryHeap::new(),
            seq: 0,
            clock: 0.0,
            fast,
            start: Instant::now(),
            watchers: Vec::new(),
            checking: false,
        }
    }

    pub fn run(&mut self, prog: &[Stmt]) -> R<()> {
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
            if let Flow::Return(v) = self.exec(s)? {
                return Ok(Flow::Return(v));
            }
        }
        Ok(Flow::Normal)
    }

    fn exec(&mut self, s: &Stmt) -> R<Flow> {
        match s {
            Stmt::Let { name, mutable, value } => {
                let val = self.eval(value)?;
                self.scope_mut().insert(name.clone(), Slot { val, mutable: *mutable });
                self.check_watchers()?;
            }
            Stmt::Assign { name, value, line } => {
                let val = self.eval(value)?;
                let in_frame = self.frames.last().is_some_and(|f| f.contains_key(name));
                let slot = if in_frame {
                    self.frames.last_mut().unwrap().get_mut(name)
                } else {
                    self.globals.get_mut(name)
                };
                match slot {
                    Some(s) if s.mutable => s.val = val,
                    Some(_) => {
                        return Err(EloError::new(*line, format!("'{name}' is a constant"))
                            .hint(format!("declare it with 'var {name}' to change it")))
                    }
                    None => return Err(self.undefined(name, *line)),
                }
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
                    if let Flow::Return(v) = self.exec_block(body)? {
                        return Ok(Flow::Return(v));
                    }
                }
            }
            Stmt::Fn(def) => {
                let v = Slot { val: Value::Fn(def.clone()), mutable: false };
                self.scope_mut().insert(def.name.clone(), v);
            }
            Stmt::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(e)?,
                    None => Value::Nil,
                };
                return Ok(Flow::Return(v));
            }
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
            Stmt::When { cond, body } => {
                self.watchers.push(Watcher { cond: cond.clone(), body: body.clone(), last: false });
                self.check_watchers()?;
            }
        }
        Ok(Flow::Normal)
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
                    Ok(v) => {
                        return Err(EloError::new(0, format!("'when' needs a Bool, got {}", v.type_name())))
                    }
                    // Variables in the condition may not exist yet.
                    Err(_) => false,
                };
                let fire = now && !self.watchers[i].last;
                self.watchers[i].last = now;
                if fire {
                    let body = self.watchers[i].body.clone();
                    self.frames.push(HashMap::new());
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
                Value::Text(s)
            }
            Expr::Var(name, line) => match self.lookup(name) {
                Some(s) => s.val.clone(),
                None => match BUILTINS.iter().find(|b| **b == name) {
                    Some(b) => Value::Builtin(b),
                    None => return Err(self.undefined(name, *line)),
                },
            },
            Expr::Un(op, x, line) => match op {
                UnOp::Neg => Value::Num(-self.num(x, *line)?),
                UnOp::Not => Value::Bool(!self.bool(x, *line)?),
            },
            Expr::Bin(l, BinOp::And, r, line) => Value::Bool(self.bool(l, *line)? && self.bool(r, *line)?),
            Expr::Bin(l, BinOp::Or, r, line) => Value::Bool(self.bool(l, *line)? || self.bool(r, *line)?),
            Expr::Bin(l, op, r, line) => {
                let a = self.eval(l)?;
                let b = self.eval(r)?;
                binop(*op, a, b, *line)?
            }
            Expr::Call(f, args, line) => {
                let fv = self.eval(f)?;
                let mut argv = Vec::with_capacity(args.len());
                for a in args {
                    argv.push(self.eval(a)?);
                }
                self.call(fv, argv, *line)?
            }
        })
    }

    fn call(&mut self, f: Value, args: Vec<Value>, line: usize) -> R<Value> {
        match f {
            Value::Builtin(name) => builtin(name, args, line),
            Value::Fn(def) => {
                if args.len() != def.params.len() {
                    return Err(EloError::new(
                        line,
                        format!("'{}' takes {} argument(s), got {}", def.name, def.params.len(), args.len()),
                    ));
                }
                if self.frames.len() >= MAX_DEPTH {
                    return Err(EloError::new(line, "too much recursion"));
                }
                let mut frame: Scope = HashMap::new();
                // Functions can call themselves and other functions of the enclosing frame.
                if let Some(outer) = self.frames.last() {
                    for (k, s) in outer {
                        if matches!(s.val, Value::Fn(_)) {
                            frame.insert(k.clone(), s.clone());
                        }
                    }
                }
                for (p, v) in def.params.iter().zip(args) {
                    frame.insert(p.clone(), Slot { val: v, mutable: false });
                }
                self.frames.push(frame);
                let r = self.exec_block(&def.body);
                self.frames.pop();
                Ok(match r? {
                    Flow::Return(v) => v,
                    Flow::Normal => Value::Nil,
                })
            }
            v => Err(EloError::new(line, format!("a {} is not a function", v.type_name()))),
        }
    }
}

fn builtin(name: &str, args: Vec<Value>, line: usize) -> R<Value> {
    match name {
        "print" => {
            let s: Vec<String> = args.iter().map(|a| a.to_string()).collect();
            println!("{}", s.join(" "));
            Ok(Value::Nil)
        }
        "text" => match args.as_slice() {
            [v] => Ok(Value::Text(v.to_string())),
            _ => Err(EloError::new(line, "'text' takes 1 argument")),
        },
        "round" => match args.as_slice() {
            [Value::Num(n)] => Ok(Value::Num(n.round())),
            _ => Err(EloError::new(line, "'round' takes 1 Num")),
        },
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
            (Text(_), _) | (_, Text(_)) => Text(format!("{a}{b}")),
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
        BinOp::And | BinOp::Or => unreachable!(),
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
