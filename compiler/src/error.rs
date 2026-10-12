/// Error with line, message and an optional hint. Can be printed as JSON so an AI can fix it.
#[derive(Debug, Clone)]
pub struct EloError {
    pub line: usize,
    pub msg: String,
    pub hint: Option<String>,
}

impl EloError {
    pub fn new(line: usize, msg: impl Into<String>) -> Self {
        EloError { line, msg: msg.into(), hint: None }
    }

    pub fn hint(mut self, h: impl Into<String>) -> Self {
        self.hint = Some(h.into());
        self
    }

    pub fn to_json(&self, file: &str) -> String {
        let hint = match &self.hint {
            Some(h) => format!("\"{}\"", esc(h)),
            None => "null".into(),
        };
        format!(
            "{{\"error\":true,\"file\":\"{}\",\"line\":{},\"message\":\"{}\",\"hint\":{}}}",
            esc(file),
            self.line,
            esc(&self.msg),
            hint
        )
    }
}

fn esc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o
}
