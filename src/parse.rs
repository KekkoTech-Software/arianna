// SPDX-License-Identifier: GPL-2.0-only
// Copyright (c) 2026 KekkoTech Softwares
//
// parse.rs — what one file defines, imports and mentions. Not a parser of six
// languages: it recognises definitions by their shape, and takes every other name for
// a mention, that lib.rs ties to a definition or drops.

use crate::lex::{Kind, Lang, Token, lex};
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Function,
    Type,
    /// A constant or a global variable.
    Value,
    Macro,
    Label,
    /// A namespace, or an `impl`: gives a name to what is inside, and that is all.
    Scope { is_type: bool },
}

#[derive(Clone, Debug)]
pub struct Def {
    pub what: What,
    /// The modules, the types around it, its name.
    pub path: Vec<String>,
    pub line: u32,
    /// How many names of `path` come from where the file is.
    pub modules: usize,
    /// It belongs to a type: a call needs a value, or the name of the type.
    pub is_member: bool,
    /// Inside a function: only seen from there.
    pub is_nested: bool,
    /// Said to exist: the body is somewhere else.
    pub is_declaration: bool,
    /// Not visible from the other files.
    pub is_private: bool,
    /// Rust: assembly and C see it.
    pub is_exported: bool,
    pub of_trait: Option<String>,
    first: usize,
    last: usize,
    name_at: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Before {
    Nothing,
    /// `::`, or an import.
    Path,
    /// `.` or `->`
    Member,
}

#[derive(Clone, Debug)]
pub struct Mention {
    /// The names before it and its own, as written.
    pub path: Vec<String>,
    pub before: Before,
    /// What precedes the path is not a name: `f().x`.
    pub has_unknown_start: bool,
    pub is_call: bool,
    pub is_macro: bool,
    /// It has a name after it: `this::name`.
    pub is_scope: bool,
    pub is_import: bool,
    /// Assembly inside Rust.
    pub is_asm: bool,
    pub line: u32,
    /// Index in `defs`.
    pub owner: Option<usize>,
    /// The type it is inside of.
    pub inside: Option<String>,
}

#[derive(Default)]
pub struct Parsed {
    pub defs: Vec<Def>,
    pub mentions: Vec<Mention>,
    /// Name here -> what it stands for.
    pub aliases: BTreeMap<String, Vec<String>>,
    pub globs: Vec<Vec<String>>,
    /// Files named by path: #include, include_str!, import ... from "./x".
    pub includes: Vec<(String, u32)>,
    /// Rust: `#[path = "file"] mod name;`
    pub renamed: Vec<(String, String)>,
    pub default_export: Option<String>,
    /// Names that other modules see here: (name, what it stands for).
    pub reexports: Vec<(String, Vec<String>)>,
    /// Keys and labels of a function, that may have the name of something else.
    pub locals: BTreeSet<(Option<usize>, String)>,
    /// Its variables and parameters, and from which line: they hide what has the same name.
    pub variables: BTreeMap<(Option<usize>, String), u32>,
    /// (owner, variable or field) -> the types named in its declaration.
    pub hints: BTreeMap<(Option<usize>, String), Vec<String>>,
}

/// `src/net/mod.rs` is `src::net`, `src/net/tcp.rs` is `src::net::tcp`.
pub fn module_of(path: &str) -> Vec<String> {
    let mut parts: Vec<String> = path.split('/').map(String::from).collect();
    if let Some(name) = parts.pop() {
        let stem = name.split('.').next().unwrap_or_default();
        if !["mod", "main", "lib", "index", "__init__"].contains(&stem) {
            parts.push(stem.into());
        }
    }
    parts
}

/// The path of a file as seen from the folder of another one.
pub fn join(from: &str, relative: &str) -> String {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for part in relative.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

/// What the innermost brackets around a token are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Around {
    Items,
    Extern,
    Members,
    Enumerators,
    Code,
}

struct Parser<'a> {
    path: &'a str,
    lang: Lang,
    tokens: Vec<Token<'a>>,
    /// Of a bracket, where its pair is; of one without, itself.
    pair: Vec<usize>,
    depth: Vec<u32>,
    /// In a line of the C preprocessor.
    is_directive: Vec<bool>,
    around: BTreeMap<usize, Around>,
    /// Tokens that are not mentions.
    used: BTreeSet<usize>,
    out: Parsed,
}

pub fn parse(path: &str, lang: Lang, source: &str) -> Parsed {
    let tokens = lex(source, lang, 1);
    let count = tokens.len();
    let mut parser = Parser {
        path,
        lang,
        tokens,
        pair: (0..count).collect(),
        depth: vec![0; count],
        is_directive: vec![false; count],
        around: BTreeMap::new(),
        used: BTreeSet::new(),
        out: Parsed::default(),
    };
    parser.match_brackets();
    match lang {
        Lang::Python => parser.python(),
        Lang::Asm | Lang::Linker => parser.assembly(),
        _ => parser.with_braces(),
    }
    if path.ends_with("__init__.py") {
        parser.out.reexports = parser.out.aliases.iter().map(|(n, p)| (n.clone(), p.clone())).collect();
    }
    parser.name_all();
    parser.mentions();
    parser.out
}

fn is_name(text: &str) -> bool {
    // Words that look like the name of a function because of what follows them.
    !matches!(
        text,
        "if" | "for" | "while" | "switch" | "return" | "catch" | "sizeof" | "do" | "else" | "new" | "throw"
            | "typeof" | "await" | "case" | "synchronized" | "function" | "super" | "this" | "defined" | "alignof"
            | "decltype" | "static_assert" | "_Static_assert" | "__attribute__" | "alignas" | "delete" | "goto"
            | "int" | "char" | "void" | "long" | "short" | "unsigned" | "signed" | "float" | "double" | "bool"
            | "operator" | "struct" | "union" | "enum" | "class" | "typedef" | "extern" | "import" | "in" | "of"
            | "noexcept" | "throws" | "try" | "yield" | "asm" | "__asm__" | "with"
    )
}

fn starts_upper(text: &str) -> bool {
    text.chars().next().is_some_and(char::is_uppercase)
}

impl<'a> Parser<'a> {
    fn text(&self, i: usize) -> &'a str {
        match self.tokens.get(i) {
            // So that a string is never taken for code.
            Some(t) if t.kind == Kind::Text => "\"",
            Some(t) => t.text,
            None => "",
        }
    }

    fn before(&self, i: usize, back: usize) -> &'a str {
        i.checked_sub(back).map_or("", |i| self.text(i))
    }

    fn is_ident(&self, i: usize) -> bool {
        self.tokens.get(i).is_some_and(|t| t.kind == Kind::Ident)
    }

    fn string(&self, i: usize) -> Option<&'a str> {
        self.tokens.get(i).filter(|t| t.kind == Kind::Text).map(|t| t.text)
    }

    fn is_first(&self, i: usize) -> bool {
        self.tokens.get(i).is_some_and(|t| t.is_first)
    }

    fn line_end(&self, i: usize) -> usize {
        (i + 1..self.tokens.len()).find(|&j| self.is_first(j)).unwrap_or(self.tokens.len())
    }

    fn match_brackets(&mut self) {
        let mut open: Vec<usize> = Vec::new();
        // The branches of an #if each open the same brace: every one starts from the
        // brackets that were open at the #if.
        let mut branches: Vec<Vec<usize>> = Vec::new();
        let mut define: Option<(usize, Vec<usize>)> = None;
        for i in 0..self.tokens.len() {
            if define.as_ref().is_some_and(|d| d.0 == i) {
                open = define.take().map(|d| d.1).unwrap_or_default();
            }
            if self.lang.is_c() && self.text(i) == "#" && self.is_first(i) {
                let end = self.line_end(i);
                self.is_directive[i..end].fill(true);
                match self.text(i + 1) {
                    "if" | "ifdef" | "ifndef" => branches.push(open.clone()),
                    "else" | "elif" | "elifdef" => open = branches.last().cloned().unwrap_or(open),
                    "endif" => {
                        branches.pop();
                    }
                    "define" => define = Some((end, open.clone())),
                    _ => {}
                }
            }
            match self.text(i) {
                "(" | "[" | "{" => {
                    self.depth[i] = open.len() as u32;
                    open.push(i);
                    continue;
                }
                close @ (")" | "]" | "}") => {
                    let wanted = match close {
                        ")" => "(",
                        "]" => "[",
                        _ => "{",
                    };
                    if let Some(at) = open.iter().rposition(|&o| self.text(o) == wanted) {
                        self.pair[open[at]] = i;
                        self.pair[i] = open[at];
                        open.truncate(at);
                    }
                }
                _ => {}
            }
            self.depth[i] = open.len() as u32;
        }
    }

    /// Past `<...>`, if it starts here.
    fn skip_angles(&self, from: usize) -> usize {
        if self.text(from) != "<" {
            return from;
        }
        let mut depth = 0;
        let mut i = from;
        while i < self.tokens.len() {
            match self.text(i) {
                "<" => depth += 1,
                ">" => {
                    depth -= 1;
                    if depth == 0 {
                        return i + 1;
                    }
                }
                "(" | "[" | "{" => i = self.pair[i],
                ";" | ")" | "}" => break,
                _ => {}
            }
            i += 1;
        }
        from + 1
    }

    /// Where the braces of what starts here open, or where it ends without any.
    fn body(&self, from: usize) -> (Option<usize>, usize) {
        let mut i = from;
        while i < self.tokens.len() {
            match self.text(i) {
                "{" => return (Some(i), self.pair[i]),
                "(" | "[" => i = self.pair[i],
                ";" | "}" | ")" | "]" => return (None, i),
                _ => {}
            }
            i += 1;
        }
        (None, i.saturating_sub(1))
    }

    fn statement_end(&self, from: usize) -> usize {
        let mut i = from;
        while i < self.tokens.len() {
            let text = self.text(i);
            // TypeScript does not need the semicolon.
            if self.lang == Lang::Script && i > from && self.is_first(i) {
                let goes_on = |t: &str| {
                    matches!(t, "." | "?" | ":" | "+" | "-" | "*" | "/" | "|" | "&" | "=" | "=>" | "," | "==" | "!=" | "<" | "extends")
                };
                let is_member = text == "}" || text == ")" || text == "]";
                if !goes_on(text) && !goes_on(self.text(i - 1)) && !is_member {
                    return i - 1;
                }
            }
            match text {
                "(" | "[" | "{" => i = self.pair[i],
                ";" => return i,
                ")" | "]" | "}" => return i.saturating_sub(1),
                _ => {}
            }
            i += 1;
        }
        i.saturating_sub(1)
    }

    fn statement_start(&self, from: usize) -> usize {
        let mut i = from;
        while i > 0 && !matches!(self.text(i - 1), ";" | "{" | "}") && !self.is_directive[i - 1] {
            i -= 1;
        }
        i
    }

    fn says(&self, from: usize, to: usize, word: &str) -> bool {
        (from..to).any(|i| self.text(i) == word)
    }

    fn define(&mut self, what: What, name_at: usize, first: usize, last: usize) -> &mut Def {
        self.used.insert(name_at);
        let token = self.tokens[name_at];
        self.out.defs.push(Def {
            what,
            path: vec![token.text.to_string()],
            line: token.line,
            modules: 0,
            is_member: false,
            is_nested: false,
            is_declaration: false,
            is_private: false,
            is_exported: false,
            of_trait: None,
            first,
            last: last.max(first),
            name_at,
        });
        let last = self.out.defs.len() - 1;
        &mut self.out.defs[last]
    }

    fn with_braces(&mut self) {
        let mut open: Vec<(usize, Around)> = Vec::new();
        let mut i = 0;
        while i < self.tokens.len() {
            while open.last().is_some_and(|o| o.0 <= i) {
                open.pop();
            }
            let here = open.last().map_or(Around::Items, |o| o.1);
            if matches!(self.text(i), "(" | "[" | "{") {
                if self.pair[i] > i {
                    let around = self.around.get(&i).copied().unwrap_or(Around::Code);
                    open.push((self.pair[i], around));
                }
                i += 1;
                continue;
            }
            let next = match self.lang {
                Lang::Rust => self.rust_item(i, here),
                Lang::Script => self.script_item(i, here),
                Lang::Java => self.java_item(i, here),
                _ => self.c_item(i, here),
            };
            i = next.max(i + 1);
        }
    }

    // --- Rust ---

    /// Each of these gives where to go on from.
    fn rust_item(&mut self, i: usize, here: Around) -> usize {
        let next = i + 1;
        match self.text(i) {
            "fn" if self.is_ident(next) => {
                let (open, end) = self.body(next);
                let start = (i.saturating_sub(20)..i).rev().take_while(|&j| !matches!(self.text(j), ";" | "}" | "{"));
                let is_exported = { start }.any(|j| matches!(self.text(j), "no_mangle" | "export_name"));
                let def = self.define(What::Function, next, i, end);
                def.is_declaration = here == Around::Extern && open.is_none();
                def.is_exported = is_exported;
                next + 1
            }
            "struct" | "enum" | "trait" | "union" if self.is_ident(next) => {
                let (open, end) = self.body(next);
                self.define(What::Type, next, i, end);
                if let Some(open) = open {
                    self.around.insert(open, Around::Members);
                }
                next + 1
            }
            "type" if self.is_ident(next) => {
                let end = self.statement_end(next);
                self.define(What::Type, next, i, end);
                next + 1
            }
            "const" | "static" if self.before(i, 1) != "*" => {
                let name = if self.text(next) == "mut" { next + 1 } else { next };
                if self.text(name) == "_" {
                    return name + 1; // const _: () = assert!(...)
                }
                if self.is_ident(name) && self.text(name + 1) == ":" {
                    let end = self.statement_end(name);
                    self.define(What::Value, name, i, end).is_declaration = here == Around::Extern;
                    return name + 1;
                }
                next
            }
            "mod" if self.is_ident(next) => {
                self.used.insert(next);
                if self.text(next + 1) == "{" {
                    let end = self.pair[next + 1];
                    self.define(What::Scope { is_type: false }, next, i, end);
                    self.around.insert(next + 1, Around::Items);
                } else if self.before(i, 1) == "]" || self.before(i, 2) == "]" {
                    let attribute = self.pair[(1..=2).map(|b| i - b).find(|&j| self.text(j) == "]").unwrap_or(i)];
                    if self.text(attribute + 1) == "path"
                        && let Some(file) = self.string(attribute + 3)
                    {
                        self.out.renamed.push((join(self.path, file), self.text(next).into()));
                    }
                }
                next + 1
            }
            "macro_rules" if self.is_ident(i + 2) => {
                let end = self.pair.get(i + 3).copied().unwrap_or(i + 2);
                self.define(What::Macro, i + 2, i, end);
                i + 3
            }
            "extern" => {
                if self.text(next) == "\"" && self.text(next + 1) == "{" {
                    self.around.insert(next + 1, Around::Extern);
                }
                next
            }
            "impl" if matches!(self.before(i, 1), "" | "}" | ";" | "]" | "unsafe" | "{" | "default") => {
                self.rust_impl(i);
                next
            }
            "use" if matches!(self.before(i, 1), "" | "}" | ";" | "]" | "pub" | ")" | "{") => {
                let end = self.statement_end(next);
                let in_module = self.out.defs.iter().any(|d| {
                    d.what == What::Scope { is_type: false } && d.first < i && i < d.last
                });
                let known = self.out.aliases.clone();
                self.rust_use(next, end, &[], in_module);
                if matches!(self.before(i, 1), "pub" | ")") {
                    let new = self.out.aliases.iter().filter(|(name, path)| known.get(*name) != Some(*path));
                    self.out.reexports.extend(new.map(|(name, path)| (name.clone(), path.clone())));
                }
                end
            }
            "global_asm" | "naked_asm" if self.text(i + 2) == "(" => {
                self.inline_assembly(i + 2);
                i + 3
            }
            "include_str" | "include_bytes" | "include" if self.text(next) == "!" => {
                if let Some(file) = self.string(i + 3) {
                    self.out.includes.push((join(self.path, file), self.tokens[i].line));
                }
                next
            }
            _ => next,
        }
    }

    fn rust_impl(&mut self, i: usize) {
        let mut j = self.skip_angles(i + 1);
        let (mut name, mut of_trait) = (None, None);
        while j < self.tokens.len() {
            match self.text(j) {
                "{" | "where" | ";" => break,
                "for" => {
                    of_trait = name.take();
                    j += 1;
                    continue;
                }
                "<" => {
                    j = self.skip_angles(j);
                    continue;
                }
                "dyn" | "mut" | "const" => {}
                _ if self.is_ident(j) => name = Some(j),
                _ => {}
            }
            j += 1;
        }
        let (Some(open), end) = self.body(j) else { return };
        let Some(name) = name else { return };
        let of_trait = of_trait.map(|t| self.text(t).to_string());
        self.define(What::Scope { is_type: true }, name, i, end).of_trait = of_trait;
        self.used.remove(&name);
        self.around.insert(open, Around::Members);
    }

    /// `a::{b, c as d, e::*}`
    fn rust_use(&mut self, from: usize, to: usize, prefix: &[String], in_module: bool) {
        let mut path = prefix.to_vec();
        let mut i = from;
        let mut last = None;
        while i < to {
            match self.text(i) {
                "{" => {
                    let close = self.pair[i];
                    let mut start = i + 1;
                    let mut j = i + 1;
                    while j <= close {
                        if j == close || self.text(j) == "," {
                            if start < j {
                                self.rust_use(start, j, &path, in_module);
                            }
                            start = j + 1;
                        } else if self.text(j) == "{" {
                            j = self.pair[j];
                        }
                        j += 1;
                    }
                    return;
                }
                "*" => {
                    self.out.globs.push(path);
                    return;
                }
                "as" => {
                    self.used.insert(i + 1);
                    if let Some(last) = last {
                        self.import(self.text(i + 1), path, last);
                    }
                    return;
                }
                "self" if !prefix.is_empty() => {
                    last = Some(i);
                    self.used.insert(i);
                }
                word if self.is_ident(i) => {
                    self.used.insert(i);
                    last = Some(i);
                    match self.rust_root(word, in_module) {
                        Some(names) => path.extend(names),
                        None => path.push(word.into()),
                    }
                }
                _ => {}
            }
            i += 1;
        }
        if let (Some(name), Some(last)) = (path.last().cloned(), last) {
            self.import(&name, path, last);
        }
    }

    /// `crate`, `self` and `super` are places, not names.
    fn rust_root(&self, word: &str, in_module: bool) -> Option<Vec<String>> {
        let own = module_of(self.path);
        let folder = own.len().saturating_sub(1);
        match word {
            "crate" => Some(vec![]),
            "self" => Some(own),
            "super" if in_module => Some(own),
            "super" => Some(own[..folder].to_vec()),
            _ => None,
        }
    }

    fn import(&mut self, name: &str, path: Vec<String>, at: usize) {
        if name != "_" {
            self.out.aliases.insert(name.into(), path.clone());
        }
        self.out.mentions.push(Mention {
            path,
            before: Before::Path,
            has_unknown_start: false,
            is_call: false,
            is_macro: false,
            is_scope: false,
            is_import: true,
            is_asm: false,
            line: self.tokens[at].line,
            owner: None,
            inside: None,
        });
    }

    /// The strings of a global_asm!: labels, and the names they use.
    fn inline_assembly(&mut self, open: usize) {
        for i in open..self.pair[open] {
            let Some(text) = self.string(i) else { continue };
            let line = self.tokens[i].line;
            let words = lex(text, Lang::Asm, line);
            for (n, word) in words.iter().enumerate().filter(|(_, w)| w.kind == Kind::Ident) {
                let before = n.checked_sub(1).map_or("", |n| words[n].text);
                if before.starts_with("glob") {
                    continue;
                }
                if words.get(n + 1).is_some_and(|w| w.text == ":") {
                    let def = self.define(What::Label, i, i, i);
                    def.path = vec![word.text.into()];
                    def.line = word.line;
                } else {
                    self.out.mentions.push(asm_mention(word, None, true));
                }
            }
        }
    }

    // --- C and C++ ---

    fn c_item(&mut self, i: usize, here: Around) -> usize {
        let next = i + 1;
        let text = self.text(i);
        if text == "#" && self.is_first(i) {
            let end = self.line_end(i);
            if self.text(next) == "define" && self.is_ident(i + 2) {
                self.define(What::Macro, i + 2, i, end - 1);
            } else if self.text(next).starts_with("include")
                && let Some(file) = self.string(i + 2)
            {
                self.out.includes.push((file.into(), self.tokens[i].line));
            }
            return end;
        }
        if here == Around::Enumerators && self.is_ident(i) && matches!(self.before(i, 1), "{" | ",") {
            let mut end = i;
            while !matches!(self.text(end + 1), "," | "}" | "") {
                end = self.pair[end + 1].max(end + 1);
            }
            self.define(What::Value, i, i, end);
            return end + 1;
        }
        if !matches!(here, Around::Items | Around::Members) || !self.is_ident(i) {
            return next;
        }
        match text {
            "typedef" => {
                let end = self.statement_end(next);
                // int (*name)(int), or the last name there is.
                let pointer = (next..end).find(|&j| self.text(j) == "(" && self.text(j + 1) == "*" && self.is_ident(j + 2));
                let is_inside = |j: &usize| self.depth[*j] == self.depth[i];
                let last = (next..end).rev().filter(is_inside).find(|&j| self.is_ident(j));
                if let Some(name) = pointer.map(|p| p + 2).or(last) {
                    self.define(What::Type, name, i, end);
                }
                next
            }
            "extern" if self.text(next) == "\"" && self.text(next + 1) == "{" => {
                self.around.insert(next + 1, Around::Items);
                next + 1
            }
            "template" => self.skip_angles(next),
            "namespace" => {
                let (Some(open), end) = self.body(next) else { return self.statement_end(next) };
                for j in (next..open).filter(|&j| self.is_ident(j)).collect::<Vec<_>>() {
                    self.define(What::Scope { is_type: false }, j, i, end);
                }
                self.around.insert(open, Around::Items);
                open
            }
            "using" => {
                let end = self.statement_end(next);
                if self.text(next + 1) == "=" {
                    self.define(What::Type, next, i, end);
                }
                end
            }
            "struct" | "union" | "class" | "enum" => {
                let mut j = next;
                let mut name = None;
                while self.is_ident(j) && self.text(j) != "final" {
                    name = Some(j).filter(|&j| !matches!(self.text(j), "class" | "struct" | "__attribute__")).or(name);
                    j = if self.text(j + 1) == "(" { self.pair[j + 1] + 1 } else { j + 1 };
                }
                let after_name = self.skip_angles(j);
                if !matches!(self.text(after_name), "{" | ":" | "final") {
                    return next; // a use, or a forward declaration
                }
                let (Some(open), end) = self.body(after_name) else { return next };
                let around = if text == "enum" { Around::Enumerators } else { Around::Members };
                self.around.insert(open, around);
                if let Some(name) = name {
                    self.define(What::Type, name, i, end);
                }
                open
            }
            _ if self.text(next) == "(" && is_name(text) => self.c_function(i, here),
            _ if matches!(self.text(next), "=" | ";" | "[" | ",") => self.c_variable(i, here),
            _ => next,
        }
    }

    fn follows_a_type(&self, i: usize) -> bool {
        let before = self.before(i, 1);
        matches!(before, "*" | "&" | ">" | "]")
            || (i > 0
                && self.is_ident(i - 1)
                && !matches!(before, "return" | "goto" | "case" | "new" | "throw" | "else" | "struct" | "union" | "enum" | "class" | "package" | "import" | "in" | "await"))
    }

    fn is_name_of_type_around(&self, i: usize) -> bool {
        let around = self.out.defs.iter().rev().find(|d| d.what == What::Type && d.first < i && i < d.last);
        around.is_some_and(|d| self.text(d.name_at) == self.text(i))
    }

    fn c_function(&mut self, i: usize, here: Around) -> usize {
        let close = self.pair[i + 1];
        if close <= i + 1 {
            return i + 1;
        }
        let start = self.statement_start(i);
        if self.says(start, i, "=") {
            return i + 1;
        }
        // const, noexcept(...), override, -> type, __attribute__((...))
        let mut j = close + 1;
        let open = loop {
            match self.text(j) {
                "{" => break Some(j),
                ";" | "=" | "," => break None,
                "(" => j = self.pair[j],
                ":" => {
                    // The constructor sets its members: name(...) or name{...}, then the body.
                    let mut k = j + 1;
                    while k < self.tokens.len() {
                        let is_value = self.is_ident(k - 1) || self.text(k - 1) == ">";
                        match self.text(k) {
                            "{" if !is_value => break,
                            "{" | "(" => k = self.pair[k],
                            ";" => return i + 1,
                            _ => {}
                        }
                        k += 1;
                    }
                    break Some(k).filter(|&k| self.text(k) == "{");
                }
                "->" | "&" | "*" | "::" | "<" | ">" => {}
                "[" => j = self.pair[j],
                _ if self.is_ident(j) => {}
                _ => return i + 1,
            }
            j += 1;
        };
        let is_constructor = self.is_name_of_type_around(i) || matches!(self.before(i, 1), "::" | "~");
        if open.is_none() && !is_constructor && !self.follows_a_type(i) {
            return i + 1; // MODULE_LICENSE("GPL");
        }
        let end = open.map_or(j, |o| self.pair[o]);
        let is_static = self.says(start, i, "static");
        let mut names = vec![self.text(i).to_string()];
        let mut k = i;
        while self.before(k, 1) == "::" && k >= 2 && self.is_ident(k - 2) {
            k -= 2;
            names.insert(0, self.text(k).into());
        }
        let is_header = self.path.rsplit('.').next().is_some_and(|e| e.starts_with('h'));
        let def = self.define(What::Function, i, start, end);
        def.is_member = names.len() > 1;
        def.path = names;
        def.is_declaration = open.is_none();
        def.is_private = is_static && here == Around::Items && !is_header;
        open.unwrap_or(close)
    }

    fn c_variable(&mut self, i: usize, here: Around) -> usize {
        let start = self.statement_start(i);
        let is_static = self.says(start, i, "static");
        let after_body = self.before(i, 1) == "}" && self.text(i + 1) != ",";
        let is_known = self.used.contains(&i) // the name of a typedef
            || !is_name(self.text(i))
            || self.says(start, i, "=")
            || self.says(start, i, "typedef")
            || !(self.follows_a_type(i) || after_body)
            || (here == Around::Members && !is_static);
        if is_known {
            return i + 1;
        }
        let end = self.statement_end(i);
        let is_extern = self.says(start, i, "extern") && self.text(i + 1) != "=";
        let is_c = self.lang.is_c();
        let def = self.define(What::Value, i, start, end);
        def.is_declaration = is_extern;
        def.is_private = is_static && is_c && here == Around::Items;
        end
    }

    // --- Java ---

    fn java_item(&mut self, i: usize, here: Around) -> usize {
        let next = i + 1;
        let text = self.text(i);
        if !self.is_ident(i) {
            return next;
        }
        match text {
            "package" if self.is_first(i) => return self.statement_end(next),
            "import" if self.is_first(i) => {
                let end = self.statement_end(next);
                let from = if self.text(next) == "static" { next + 1 } else { next };
                let path: Vec<String> = (from..end).filter(|&j| self.is_ident(j)).map(|j| self.text(j).into()).collect();
                self.used.extend(next..end);
                if self.before(end, 1) == "*" {
                    self.out.globs.push(path);
                } else if let Some(name) = path.last().cloned() {
                    self.import(&name, path, i);
                }
                return end;
            }
            "class" | "interface" | "enum" | "record" if self.is_ident(next) && self.before(i, 1) != "." => {
                if let (Some(open), end) = self.body(next) {
                    self.define(What::Type, next, i, end);
                    self.around.insert(open, Around::Members);
                }
                return next + 1;
            }
            _ => {}
        }
        if here != Around::Members || !is_name(text) {
            return next;
        }
        if self.text(next) == "(" && (self.follows_a_type(i) || self.is_name_of_type_around(i)) {
            let close = self.pair[next];
            let mut j = close + 1;
            while self.is_ident(j) || matches!(self.text(j), "." | ",") {
                j += 1; // throws A, B
            }
            let open = Some(j).filter(|&j| self.text(j) == "{");
            if open.is_some() || self.text(j) == ";" {
                let start = self.statement_start(i);
                self.define(What::Function, i, start, open.map_or(j, |o| self.pair[o]));
                return close;
            }
        }
        if matches!(self.text(next), "=" | ";") { self.c_variable(i, here) } else { next }
    }

    // --- TypeScript and JavaScript ---

    fn script_item(&mut self, i: usize, here: Around) -> usize {
        let next = i + 1;
        let text = self.text(i);
        if !self.is_ident(i) || self.before(i, 1) == "." {
            return next;
        }
        let is_key = matches!(self.text(next), ":" | "," | ")" | "=");
        match text {
            "import" | "export" if self.is_first(i) || self.before(i, 1) == ";" => return self.script_import(i),
            "require" | "import" if self.text(next) == "(" => {
                if let Some(file) = self.string(i + 2) {
                    self.script_file(file, i);
                    // const x = require("./x"), const { a, b } = require("./x")
                    let from = self.script_module(file);
                    if self.before(i, 1) == "=" && i >= 2 {
                        if self.is_ident(i - 2) {
                            self.out.aliases.insert(self.text(i - 2).into(), from);
                        } else if self.text(i - 2) == "}" {
                            self.script_names(self.pair[i - 2], &from);
                        }
                    }
                }
            }
            "function" => {
                let name = if self.text(next) == "*" { next + 1 } else { next };
                if self.is_ident(name) {
                    let end = self.body(name).1;
                    self.define(What::Function, name, i, end);
                    return name + 1;
                }
            }
            "class" | "interface" | "enum" | "namespace" if self.is_ident(next) && !is_key => {
                if let (Some(open), end) = self.body(next) {
                    let is_space = text == "namespace";
                    let what = if is_space { What::Scope { is_type: false } } else { What::Type };
                    self.define(what, next, i, end);
                    let around = match text {
                        "namespace" => Around::Items,
                        "enum" => Around::Code,
                        _ => Around::Members,
                    };
                    self.around.insert(open, around);
                }
                return next + 1;
            }
            "type" if self.is_ident(next) && matches!(self.text(next + 1), "=" | "<") => {
                let end = self.statement_end(next);
                self.define(What::Type, next, i, end);
                return next + 1;
            }
            "const" | "let" | "var" if here == Around::Items && self.is_ident(next) && self.text(next) != "enum" => {
                let end = self.statement_end(next);
                self.define(What::Value, next, i, end);
                return next + 1;
            }
            _ if here == Around::Members => return self.script_member(i),
            _ => {}
        }
        next
    }

    fn script_member(&mut self, i: usize) -> usize {
        let before = self.before(i, 1);
        let is_start = self.is_first(i)
            || matches!(before, "{" | "}" | ";" | "*" | "#" | "public" | "private" | "protected" | "static" | "async"
                | "get" | "set" | "readonly" | "override" | "abstract");
        if !is_start {
            return i + 1;
        }
        let mut open = if self.text(i + 1) == "?" { i + 2 } else { i + 1 };
        open = self.skip_angles(open);
        if self.text(open) == "(" && is_name(self.text(i)) {
            let close = self.pair[open];
            let mut end = close;
            if self.text(close + 1) == "{" {
                end = self.pair[close + 1];
            } else if self.text(close + 1) == ":" {
                // The type of the result, then the body if there is one.
                let mut j = close + 2;
                while !matches!(self.text(j), "{" | ";" | "}" | "") && !(self.is_first(j)) {
                    j = self.pair[j].max(j) + 1;
                }
                end = if self.text(j) == "{" { self.pair[j] } else { j.saturating_sub(1) };
            }
            self.define(What::Function, i, i, end);
            return open;
        }
        if self.text(i + 1) == "=" {
            let end = self.statement_end(i);
            self.define(What::Function, i, i, end);
        }
        i + 1
    }

    /// `./x` as a path of names; "react" as it is, which matches nothing here.
    fn script_module(&self, file: &str) -> Vec<String> {
        if file.starts_with('.') { module_of(&join(self.path, file)) } else { vec![file.into()] }
    }

    fn script_file(&mut self, file: &str, at: usize) {
        if file.starts_with('.') {
            self.out.includes.push((join(self.path, file), self.tokens[at].line));
        }
    }

    /// `{ a, b as c, d: e }`
    fn script_names(&mut self, open: usize, from: &[String]) {
        for i in open + 1..self.pair[open] {
            let is_first_name = matches!(self.before(i, 1), "{" | "," | "type");
            if !self.is_ident(i) || !is_first_name || (self.text(i) == "type" && self.is_ident(i + 1)) {
                continue;
            }
            self.used.insert(i);
            let mut here = i;
            if matches!(self.text(i + 1), "as" | ":") {
                here = i + 2;
                self.used.extend([i + 1, here]);
            }
            let mut path = from.to_vec();
            path.push(self.text(i).into());
            self.import(self.text(here), path, i);
        }
    }

    fn script_import(&mut self, i: usize) -> usize {
        let next = i + 1;
        if self.text(i) == "export" && self.text(next) == "default" {
            let mut name = next + 1;
            while matches!(self.text(name), "async" | "function" | "class" | "abstract" | "*") {
                name += 1;
            }
            if self.is_ident(name) {
                self.out.default_export = Some(self.text(name).into());
            }
            return next + 1;
        }
        if self.text(i) == "import" && self.text(next) == "(" {
            return next;
        }
        // Where the name of the file is: after `from`, or at once.
        let mut j = next;
        while j < self.tokens.len() && self.string(j).is_none() {
            let is_part = self.is_ident(j) || matches!(self.text(j), "{" | "*" | "," | "$");
            if !is_part || (self.text(i) == "export" && !matches!(self.text(next), "{" | "*" | "type")) {
                return next;
            }
            j = self.pair[j].max(j) + 1;
        }
        let Some(file) = self.string(j) else { return next };
        if j != next && self.before(j, 1) != "from" {
            return next;
        }
        self.script_file(file, i);
        let from = self.script_module(file);
        let known = self.out.aliases.clone();
        let mut k = next;
        while k < j {
            match self.text(k) {
                "{" => {
                    self.script_names(k, &from);
                    k = self.pair[k];
                }
                "*" if self.text(k + 1) == "as" => {
                    self.out.aliases.insert(self.text(k + 2).into(), from.clone());
                    self.used.extend([k + 1, k + 2]);
                    k += 2;
                }
                "type" | "from" | "," | "*" => {}
                name if self.is_ident(k) => {
                    self.used.insert(k);
                    let mut path = from.clone();
                    path.push("default".into());
                    self.import(name, path, k);
                }
                _ => {}
            }
            k += 1;
        }
        if self.text(i) == "export" {
            // Seen from outside, not from here.
            for (name, path) in core::mem::replace(&mut self.out.aliases, known.clone()) {
                if known.get(&name) != Some(&path) {
                    self.out.reexports.push((name, path));
                }
            }
        }
        j + 1
    }

    // --- Python ---

    fn python(&mut self) {
        let starts: Vec<usize> =
            (0..self.tokens.len()).filter(|&i| self.is_first(i) && self.depth[i] == 0 && self.pair[i] >= i).collect();
        for (n, &first) in starts.iter().enumerate() {
            let column = self.tokens[first].column;
            let line_end = starts.get(n + 1).copied().unwrap_or(self.tokens.len());
            let keyword = if self.text(first) == "async" { first + 1 } else { first };
            match self.text(keyword) {
                word @ ("def" | "class") if self.is_ident(keyword + 1) => {
                    let after = starts[n + 1..].iter().find(|&&s| self.tokens[s].column <= column);
                    let end = after.copied().unwrap_or(self.tokens.len()) - 1;
                    let what = if word == "def" { What::Function } else { What::Type };
                    self.define(what, keyword + 1, first, end);
                }
                "import" => {
                    // import a.b as c, d
                    for part in self.split(first + 1, line_end) {
                        let names: Vec<usize> = part.filter(|&j| self.is_ident(j)).collect();
                        self.used.extend(names.iter().copied());
                        let texts: Vec<String> = names.iter().map(|&j| self.text(j).into()).collect();
                        match &texts[..] {
                            [path @ .., word, name] if word == "as" => self.import(name, path.to_vec(), first),
                            [top, ..] => {
                                self.out.aliases.insert(top.clone(), vec![top.clone()]);
                                self.import("_", texts, first);
                            }
                            [] => {}
                        }
                    }
                }
                "from" => self.python_from(first, line_end),
                _ if column == 0
                    && self.is_ident(first)
                    && matches!(self.text(first + 1), "=" | ":")
                    && !matches!(self.text(first), "else" | "try" | "finally") =>
                {
                    let known = self.out.defs.iter().any(|d| d.path[0] == self.text(first) && d.first < first && self.tokens[d.first].column == 0);
                    if !known {
                        self.define(What::Value, first, first, line_end - 1);
                    }
                }
                _ => {}
            }
        }
    }

    /// At the commas.
    fn split(&self, from: usize, to: usize) -> Vec<core::ops::Range<usize>> {
        let mut out = Vec::new();
        let mut start = from;
        for i in from..=to {
            if i == to || self.text(i) == "," {
                out.push(start..i);
                start = i + 1;
            }
        }
        out
    }

    /// `from ..a.b import c as d, e`
    fn python_from(&mut self, first: usize, end: usize) {
        let Some(import) = (first..end).find(|&j| self.text(j) == "import") else { return };
        let dots = (first + 1..import).take_while(|&j| self.text(j) == ".").count();
        let mut path = Vec::new();
        if dots > 0 {
            path = self.path.split('/').map(String::from).collect();
            path.truncate(path.len().saturating_sub(dots));
        }
        path.extend((first + 1..import).filter(|&j| self.is_ident(j)).map(|j| self.text(j).to_string()));
        self.used.extend(first..end);
        for part in self.split(import + 1, end) {
            let at = part.start;
            if self.says(part.start, part.end, "*") {
                self.out.globs.push(path.clone());
                continue;
            }
            let names: Vec<&str> = part.filter(|&j| self.is_ident(j)).map(|j| self.text(j)).collect();
            if let (Some(name), Some(here)) = (names.first(), names.last()) {
                let mut full = path.clone();
                full.push(name.to_string());
                self.import(here, full, at.min(end - 1));
            }
        }
    }

    // --- Assembly ---

    fn assembly(&mut self) {
        let sign = if self.lang == Lang::Linker { "=" } else { ":" };
        let is_label = |i: &usize| self.is_ident(*i) && self.text(i + 1) == sign && self.before(*i, 1) != ".";
        let labels: Vec<usize> = (0..self.tokens.len()).filter(is_label).collect();
        for (n, &label) in labels.iter().enumerate() {
            let next = labels.get(n + 1).copied().unwrap_or(self.tokens.len());
            let end = if self.lang == Lang::Linker { label } else { next - 1 };
            self.define(What::Label, label, label, end);
        }
        for i in 1..self.tokens.len() {
            if self.text(i - 1).starts_with("glob") || self.text(i - 1) == "extern" {
                self.used.insert(i);
            }
        }
    }

    // --- For all ---

    /// Gives each definition its full name: the file, then what it is inside of.
    fn name_all(&mut self) {
        let modules = module_of(self.path);
        self.out.defs.sort_by_key(|d| (d.first, core::cmp::Reverse(d.last), d.name_at));
        let mut around: Vec<usize> = Vec::new();
        for i in 0..self.out.defs.len() {
            let (first, last) = (self.out.defs[i].first, self.out.defs[i].last);
            while around.last().is_some_and(|&a| self.out.defs[a].last < last || self.out.defs[a].last < first) {
                around.pop();
            }
            let parent = around.last().map(|&a| &self.out.defs[a]);
            let mut path = parent.map_or(modules.clone(), |p| p.path.clone());
            let is_type = |d: &Def| matches!(d.what, What::Type | What::Scope { is_type: true });
            let is_value = matches!(self.out.defs[i].what, What::Function | What::Value);
            let in_type = parent.is_some_and(is_type) && is_value;
            // The values of a C enum are used without its name.
            let is_member = in_type && !(self.lang.is_c() && self.out.defs[i].what == What::Value);
            let is_nested = parent.is_some_and(|p| p.what == What::Function || p.is_nested);
            let of_trait = parent.and_then(|p| p.of_trait.clone());
            let def = &mut self.out.defs[i];
            path.append(&mut def.path);
            def.path = path;
            def.modules = modules.len();
            def.is_member |= is_member;
            def.is_nested = is_nested;
            def.of_trait = def.of_trait.take().or(of_trait);
            around.push(i);
        }
    }

    fn mentions(&mut self) {
        let count = self.tokens.len();
        let mut owner: Vec<Option<usize>> = vec![None; count];
        let mut inside: Vec<Option<usize>> = vec![None; count];
        // The defs are in order, those inside after those around.
        for (n, def) in self.out.defs.iter().enumerate() {
            let range = def.first..(def.last + 1).min(count);
            if !matches!(def.what, What::Scope { .. }) {
                owner[range.clone()].fill(Some(n));
            }
            if matches!(def.what, What::Type | What::Scope { is_type: true }) {
                inside[range].fill(Some(n));
            } else if def.is_member && self.lang == Lang::Cpp {
                inside[range].fill(Some(n)); // void Type::method() { }
            }
        }
        self.variables(&owner);
        for i in 0..count {
            if !self.is_ident(i) || self.used.contains(&i) {
                if self.is_ident(i) {
                    self.hint(i, owner[i]);
                }
                continue;
            }
            self.hint(i, owner[i]);
            if self.is_local(i) {
                self.out.locals.insert((owner[i], self.text(i).into()));
            }
            if self.lang.is_asm() {
                self.out.mentions.push(asm_mention(&self.tokens[i], owner[i], false));
                continue;
            }
            let mut path = vec![self.text(i).to_string()];
            let mut start = i;
            // Elsewhere -> is before the type of a result.
            let has_arrows = self.lang.is_c();
            let is_link = |t: &str| matches!(t, "::" | ".") || (t == "->" && has_arrows);
            while is_link(self.before(start, 1)) && start >= 2 {
                let mut name = start - 2;
                if self.text(name) == "?" && name > 0 {
                    name -= 1; // a?.b
                } else if self.text(name) == ">" && self.before(start, 1) == "::" {
                    name = self.before_angles(name); // Vec::<u8>::new, Lock<u8>::new
                }
                if !self.is_ident(name) {
                    break;
                }
                start = name;
                path.insert(0, self.text(start).into());
            }
            if self.lang == Lang::Rust {
                let is_module = |d: &Def| d.what == What::Scope { is_type: false } && d.first < i && i < d.last;
                let in_module = self.out.defs.iter().any(is_module);
                if path.len() > 1 && (self.text(start + 1) == "::")
                    && let Some(mut root) = self.rust_root(&path[0].clone(), in_module)
                {
                    root.extend(path.drain(1..));
                    path = root;
                }
            }
            let next = self.text(i + 1);
            let is_macro = self.lang == Lang::Rust && next == "!" && matches!(self.text(i + 2), "(" | "[" | "{");
            let is_call = next == "("
                || is_macro
                || (next == "::" && self.text(i + 2) == "<")
                || (next == "<" && self.text(self.skip_angles(i + 1)) == "(");
            let type_around = inside[i].map(|n| &self.out.defs[n]);
            self.out.mentions.push(Mention {
                path,
                before: match self.before(i, 1) {
                    "::" => Before::Path,
                    "." => Before::Member,
                    "->" if has_arrows => Before::Member,
                    _ => Before::Nothing,
                },
                has_unknown_start: is_link(self.before(start, 1)),
                is_call,
                is_macro,
                is_scope: next == "::" && self.is_ident(i + 2),
                is_import: false,
                is_asm: false,
                line: self.tokens[i].line,
                owner: owner[i],
                inside: type_around.and_then(|d| {
                    let back = if matches!(d.what, What::Function | What::Value) { 2 } else { 1 };
                    d.path.len().checked_sub(back).map(|n| d.path[n].clone())
                }),
            });
        }
    }

    /// The name before the `<` of this `>`.
    fn before_angles(&self, close: usize) -> usize {
        let mut depth = 0;
        let mut i = close;
        while i > 0 {
            match self.text(i) {
                ">" => depth += 1,
                "<" => depth -= 1,
                ";" | "{" | "}" => break,
                _ => {}
            }
            i -= 1;
            if depth == 0 {
                return if self.text(i) == "::" && i > 0 { i - 1 } else { i };
            }
        }
        close
    }

    /// Finds where Rust, TypeScript and Python give names to values.
    fn variables(&mut self, owner: &[Option<usize>]) {
        let count = self.tokens.len();
        let mut found: Vec<core::ops::Range<usize>> = Vec::new();
        let until = |from: usize, stops: &[&str]| {
            let end = (from..count.min(from + 200)).find(|&j| stops.contains(&self.text(j)));
            from..end.unwrap_or(from)
        };
        if matches!(self.lang, Lang::Rust | Lang::Script | Lang::Python) {
            for def in self.out.defs.iter().filter(|d| d.what == What::Function) {
                let open = self.skip_angles(def.name_at + 1);
                if self.text(open) == "(" {
                    found.push(open..self.pair[open]);
                }
            }
        }
        for i in 0..count {
            match (self.lang, self.text(i)) {
                (Lang::Rust, "let") => found.push(until(i, &["=", ";"])),
                (Lang::Rust | Lang::Python, "for") => found.push(until(i, &["in", "{", ";", ":"])),
                (Lang::Rust, "|") if matches!(self.before(i, 1), "(" | "," | "=" | "move" | "{" | "=>" | "return" | ":") => {
                    found.push(until(i + 1, &["|"]));
                }
                (Lang::Rust, "=>") => {
                    // The pattern of a `match`.
                    let mut start = i;
                    while start > 0 && !matches!(self.text(start - 1), "," | "{" | "}" | ";" | "=>") {
                        start = self.pair[start - 1].min(start - 1);
                    }
                    found.push(start..i);
                }
                (Lang::Script, "const" | "let" | "var") if owner[i].is_some() => {
                    found.push(until(i, &["=", ";", "of", "in"]));
                }
                (Lang::Script, "=>") if self.before(i, 1) == ")" => found.push(self.pair[i - 1]..i),
                (Lang::Script, "=>") if i > 0 => found.push(i - 1..i),
                (Lang::Python, "as") if !self.used.contains(&i) => found.push(i..i + 2),
                (Lang::Python, "lambda") => found.push(until(i, &[":"])),
                (Lang::Python, "=") if owner[i].is_some() => {
                    // a, b = ...
                    let mut start = i;
                    while start > 0 && !self.is_first(start) && self.depth[start] == self.depth[i] {
                        start -= 1;
                    }
                    if self.depth[i] == 0 {
                        found.push(start..i);
                    }
                }
                _ => {}
            }
        }
        for i in found.into_iter().flatten() {
            let is_name = self.is_ident(i)
                && !self.used.contains(&i)
                && !matches!(self.before(i, 1), "." | "::")
                && !matches!(self.text(i + 1), "(" | "::" | "." | "!" | "{")
                // In Rust a name in capitals is a constant or a type, also in a pattern.
                && !(self.lang == Lang::Rust && starts_upper(self.text(i)));
            // After the colon of a parameter there is its type.
            let is_type = self.before(i, 1) == ":" && self.lang != Lang::Rust;
            if is_name && !is_type {
                let line = self.tokens[i].line;
                let first = self.out.variables.entry((owner[i], self.text(i).into())).or_insert(line);
                *first = line.min(*first);
            }
        }
    }

    fn is_local(&self, i: usize) -> bool {
        let (before, next) = (self.before(i, 1), self.text(i + 1));
        if matches!(before, "." | "::" | "->") {
            return false;
        }
        match self.lang {
            Lang::Rust | Lang::Script => next == ":",
            Lang::Python => matches!(next, ":" | "="),
            Lang::C | Lang::Cpp | Lang::Java => {
                let is_pointer = before == "*" && (self.before(i, 2) == "*" || (i >= 2 && self.is_ident(i - 2)));
                matches!(next, "=" | ";" | "," | ")" | "[" | ":")
                    && (is_pointer || (self.follows_a_type(i) && !matches!(before, "*" | "&")))
            }
            _ => false,
        }
    }

    /// Notes the types in the declaration of a variable, a parameter or a field.
    fn hint(&mut self, i: usize, owner: Option<usize>) {
        let next = self.text(i + 1);
        let mut types: Vec<String> = Vec::new();
        if next == ":" && !self.lang.is_c() && self.lang != Lang::Java {
            let end = (i + 2..self.tokens.len().min(i + 16))
                .find(|&j| matches!(self.text(j), "," | ";" | ")" | "=" | "{" | "}" | "|"));
            types.extend((i + 2..end.unwrap_or(i + 2)).filter(|&j| self.is_ident(j)).map(|j| self.text(j).into()));
        } else if (self.lang.is_c() || self.lang == Lang::Java) && matches!(next, "=" | ";" | "," | ")" | "[" | "(" | "{" | ":") {
            let mut j = i;
            while matches!(self.before(j, 1), "*" | "&") || self.before(j, 1) == "const" {
                j -= 1;
            }
            if self.before(j, 1) == ">" {
                let mut depth = 0;
                while j > 0 {
                    j -= 1;
                    match self.text(j) {
                        ">" => depth += 1,
                        "<" => depth -= 1,
                        ";" | "{" | "}" => break,
                        _ if self.is_ident(j) => types.push(self.text(j).into()),
                        _ => {}
                    }
                    if depth == 0 {
                        break;
                    }
                }
            }
            if j > 0 && self.is_ident(j - 1) && is_name(self.text(j - 1)) && self.follows_a_type(j) {
                types.push(self.text(j - 1).into());
            }
        }
        if next == "=" && (types.is_empty() || types.iter().any(|t| t == "auto" || t == "var")) {
            let mut j = i + 2;
            while matches!(self.text(j), "new" | "await" | "&" | "mut") {
                j += 1;
            }
            // The type is the last name in capitals before the call: a::Type::new(
            while self.is_ident(j) {
                if starts_upper(self.text(j)) {
                    types.push(self.text(j).into());
                }
                if !matches!(self.text(j + 1), "::" | ".") {
                    break;
                }
                j += 2;
            }
        }
        if !types.is_empty() {
            self.out.hints.entry((owner, self.text(i).into())).or_default().append(&mut types);
        }
    }
}

fn asm_mention(token: &Token, owner: Option<usize>, is_asm: bool) -> Mention {
    Mention {
        path: vec![token.text.into()],
        before: Before::Nothing,
        has_unknown_start: false,
        is_call: false,
        is_macro: false,
        is_scope: false,
        is_import: false,
        is_asm,
        line: token.line,
        owner,
        inside: None,
    }
}
