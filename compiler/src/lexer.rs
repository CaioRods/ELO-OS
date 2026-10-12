use crate::error::EloError;

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    Num(f64),
    Str(String),
    Sym(&'static str),
    Newline,
    Indent,
    Dedent,
    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub line: usize,
}

/// Escaped braces (`\{` `\}`) are kept as private-use chars so interpolation ignores them.
pub const LBRACE_LIT: char = '\u{E000}';
pub const RBRACE_LIT: char = '\u{E001}';

const SYMS3: [&str; 2] = ["..<", "..."];
const SYMS2: [&str; 11] = ["==", "!=", "<=", ">=", "->", "??", "?.", "+=", "-=", "*=", "/="];
const SYMS1: [&str; 20] = ["+", "-", "*", "/", "%", "=", "(", ")", ",", ":", ".", "<", ">", "!", "$", "[", "]", "{", "}", "?"];

/// Indentation-based lexer: blocks are opened by Indent and closed by Dedent.
pub fn lex(src: &str) -> Result<Vec<Token>, EloError> {
    let mut out = Vec::new();
    let mut stack = vec![0usize];
    let mut last = 1;
    for (i, raw) in src.lines().enumerate() {
        let line = i + 1;
        let trimmed = raw.trim_start();
        if trimmed.trim().is_empty() || trimmed.starts_with("//") {
            continue;
        }
        last = line;
        let mut indent = 0;
        for ch in raw.chars() {
            match ch {
                ' ' => indent += 1,
                '\t' => indent += 4,
                _ => break,
            }
        }
        if indent > *stack.last().unwrap() {
            stack.push(indent);
            out.push(Token { tok: Tok::Indent, line });
        } else {
            while indent < *stack.last().unwrap() {
                stack.pop();
                out.push(Token { tok: Tok::Dedent, line });
            }
            if indent != *stack.last().unwrap() {
                return Err(EloError::new(line, "inconsistent indentation")
                    .hint("indent blocks with 4 spaces"));
            }
        }
        lex_line(trimmed, line, &mut out)?;
        out.push(Token { tok: Tok::Newline, line });
    }
    while stack.len() > 1 {
        stack.pop();
        out.push(Token { tok: Tok::Dedent, line: last });
    }
    out.push(Token { tok: Tok::Eof, line: last });
    Ok(out)
}

pub fn lex_line(s: &str, line: usize, out: &mut Vec<Token>) -> Result<(), EloError> {
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == ' ' || c == '\t' {
            i += 1;
            continue;
        }
        if c == '/' && cs.get(i + 1) == Some(&'/') {
            break;
        }
        if c.is_ascii_digit() {
            let st = i;
            while i < cs.len()
                && (cs[i].is_ascii_digit()
                    || cs[i] == '_'
                    || (cs[i] == '.' && cs.get(i + 1).is_some_and(|d| d.is_ascii_digit())))
            {
                i += 1;
            }
            let t: String = cs[st..i].iter().filter(|c| **c != '_').collect();
            out.push(Token { tok: Tok::Num(t.parse().unwrap()), line });
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let st = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                i += 1;
            }
            out.push(Token { tok: Tok::Ident(cs[st..i].iter().collect()), line });
            continue;
        }
        if c == '"' {
            i += 1;
            let mut s = String::new();
            // Inside `{...}` interpolation the text is kept raw (it is lexed again later),
            // so it may contain closures `{ $0 }` and quoted strings `rooms["a"]`.
            let (mut depth, mut inner) = (0usize, false);
            loop {
                if depth > 0 {
                    let Some(&ch) = cs.get(i) else {
                        return Err(EloError::new(line, "missing '}' in text"));
                    };
                    i += 1;
                    s.push(ch);
                    match ch {
                        '\\' => {
                            if let Some(&n) = cs.get(i) {
                                s.push(n);
                                i += 1;
                            }
                        }
                        '"' => inner = !inner,
                        '{' if !inner => depth += 1,
                        '}' if !inner => depth -= 1,
                        _ => {}
                    }
                    continue;
                }
                match cs.get(i) {
                    None => {
                        return Err(EloError::new(line, "unterminated text")
                            .hint("close the text with \""))
                    }
                    Some('{') => {
                        depth = 1;
                        s.push('{');
                        i += 1;
                    }
                    Some('"') => {
                        i += 1;
                        break;
                    }
                    Some('\\') => {
                        let e = cs.get(i + 1).copied();
                        i += 2;
                        match e {
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            Some('{') => s.push(LBRACE_LIT),
                            Some('}') => s.push(RBRACE_LIT),
                            Some(o) => s.push(o),
                            None => return Err(EloError::new(line, "unterminated text")),
                        }
                    }
                    Some(&ch) => {
                        s.push(ch);
                        i += 1;
                    }
                }
            }
            out.push(Token { tok: Tok::Str(s), line });
            continue;
        }
        let three: String = cs[i..(i + 3).min(cs.len())].iter().collect();
        if let Some(sym) = SYMS3.iter().find(|s| **s == three) {
            out.push(Token { tok: Tok::Sym(sym), line });
            i += 3;
            continue;
        }
        let two: String = cs[i..(i + 2).min(cs.len())].iter().collect();
        if let Some(sym) = SYMS2.iter().find(|s| **s == two) {
            out.push(Token { tok: Tok::Sym(sym), line });
            i += 2;
            continue;
        }
        if let Some(sym) = SYMS1.iter().find(|s| s.starts_with(c)) {
            out.push(Token { tok: Tok::Sym(sym), line });
            i += 1;
            continue;
        }
        return Err(EloError::new(line, format!("unexpected character '{c}'")));
    }
    Ok(())
}
