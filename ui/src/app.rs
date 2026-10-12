//! Runs an Elo program's `view` inside ELO UI: evaluates the view each frame, turns it into
//! ELO UI nodes, and sends interactions back (bindings and button actions).

use std::collections::HashMap;

use elo::interp::{Interp, UiTree, Value};
use vello::peniko::Color;

use crate::text::Weight;
use crate::view::{Busy, Node, RED, Style, accent, ink};

/// What a control id refers to in the Elo program.
#[derive(Clone, Copy, PartialEq)]
enum Ctl {
    Toggle,
    Slider,
    Segmented,
    Checkbox,
    Stepper,
}

pub struct EloApp {
    interp: Interp,
    pub title: String,
    /// Control id → (kind, bound variable).
    controls: HashMap<&'static str, (Ctl, String)>,
    actions: HashMap<&'static str, Value>,
    interned: HashMap<String, &'static str>,
    pub error: Option<String>,
}

impl EloApp {
    /// Loads, checks and starts an Elo program that declares a view.
    pub fn load(path: &str) -> Result<EloApp, String> {
        let show = |e: elo::error::EloError| format!("{path}:{}: {}", e.line, e.msg);
        let prog = elo::load(path).map_err(show)?;
        let errors = elo::check::check(&prog);
        if let Some(e) = errors.into_iter().next() {
            return Err(show(e));
        }
        let mut interp = Interp::new(false);
        interp.load(&prog).map_err(show)?;
        let title = interp.view_names().into_iter().next().ok_or_else(|| format!("{path}: no view declared"))?;
        Ok(EloApp { interp, title, controls: HashMap::new(), actions: HashMap::new(), interned: HashMap::new(), error: None })
    }

    fn id(&mut self, s: String) -> &'static str {
        if let Some(i) = self.interned.get(&s) {
            return i;
        }
        let leaked: &'static str = Box::leak(s.clone().into_boxed_str());
        self.interned.insert(s, leaked);
        leaked
    }

    pub fn handles(&self, id: &str) -> bool {
        self.controls.contains_key(id) || self.actions.contains_key(id)
    }

    /// The view as ELO UI nodes (re-evaluated every frame from the current state).
    pub fn body(&mut self) -> Vec<Node> {
        self.actions.clear();
        let trees = match self.interp.render(&self.title.clone()) {
            Ok(t) => t,
            Err(e) => {
                self.error = Some(format!("line {}: {}", e.line, e.msg));
                Vec::new()
            }
        };
        let mut counter = 0;
        let mut nodes: Vec<Node> = trees.iter().map(|t| self.node(t, &mut counter)).collect();
        if let Some(e) = &self.error {
            nodes.push(Node::Text(format!("⚠ {e}"), 13.0, Weight::Semibold, RED));
        }
        nodes
    }

    fn bound(&mut self, t: &UiTree, kind: Ctl) -> Option<(&'static str, Value)> {
        let Some(Value::Binding(name)) = t.get("value").cloned() else {
            return None;
        };
        let id = self.id(format!("elo:{name}"));
        self.controls.insert(id, (kind, name.to_string()));
        Some((id, self.interp.get_var(&name).unwrap_or(Value::Nil)))
    }

    fn node(&mut self, t: &UiTree, counter: &mut usize) -> Node {
        let text = |v: Option<&Value>| v.map(|v| v.to_string()).unwrap_or_default();
        let num = |v: Option<&Value>, d: f64| match v {
            Some(Value::Num(n)) => *n,
            _ => d,
        };
        let style = match t.get("style") {
            Some(Value::Case(c)) => c.to_string(),
            _ => String::new(),
        };
        match t.kind.as_str() {
            "VStack" => Node::Col(num(t.get("spacing"), 12.0), t.children.iter().map(|c| self.node(c, counter)).collect()),
            "HStack" => Node::Row(num(t.get("spacing"), 12.0), t.children.iter().map(|c| self.node(c, counter)).collect()),
            "Text" => {
                let s = text(t.args.first());
                match style.as_str() {
                    "title" => Node::Text(s, 28.0, Weight::Bold, ink(0.95)),
                    "headline" => Node::Text(s, 17.0, Weight::Semibold, ink(0.9)),
                    "caption" => Node::Text(s, 13.0, Weight::Regular, ink(0.55)),
                    _ => Node::Text(s, 16.0, Weight::Regular, ink(0.88)),
                }
            }
            "Section" => Node::Section(text(t.args.first()).to_uppercase()),
            "Divider" => Node::Divider,
            "Spacer" => Node::Space(num(t.get("height"), 8.0)),
            "Toggle" => match self.bound(t, Ctl::Toggle) {
                Some((id, v)) => Node::Toggle { id, label: text(t.args.first()), on: matches!(v, Value::Bool(true)) },
                None => self.bad("Toggle needs value: $variable"),
            },
            "Slider" => match self.bound(t, Ctl::Slider) {
                Some((id, v)) => Node::Slider {
                    id,
                    label: text(t.args.first()),
                    value: num(Some(&v), 0.0),
                    min: num(t.get("min"), 0.0),
                    max: num(t.get("max"), 100.0),
                    enabled: true,
                    unit: self.id(text(t.get("unit"))),
                },
                None => self.bad("Slider needs value: $variable"),
            },
            "Segmented" => {
                let options: Vec<&'static str> = match t.args.first() {
                    Some(Value::List(l)) => {
                        let items: Vec<String> = l.borrow().iter().map(|v| v.to_string()).collect();
                        items.into_iter().map(|s| self.id(s)).collect()
                    }
                    _ => Vec::new(),
                };
                match self.bound(t, Ctl::Segmented) {
                    Some((id, v)) if !options.is_empty() => Node::Segmented { id, options, selected: num(Some(&v), 0.0) as usize },
                    _ => self.bad("Segmented needs a list of options and value: $index"),
                }
            }
            "Checkbox" => match self.bound(t, Ctl::Checkbox) {
                Some((id, v)) => Node::Checkbox { id, index: 0, label: text(t.args.first()), on: matches!(v, Value::Bool(true)) },
                None => self.bad("Checkbox needs value: $variable"),
            },
            "Stepper" => match self.bound(t, Ctl::Stepper) {
                Some((id, v)) => Node::Stepper { id, label: text(t.args.first()), value: num(Some(&v), 0.0) as i32 },
                None => self.bad("Stepper needs value: $variable"),
            },
            "Spinner" => Node::Spinner,
            "Progress" => Node::Bar { progress: match t.args.first() {
                Some(Value::Num(n)) => Some(*n),
                _ => None,
            } },
            "Button" => {
                *counter += 1;
                let id = self.id(format!("act:{counter}"));
                if let Some(a) = &t.action {
                    self.actions.insert(id, a.clone());
                }
                let style = match style.as_str() {
                    "secondary" => Style::Tinted(accent()),
                    "destructive" => Style::Filled(RED),
                    "glass" => Style::Glass,
                    "plain" => Style::Plain(accent()),
                    _ => Style::Filled(accent()),
                };
                Node::Button { id, label: text(t.args.first()), style, busy: Busy::Idle }
            }
            other => self.bad(&format!("unknown component {other}")),
        }
    }

    fn bad(&self, msg: &str) -> Node {
        Node::Text(format!("⚠ {msg}"), 13.0, Weight::Semibold, Color::from_rgba8(220, 60, 50, 255))
    }

    fn set(&mut self, name: &str, v: Value) {
        if let Err(e) = self.interp.set_var(name, v) {
            self.error = Some(format!("line {}: {}", e.line, e.msg));
        }
    }

    pub fn toggle(&mut self, id: &str) {
        if let Some((_, name)) = self.controls.get(id).cloned() {
            let on = matches!(self.interp.get_var(&name), Some(Value::Bool(true)));
            self.set(&name, Value::Bool(!on));
        }
    }

    pub fn slide(&mut self, id: &str, v: f64) {
        if let Some((_, name)) = self.controls.get(id).cloned() {
            if self.interp.get_var(&name) != Some(Value::Num(v)) {
                self.set(&name, Value::Num(v));
            }
        }
    }

    /// Taps on segmented controls, checkboxes and steppers.
    pub fn tap(&mut self, id: &str, i: usize) {
        let Some((kind, name)) = self.controls.get(id).cloned() else { return };
        let cur = self.interp.get_var(&name);
        match kind {
            Ctl::Segmented => self.set(&name, Value::Num(i as f64)),
            Ctl::Checkbox | Ctl::Toggle => self.set(&name, Value::Bool(!matches!(cur, Some(Value::Bool(true))))),
            Ctl::Stepper => {
                let n = match cur {
                    Some(Value::Num(n)) => n,
                    _ => 0.0,
                };
                self.set(&name, Value::Num(n + if i == 0 { -1.0 } else { 1.0 }));
            }
            Ctl::Slider => {}
        }
    }

    pub fn press(&mut self, id: &str) {
        if let Some(a) = self.actions.get(id).cloned() {
            if let Err(e) = self.interp.call_action(&a) {
                self.error = Some(format!("line {}: {}", e.line, e.msg));
            }
        }
    }
}
