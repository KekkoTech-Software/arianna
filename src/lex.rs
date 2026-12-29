// SPDX-License-Identifier: GPL-2.0-only
// Copyright (c) 2026 KekkoTech Softwares
//
// lex.rs — source code into tokens, for all the languages. Comments go away; the code
// inside f-strings and template literals stays.

use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    C,
    Cpp,
    Rust,
    Java,
    Python,
    /// TypeScript and JavaScript.
    Script,
    /// Assembly.
    Asm,
    /// Linker scripts.
    Linker,
}

impl Lang {
    pub fn of(path: &str) -> Option<Lang> {
        let name = path.rsplit('/').next()?;
        Some(match name.rsplit_once('.')?.1 {
            "c" => Lang::C,
            // Read as C++, which is nearly all of C and more.
            "h" | "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "ipp" => Lang::Cpp,
            "rs" => Lang::Rust,
            "java" => Lang::Java,
            "py" | "pyi" => Lang::Python,
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => Lang::Script,
            "s" | "S" => Lang::Asm,
            "ld" | "lds" => Lang::Linker,
            _ => return None,
        })
    }

    pub fn is_c(self) -> bool {
        matches!(self, Lang::C | Lang::Cpp)
    }

    pub fn is_asm(self) -> bool {
        matches!(self, Lang::Asm | Lang::Linker)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Ident,
    Punct,
    /// A string, without its quotes; of an #include, the path.
    Text,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
    /// From 1.
    pub line: u32,
    pub column: u32,
    /// The first of its line, unless that line continues the one before.
    pub is_first: bool,
}

const PAIRS: [&str; 7] = ["::", "->", "=>", "==", "!=", "<=", ">="];

struct Lexer<'a> {
    source: &'a str,
    bytes: &'a [u8],
    lang: Lang,
    at: usize,
    end: usize,
    line: u32,
    line_start: usize,
    is_first: bool,
    tokens: Vec<Token<'a>>,
}

pub fn lex(source: &str, lang: Lang, line: u32) -> Vec<Token<'_>> {
    let mut lexer = Lexer {
        source,
        bytes: source.as_bytes(),
        lang,
        at: 0,
        end: source.len(),
        line,
        line_start: 0,
        is_first: true,
        tokens: Vec::new(),
    };
    lexer.run(false);
    lexer.tokens
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte >= 0x80
}

impl<'a> Lexer<'a> {
    fn peek(&self, ahead: usize) -> u8 {
        let at = self.at + ahead;
        if at < self.end { self.bytes[at] } else { 0 }
    }

    fn starts(&self, text: &str) -> bool {
        self.bytes[self.at.min(self.end)..self.end].starts_with(text.as_bytes())
    }

    /// Moves on by that many bytes, counting the lines.
    fn skip(&mut self, count: usize) {
        for _ in 0..count.min(self.end - self.at) {
            if self.bytes[self.at] == b'\n' {
                self.line += 1;
                self.line_start = self.at + 1;
                self.is_first = true;
            }
            self.at += 1;
        }
    }

    fn skip_until(&mut self, stop: &str) {
        while self.at < self.end && !self.starts(stop) {
            self.skip(1);
        }
    }

    /// From `start` to here.
    fn push(&mut self, kind: Kind, start: usize, line: u32) {
        let text = self.source.get(start..self.at).unwrap_or("");
        let column = start.saturating_sub(self.line_start) as u32;
        self.tokens.push(Token { kind, text, line, column, is_first: self.is_first });
        self.is_first = false;
    }

    /// To the end or, inside a string, to the brace that closes the code.
    fn run(&mut self, in_string: bool) {
        let mut braces = 0;
        while self.at < self.end {
            let c = self.bytes[self.at];
            let start = self.at;
            if c == b'\\' && matches!(self.peek(1), b'\n' | b'\r') {
                let was_first = self.is_first;
                self.skip_until("\n");
                self.skip(1);
                self.is_first = was_first;
            } else if c.is_ascii_whitespace() {
                self.skip(1);
            } else if self.comment() || self.string(c) || self.include(c) {
            } else if c.is_ascii_digit() {
                // 1'000 in C++; 0..9 is a range, 1.5 is not.
                while is_word(self.peek(0))
                    || (self.peek(0) == b'\'' && self.lang.is_c() && is_word(self.peek(1)))
                    || (self.peek(0) == b'.' && self.peek(1).is_ascii_digit())
                {
                    self.at += 1;
                }
                self.push(Kind::Other, start, self.line);
            } else if is_word(c) || (c == b'$' && matches!(self.lang, Lang::Script | Lang::Java)) {
                while is_word(self.peek(0)) || (self.peek(0) == b'$' && self.lang != Lang::Rust) {
                    self.at += 1;
                }
                self.push(Kind::Ident, start, self.line);
            } else {
                if in_string && c == b'{' {
                    braces += 1;
                } else if in_string && c == b'}' {
                    if braces == 0 {
                        return;
                    }
                    braces -= 1;
                }
                self.at += if PAIRS.iter().any(|p| self.starts(p)) { 2 } else { 1 };
                self.push(Kind::Punct, start, self.line);
            }
        }
    }

    fn comment(&mut self) -> bool {
        let line = match self.lang {
            Lang::Python => self.starts("#"),
            Lang::Linker => false,
            // In assembly # is also what immediates start with.
            Lang::Asm => self.starts("//") || (self.is_first && self.starts("#")),
            _ => self.starts("//"),
        };
        if line {
            self.skip_until("\n");
            return true;
        }
        if self.lang == Lang::Python || !self.starts("/*") {
            return false;
        }
        let was_first = self.is_first;
        let mut depth = 0;
        while self.at < self.end {
            if self.starts("/*") && (depth == 0 || self.lang == Lang::Rust) {
                depth += 1;
                self.skip(2);
            } else if self.starts("*/") {
                depth -= 1;
                self.skip(2);
                if depth == 0 {
                    break;
                }
            } else {
                self.skip(1);
            }
        }
        self.is_first |= was_first;
        true
    }

    /// `#include <path>`: what is in the brackets is one piece.
    fn include(&mut self, c: u8) -> bool {
        let after = |t: &Token, text: &str| t.text == text;
        let is_include = self.lang.is_c()
            && c == b'<'
            && matches!(&self.tokens[..], [.., a, b] if after(a, "#") && (after(b, "include") || after(b, "include_next")));
        if is_include {
            self.at += 1;
            let start = self.at;
            while !matches!(self.peek(0), b'>' | b'\n' | 0) {
                self.at += 1;
            }
            self.push(Kind::Text, start, self.line);
            self.skip(1);
        }
        is_include
    }

    fn string(&mut self, c: u8) -> bool {
        match self.lang {
            Lang::Rust => self.rust_string(c),
            Lang::Python => self.python_string(c),
            Lang::Script if c == b'`' => {
                self.template();
                true
            }
            Lang::Script if c == b'/' => self.regex(),
            Lang::Java if self.starts("\"\"\"") => {
                self.quoted(3, "\"\"\"", true, true);
                true
            }
            Lang::Cpp if self.starts("R\"") => {
                let open = self.at + 2;
                let length = self.bytes[open..self.end].iter().take(17).position(|&b| b == b'(');
                let Some(length) = length else { return false };
                let close = alloc::format!("){}\"", self.source.get(open..open + length).unwrap_or(""));
                self.quoted(length + 3, &close, false, true);
                true
            }
            Lang::Asm | Lang::Linker if c == b'\'' => false,
            // The text of JSX: Don't.
            Lang::Script if c == b'\'' && self.at > 0 && is_word(self.bytes[self.at - 1]) => false,
            _ if c == b'"' || c == b'\'' => {
                self.quoted(1, if c == b'"' { "\"" } else { "'" }, true, false);
                true
            }
            _ => false,
        }
    }

    /// `open` bytes, then up to `close`. A string that has to end on its line does so even
    /// if the quote is missing: in JSX, an apostrophe is just text.
    fn quoted(&mut self, open: usize, close: &str, escapes: bool, many_lines: bool) {
        let (line, first, line_start) = (self.line, self.is_first, self.line_start);
        self.skip(open);
        let start = self.at;
        while self.at < self.end && !self.starts(close) {
            if !many_lines && self.peek(0) == b'\n' {
                break;
            }
            self.skip(if escapes && self.peek(0) == b'\\' { 2 } else { 1 });
        }
        self.is_first = first;
        self.push(Kind::Text, start, line);
        if let Some(token) = self.tokens.last_mut() {
            // Of where it starts: the string can have ended lines below.
            token.column = (start - open).saturating_sub(line_start) as u32;
        }
        if self.starts(close) {
            self.at += close.len();
        }
    }

    fn rust_string(&mut self, c: u8) -> bool {
        if c == b'\'' {
            // 'a' and '\n' are characters, 'a is a lifetime.
            let width = self.source.get(self.at + 1..).and_then(|s| s.chars().next()).map_or(1, char::len_utf8);
            if self.peek(1) == b'\\' || self.peek(1 + width) == b'\'' {
                self.quoted(1, "'", true, false);
            } else {
                let start = self.at;
                self.at += 1;
                while is_word(self.peek(0)) {
                    self.at += 1;
                }
                self.push(Kind::Other, start, self.line);
            }
            return true;
        }
        let prefix = ["br", "cr", "r", "b", "c", ""].iter().find(|p| self.starts(p)).map_or(0, |p| p.len());
        let hashes = self.bytes[self.at + prefix..self.end].iter().take_while(|&&b| b == b'#').count();
        let is_raw = prefix > 0 && self.bytes[self.at + prefix - 1] == b'r';
        if self.peek(prefix + hashes) != b'"' || (hashes > 0 && !is_raw) {
            if prefix == 1 && c == b'b' && self.peek(1) == b'\'' {
                self.quoted(2, "'", true, false);
                return true;
            }
            if c == b'r' && hashes == 1 && is_word(self.peek(2)) {
                self.at += 2; // r#type
            }
            return false;
        }
        let close = alloc::format!("\"{}", "#".repeat(hashes));
        self.quoted(prefix + hashes + 1, &close, !is_raw, true);
        true
    }

    fn python_string(&mut self, c: u8) -> bool {
        let prefix = (0..3).take_while(|&n| b"rRbBfFuUtT".contains(&self.peek(n))).count();
        let quote = self.peek(prefix);
        if (prefix == 0 && c != quote) || !matches!(quote, b'"' | b'\'') {
            return false;
        }
        let has_code = self.bytes[self.at..self.at + prefix].iter().any(|b| b"fFtT".contains(b));
        let is_long = self.peek(prefix + 1) == quote && self.peek(prefix + 2) == quote;
        let close = match (quote, is_long) {
            (b'"', true) => "\"\"\"",
            (b'"', false) => "\"",
            (_, true) => "'''",
            (_, false) => "'",
        };
        let (at, line, line_start) = (self.at, self.line, self.line_start);
        self.quoted(prefix + close.len(), close, true, is_long);
        if has_code {
            // Again, only for what is in the braces.
            let after = (self.at, self.line, self.line_start, self.is_first, self.end);
            (self.at, self.line, self.line_start, self.end) =
                (at + prefix + close.len(), line, line_start, self.at.saturating_sub(close.len()));
            while self.at < self.end {
                if self.starts("{{") {
                    self.skip(2);
                } else if self.peek(0) == b'{' {
                    self.skip(1);
                    self.is_first = false;
                    self.run(true);
                } else {
                    self.skip(1);
                }
            }
            (self.at, self.line, self.line_start, self.is_first, self.end) = after;
        }
        true
    }

    fn template(&mut self) {
        let start = self.at;
        self.skip(1);
        self.push(Kind::Text, start, self.line);
        while self.at < self.end && self.peek(0) != b'`' {
            if self.starts("${") {
                self.skip(2);
                self.is_first = false;
                self.run(true);
                self.skip(1);
            } else {
                self.skip(if self.peek(0) == b'\\' { 2 } else { 1 });
            }
        }
        self.skip(1);
        self.is_first = false;
    }

    /// A slash starts a regular expression where a value cannot have just ended.
    fn regex(&mut self) -> bool {
        let after_value = self.tokens.last().is_some_and(|t| match t.kind {
            Kind::Punct => matches!(t.text, ")" | "]" | "}" | "<"),
            Kind::Ident => !matches!(t.text, "return" | "typeof" | "case" | "in" | "of"),
            _ => true,
        });
        if after_value {
            return false;
        }
        let mut in_class = false;
        let mut ahead = 1;
        loop {
            match self.peek(ahead) {
                b'\n' | 0 => return false,
                b'\\' => ahead += 1,
                b'[' => in_class = true,
                b']' => in_class = false,
                b'/' if !in_class => break,
                _ => {}
            }
            ahead += 1;
        }
        let start = self.at;
        self.at = (start + ahead + 1).min(self.end);
        self.push(Kind::Other, start, self.line);
        true
    }
}
