mod ast;
mod check;
mod error;
mod interp;
mod lexer;
mod parser;

use error::EloError;

const VERSION: &str = "0.3.0";

const USAGE: &str = "Elo 0.3.0

usage:
  elo run <file.elo> [--fast] [--json] [--no-check]
  elo check <file.elo> [--json]
  elo version

  --fast      don't wait for 'after'/'every' timers (simulated clock)
  --json      print errors as JSON, one per line (for AI tools)
  --no-check  run without the static checker";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let (fast, json) = (flag("--fast"), flag("--json"));
    let pos: Vec<&str> = args.iter().filter(|a| !a.starts_with("--")).map(|s| s.as_str()).collect();

    match pos.as_slice() {
        ["run", file] => {
            let prog = load(file).unwrap_or_else(|e| fail(vec![e], file, json));
            if !flag("--no-check") {
                let errors = check::check(&prog);
                if !errors.is_empty() {
                    fail(errors, file, json);
                }
            }
            if let Err(e) = interp::Interp::new(fast).run(&prog) {
                fail(vec![e], file, json);
            }
        }
        ["check", file] => {
            let prog = load(file).unwrap_or_else(|e| fail(vec![e], file, json));
            let errors = check::check(&prog);
            if !errors.is_empty() {
                fail(errors, file, json);
            }
            if json {
                println!("{{\"error\":false,\"file\":\"{file}\"}}");
            } else {
                println!("ok: {file}");
            }
        }
        ["version"] => println!("elo {VERSION}"),
        _ => {
            println!("{USAGE}");
            std::process::exit(2);
        }
    }
}

fn load(file: &str) -> Result<Vec<ast::Stmt>, EloError> {
    let src = std::fs::read_to_string(file).map_err(|e| EloError::new(0, format!("cannot read file: {e}")))?;
    let toks = lexer::lex(src.trim_start_matches('\u{feff}'))?;
    parser::Parser::new(toks).program()
}

fn fail(errors: Vec<EloError>, file: &str, json: bool) -> ! {
    for e in &errors {
        if json {
            println!("{}", e.to_json(file));
        } else {
            eprintln!("error: {file}:{}: {}", e.line, e.msg);
            if let Some(h) = &e.hint {
                eprintln!("  hint: {h}");
            }
        }
    }
    if !json && errors.len() > 1 {
        eprintln!("{} errors", errors.len());
    }
    std::process::exit(1);
}
