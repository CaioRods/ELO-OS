mod ast;
mod error;
mod interp;
mod lexer;
mod parser;

use error::EloError;

const USAGE: &str = "Elo 0.1.0

usage:
  elo run <file.elo> [--fast] [--json]
  elo check <file.elo> [--json]
  elo version

  --fast   don't wait for 'after'/'every' timers (simulated clock)
  --json   print errors as JSON (for AI tools)";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let fast = args.iter().any(|a| a == "--fast");
    let json = args.iter().any(|a| a == "--json");
    let pos: Vec<&str> = args.iter().filter(|a| !a.starts_with("--")).map(|s| s.as_str()).collect();

    match pos.as_slice() {
        ["run", file] => {
            let prog = load(file).unwrap_or_else(|e| fail(e, file, json));
            if let Err(e) = interp::Interp::new(fast).run(&prog) {
                fail(e, file, json);
            }
        }
        ["check", file] => {
            load(file).unwrap_or_else(|e| fail(e, file, json));
            if json {
                println!("{{\"error\":false,\"file\":\"{file}\"}}");
            } else {
                println!("ok: {file}");
            }
        }
        ["version"] => println!("elo 0.1.0"),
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

fn fail(e: EloError, file: &str, json: bool) -> ! {
    if json {
        println!("{}", e.to_json(file));
    } else {
        eprintln!("error: {file}:{}: {}", e.line, e.msg);
        if let Some(h) = &e.hint {
            eprintln!("  hint: {h}");
        }
    }
    std::process::exit(1);
}
