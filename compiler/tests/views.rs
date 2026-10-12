//! Views: what ELO UI does with an Elo program — render, change bindings, press buttons.

use elo::interp::{Interp, UiTree, Value};

fn app(src: &str) -> Interp {
    let toks = elo::lexer::lex(src).unwrap();
    let prog = elo::parser::Parser::new(toks).program().unwrap();
    let errors = elo::check::check(&prog);
    assert!(errors.is_empty(), "check errors: {:?}", errors.iter().map(|e| &e.msg).collect::<Vec<_>>());
    let mut i = Interp::new(true);
    i.load(&prog).unwrap();
    i
}

fn find<'a>(trees: &'a [UiTree], kind: &str) -> Option<&'a UiTree> {
    for t in trees {
        if t.kind == kind {
            return Some(t);
        }
        if let Some(f) = find(&t.children, kind) {
            return Some(f);
        }
    }
    None
}

fn texts(trees: &[UiTree], out: &mut Vec<String>) {
    for t in trees {
        if t.kind == "Text" {
            out.push(t.args[0].to_string());
        }
        texts(&t.children, out);
    }
}

const SRC: &str = r#"
view Room
    state on = false
    state temp = 23

    VStack(spacing: 16)
        Toggle("AC", value: $on)
        if on
            Slider("Temp", value: $temp, min: 16, max: 30)
        Text("temp is {temp}")
        Button("Sleep")
            on = true
            temp = 21
"#;

#[test]
fn renders_the_view_tree() {
    let mut i = app(SRC);
    assert_eq!(i.view_names(), vec!["Room".to_string()]);
    let t = i.render("Room").unwrap();
    assert_eq!(t[0].kind, "VStack");
    assert_eq!(t[0].get("spacing"), Some(&Value::Num(16.0)));
    assert!(find(&t, "Toggle").is_some());
    // `if on` is false: no slider yet.
    assert!(find(&t, "Slider").is_none());
    assert!(matches!(find(&t, "Toggle").unwrap().get("value"), Some(Value::Binding(n)) if &**n == "on"));
}

#[test]
fn bindings_change_state_and_the_view_follows() {
    let mut i = app(SRC);
    i.set_var("on", Value::Bool(true)).unwrap();
    let t = i.render("Room").unwrap();
    assert!(find(&t, "Slider").is_some(), "slider appears when on");
    i.set_var("temp", Value::Num(27.0)).unwrap();
    let mut out = Vec::new();
    texts(&i.render("Room").unwrap(), &mut out);
    assert!(out.contains(&"temp is 27".to_string()), "{out:?}");
}

#[test]
fn button_actions_run_and_update_state() {
    let mut i = app(SRC);
    let t = i.render("Room").unwrap();
    let action = find(&t, "Button").unwrap().action.clone().expect("button has an action");
    i.call_action(&action).unwrap();
    assert_eq!(i.get_var("on"), Some(Value::Bool(true)));
    assert_eq!(i.get_var("temp"), Some(Value::Num(21.0)));
}

#[test]
fn for_loops_produce_components() {
    let mut i = app("let rooms = [\"A\", \"B\", \"C\"]\nview L\n    VStack()\n        for r in rooms\n            Text(\"room {r}\")\n");
    let mut out = Vec::new();
    texts(&i.render("L").unwrap(), &mut out);
    assert_eq!(out, vec!["room A", "room B", "room C"]);
}

#[test]
fn when_reacts_to_binding_changes() {
    let mut i = app("var alerts = 0\nview V\n    state t = 20\n    Text(\"{t}\")\nwhen t > 25\n    alerts += 1\n");
    i.set_var("t", Value::Num(30.0)).unwrap();
    i.set_var("t", Value::Num(31.0)).unwrap();
    assert_eq!(i.get_var("alerts"), Some(Value::Num(1.0)), "fires once when it becomes true");
}

#[test]
fn the_example_app_checks_and_renders() {
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../examples/bedroom_ui.elo")).unwrap();
    let mut i = app(src.trim_start_matches('\u{feff}'));
    let t = i.render("Bedroom").unwrap();
    for kind in ["Toggle", "Slider", "Segmented", "Checkbox", "Stepper", "Button"] {
        assert!(find(&t, kind).is_some(), "missing {kind}");
    }
}
