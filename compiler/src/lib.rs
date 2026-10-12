//! The Elo language as a library: parser, checker, interpreter (with the view host API) and VM.

pub mod ast;
pub mod check;
pub mod error;
pub mod interp;
pub mod lexer;
pub mod parser;
pub mod vm;

/// Reads and parses an Elo source file.
pub fn load(file: &str) -> Result<Vec<ast::Stmt>, error::EloError> {
    let src = std::fs::read_to_string(file).map_err(|e| error::EloError::new(0, format!("cannot read file: {e}")))?;
    let toks = lexer::lex(src.trim_start_matches('\u{feff}'))?;
    parser::Parser::new(toks).program()
}
