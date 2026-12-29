// SPDX-License-Identifier: GPL-2.0-only
// Copyright (c) 2026 KekkoTech Softwares
//
// xref.rs — who uses what, across files and architectures. Runs on the host:
//
//     rustc --edition 2024 -O -o build/xref tools/xref.rs
//
// For freestanding Rust projects without Cargo. The crates are the files with
// `#![no_main]`, the architectures are the `--target`s in the makefiles.
// rust-analyzer does the hard part: it resolves every name, once per target, and
// writes a SCIP index. Added here is what it does not see: assembly, linker scripts
// and the bodies of macros.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs, thread};

const USAGE: &str = "\
usage: xref files [FILE]   what each file (or this one) uses, and who uses it
       xref who NAME       where NAME is defined, and who uses it
       xref calls NAME     what NAME uses
       xref list           every use, one per line, separated by tabs
NAME is a function, type, constant, field or macro: `with`, `Lock::with`, `arch::ticks`";

type Result<T> = std::result::Result<T, String>;

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Debug)]
struct Def {
    name: String,
    file: String,
    line: usize,
    /// The trait it implements a piece of: it is also called through that.
    of_trait: Option<String>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Debug)]
struct Use {
    from: String,
    file: String,
    line: usize,
    to: String,
    to_file: String,
    /// A `use`, or an `extern` declaration: ties two files, but runs nothing.
    is_import: bool,
}

/// What was found, and for which targets: a bit each.
#[derive(Default)]
struct Map {
    targets: Vec<String>,
    defs: BTreeMap<Def, u32>,
    uses: BTreeMap<Use, u32>,
}

// --- SCIP: protobuf, of which only the fields needed here ---

enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn varint(data: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = data.split_first().ok_or("SCIP index: cut short")?;
        *data = rest;
        value |= u64::from(byte & 0x7F) << shift;
        if byte < 0x80 {
            return Ok(value);
        }
    }
    Err("SCIP index: number too long".into())
}

fn fields(mut data: &[u8]) -> Result<Vec<(u64, Field<'_>)>> {
    let mut out = Vec::new();
    while !data.is_empty() {
        let key = varint(&mut data)?;
        let field = match key & 7 {
            0 => Field::Number(varint(&mut data)?),
            2 => {
                let size = varint(&mut data)? as usize;
                let (bytes, rest) = data.split_at_checked(size).ok_or("SCIP index: cut short")?;
                data = rest;
                Field::Bytes(bytes)
            }
            other => return Err(format!("SCIP index: unknown field type {other}")),
        };
        out.push((key >> 3, field));
    }
    Ok(out)
}

/// (first line, first column, last line, last column), from 0.
type Span = (usize, usize, usize, usize);

fn span(mut data: &[u8]) -> Result<Span> {
    let mut n = Vec::new();
    while !data.is_empty() {
        n.push(varint(&mut data)? as usize);
    }
    match n[..] {
        [line, from, to] => Ok((line, from, line, to)),
        [first, from, last, to] => Ok((first, from, last, to)),
        _ => Err("SCIP index: bad range".into()),
    }
}

struct Occurrence {
    symbol: String,
    at: Span,
    is_def: bool,
    /// Of a definition: all of it, attributes and body included.
    whole: Span,
}

struct Document {
    path: String,
    occurrences: Vec<Occurrence>,
    kinds: HashMap<String, u64>,
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn documents(index: &[u8]) -> Result<Vec<Document>> {
    let mut out = Vec::new();
    for (id, field) in fields(index)? {
        let (2, Field::Bytes(body)) = (id, field) else { continue };
        let mut doc = Document { path: String::new(), occurrences: vec![], kinds: HashMap::new() };
        for (id, field) in fields(body)? {
            match (id, field) {
                (1, Field::Bytes(path)) => doc.path = text(path),
                (2, Field::Bytes(body)) => {
                    let mut o = Occurrence {
                        symbol: String::new(), at: Span::default(), is_def: false, whole: Span::default(),
                    };
                    for field in fields(body)? {
                        match field {
                            (1, Field::Bytes(b)) => o.at = span(b)?,
                            (2, Field::Bytes(b)) => o.symbol = text(b),
                            (3, Field::Number(roles)) => o.is_def = roles & 1 != 0,
                            (7, Field::Bytes(b)) => o.whole = span(b)?,
                            _ => {}
                        }
                    }
                    if !o.symbol.starts_with("local ") {
                        doc.occurrences.push(o);
                    }
                }
                (3, Field::Bytes(body)) => {
                    let (mut symbol, mut kind) = (String::new(), 0);
                    for field in fields(body)? {
                        match field {
                            (1, Field::Bytes(b)) => symbol = text(b),
                            (5, Field::Number(n)) => kind = n,
                            _ => {}
                        }
                    }
                    doc.kinds.insert(symbol, kind);
                }
                _ => {}
            }
        }
        out.push(doc);
    }
    Ok(out)
}

/// `rust-analyzer cargo main 0.0.0 fat/impl#[Fat][Files]read().` is ("main", "fat/...").
fn split_symbol(symbol: &str) -> Option<(&str, &str)> {
    let mut parts = symbol.splitn(5, ' ').skip(2);
    let name = parts.next()?;
    Some((name, parts.nth(1)?))
}

/// `fat/impl#[Fat][Files]read().` is `fat::Fat::read`, of the trait `Files`.
fn readable(path: &str) -> (String, Option<String>) {
    let mut segments: Vec<String> = Vec::new();
    let mut of_trait = None;
    let mut word = String::new();
    let mut brackets = 0;
    let mut quoted = false;
    let mut depth = 0; // inside [] or ()
    for c in path.chars() {
        match c {
            '`' => quoted = !quoted,
            _ if quoted => word.push(c),
            '[' => depth += 1,
            '(' => depth += 1,
            ']' => {
                depth -= 1;
                let name = word.split('<').next().unwrap_or_default().to_string();
                let name = if name.is_empty() { word.clone() } else { name };
                word.clear();
                brackets += 1;
                if brackets == 1 { segments.push(name) } else { of_trait = Some(name) }
            }
            ')' => {
                depth -= 1;
            }
            _ if depth > 0 => word.push(c),
            '/' | '#' | '.' | ':' | '!' => {
                if c == '!' {
                    word.push('!');
                }
                if !word.is_empty() && !(word == "impl" && c == '#') {
                    segments.push(std::mem::take(&mut word));
                }
                word.clear();
            }
            _ => word.push(c),
        }
    }
    (segments.join("::"), of_trait)
}

/// The last name has to be the same, those before it only in the same order: `arch::ticks`
/// finds `arch::pit::ticks`, which is how the rest of the kernel calls it.
fn matches(name: &str, query: &str) -> bool {
    let mut names = name.split("::").collect::<Vec<_>>().into_iter().rev();
    let mut wanted = query.split("::").collect::<Vec<_>>().into_iter().rev();
    let (Some(last), Some(query_last)) = (names.next(), wanted.next()) else { return false };
    (last == query_last || last.strip_suffix('!') == Some(query_last))
        && wanted.all(|w| names.any(|n| n == w))
}

// --- What rust-analyzer does not see ---

/// For every line, whether it is inside something that starts and ends as told.
fn regions(source: &str, starts: impl Fn(&str) -> bool, ends: impl Fn(&str) -> bool) -> Vec<bool> {
    let mut inside = false;
    source
        .lines()
        .map(|line| {
            let line = line.split("//").next().unwrap_or_default().trim();
            inside |= starts(line);
            let was = inside;
            inside &= !ends(line);
            was
        })
        .collect()
}

fn after_visibility(line: &str) -> &str {
    match line.strip_prefix("pub") {
        Some(rest) if rest.starts_with('(') => rest.split_once(')').map_or(rest, |(_, r)| r).trim(),
        Some(rest) if rest.starts_with(' ') => rest.trim(),
        _ => line,
    }
}

fn import_lines(source: &str) -> Vec<bool> {
    regions(source, |l| after_visibility(l).starts_with("use "), |l| l.ends_with(';'))
}

fn extern_lines(source: &str) -> Vec<bool> {
    let opens = |l: &str| l.trim_start_matches("unsafe ").starts_with("extern ") && l.ends_with('{');
    regions(source, opens, |l| l == "}")
}

fn asm_lines(source: &str) -> Vec<bool> {
    regions(source, |l| l.starts_with("global_asm!("), |l| l.ends_with(");"))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The names in a line of assembly or of a linker script, and whether it defines them.
fn asm_names(line: &str) -> Vec<(&str, bool)> {
    let line = line.split("//").next().unwrap_or_default();
    if line.trim_start_matches([' ', '"']).starts_with(".glob") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find(is_word) {
        let tail = &rest[start..];
        let end = tail.find(|c| !is_word(c)).unwrap_or(tail.len());
        let after = tail[end..].trim_start();
        let defines = after.starts_with(':') || (after.starts_with('=') && !after.starts_with("=="));
        out.push((&tail[..end], defines));
        rest = &tail[end..];
    }
    out
}

/// Blanks out `/* */`, keeping the lines.
fn without_block_comments(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some((before, comment)) = rest.split_once("/*") {
        out.push_str(before);
        let (comment, after) = comment.split_once("*/").unwrap_or((comment, ""));
        out.extend(comment.chars().filter(|&c| c == '\n'));
        rest = after;
    }
    out + rest
}

/// The files that a line includes: `include_bytes!("font.cp437")`.
fn included(line: &str) -> Option<&str> {
    let line = line.split("//").next()?;
    let (_, rest) = line.split_once("include_str!(\"").or_else(|| line.split_once("include_bytes!(\""))?;
    rest.split_once('"').map(|(name, _)| name)
}

/// `$crate::console::kprint!(...)` is `console::kprint!`.
fn macro_paths(line: &str) -> Vec<String> {
    let line = line.split("//").next().unwrap_or_default();
    line.split("$crate::")
        .skip(1)
        .map(|rest| {
            let end = rest.find(|c| !is_word(c) && c != ':').unwrap_or(rest.len());
            let bang = if rest[end..].starts_with('!') { "!" } else { "" };
            format!("{}{bang}", rest[..end].trim_end_matches(':'))
        })
        .collect()
}

// --- From an index to the map ---

const VARIANT: u64 = 12;
const FIELD: u64 = 15;
const MACRO: u64 = 25;
const MODULE: u64 = 29;
const PARAMETER: u64 = 37;
const ALIAS: u64 = 55; // `impl` blocks too
const VARIABLE: u64 = 61;

struct Item {
    krate: String,
    name: String,
    file: String,
    line: usize,
    whole: Span,
    kind: u64,
    is_foreign: bool,
    is_exported: bool,
}

/// `files` are all those in the project; `read` gives what is in one.
fn add_target(map: &mut Map, bit: u32, index: &[u8], files: &[String], read: &impl Fn(&str) -> String) -> Result<()> {
    let docs = documents(index)?;
    let mut items: Vec<Item> = Vec::new();
    let mut by_symbol: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut by_path: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut crates_in: BTreeMap<PathBuf, HashSet<String>> = BTreeMap::new();
    let sources: HashMap<&str, String> = docs.iter().map(|d| (d.path.as_str(), read(&d.path))).collect();

    for doc in &docs {
        let source = &sources[doc.path.as_str()];
        let lines: Vec<&str> = source.lines().collect();
        let foreign = extern_lines(source);
        for o in doc.occurrences.iter().filter(|o| o.is_def) {
            let Some((krate, path)) = split_symbol(&o.symbol) else { continue };
            crates_in.entry(folder(&doc.path)).or_default().insert(krate.into());
            let kind = doc.kinds.get(&o.symbol).copied().unwrap_or(0);
            let (name, of_trait) = readable(path);
            if kind == MODULE || name.is_empty() {
                continue;
            }
            let head = lines.get(o.whole.0..=o.at.0).unwrap_or_default();
            by_symbol.entry(&o.symbol).or_default().push(items.len());
            by_path.entry(path).or_default().push(items.len());
            items.push(Item {
                krate: krate.into(),
                name: name.clone(),
                file: doc.path.clone(),
                line: o.at.0,
                whole: o.whole,
                kind,
                is_foreign: foreign.get(o.at.0) == Some(&true),
                is_exported: head.iter().any(|l| l.contains("no_mangle")),
            });
            *map.defs.entry(Def { name, file: doc.path.clone(), line: o.at.0 + 1, of_trait }).or_default() |= bit;
        }
    }

    let mut add = |from: &str, file: &str, line: usize, to: &str, to_file: &str, is_import: bool| {
        let (from, file) = (from.to_string(), file.to_string());
        let found = Use { from, file, line: line + 1, to: to.into(), to_file: to_file.into(), is_import };
        *map.uses.entry(found).or_default() |= bit;
    };

    for doc in &docs {
        let source = &sources[doc.path.as_str()];
        let imports = import_lines(source);
        let bodies: Vec<&Item> = items
            .iter()
            .filter(|i| i.file == doc.path)
            .filter(|i| ![VARIANT, FIELD, PARAMETER, ALIAS, VARIABLE].contains(&i.kind))
            .collect();
        let owner = |line: usize, column: usize| {
            bodies
                .iter()
                .filter(|i| (i.whole.0, i.whole.1) <= (line, column) && (line, column) < (i.whole.2, i.whole.3))
                .max_by_key(|i| (i.whole.0, i.whole.1))
                .map_or("", |i| i.name.as_str())
        };
        for o in doc.occurrences.iter().filter(|o| !o.is_def) {
            // A file shared by two crates is indexed in one of them only.
            let shared = || split_symbol(&o.symbol).filter(|(k, _)| !["core", "alloc", "std"].contains(k));
            let found = by_symbol.get(o.symbol.as_str()).or_else(|| by_path.get(shared()?.1));
            let Some(found) = found else { continue };
            let to = found.iter().map(|&i| &items[i]).find(|i| i.file == doc.path).unwrap_or(&items[found[0]]);
            let is_import = imports.get(o.at.0) == Some(&true);
            add(owner(o.at.0, o.at.1), &doc.path, o.at.0, &to.name, &to.file, is_import);
        }
        for (n, line) in source.lines().enumerate() {
            if let Some(name) = included(line) {
                let file = folder(&doc.path).join(name).to_string_lossy().into_owned();
                if files.contains(&file) {
                    add(owner(n, line.len() - line.trim_start().len()), &doc.path, n, name, &file, false);
                }
            }
        }
        for body in bodies.iter().filter(|i| i.kind == MACRO) {
            for (n, line) in source.lines().enumerate().take(body.whole.2 + 1).skip(body.whole.0) {
                for path in macro_paths(line) {
                    if let Some(to) = items.iter().find(|i| i.name == path) {
                        add(&body.name, &doc.path, n, &to.name, &to.file, false);
                    }
                }
            }
        }
    }

    // Assembly and linker scripts: in the folders of this target, and tied only to the
    // names that Rust exports to them or takes from them.
    let is_script = |f: &str| [".s", ".S", ".ld"].iter().any(|end| f.ends_with(end));
    let scripts = files.iter().filter(|f| is_script(f) && crates_in.contains_key(&folder(f)));
    let texts = scripts.map(|f| (f.clone(), without_block_comments(&read(f)))).chain(sources.iter().map(|(f, s)| {
        let inside = asm_lines(s);
        let only_asm = s.lines().zip(inside).map(|(l, asm)| if asm { l } else { "" });
        (f.to_string(), only_asm.collect::<Vec<_>>().join("\n"))
    }));
    for (file, source) in texts {
        let crates = &crates_in[&folder(&file)];
        for (n, line) in source.lines().enumerate() {
            for (word, defines) in asm_names(line) {
                let same = |i: &&Item| crates.contains(&i.krate) && i.name.rsplit("::").next() == Some(word);
                for item in items.iter().filter(same) {
                    if item.is_foreign && defines {
                        let def = Def { name: item.name.clone(), file: file.clone(), line: n + 1, of_trait: None };
                        *map.defs.entry(def).or_default() |= bit;
                        add("", &item.file, item.line, &item.name, &file, true);
                    } else if item.is_exported && !defines {
                        add("(assembly)", &file, n, &item.name, &item.file, false);
                    }
                }
            }
        }
    }
    Ok(())
}

fn folder(file: &str) -> PathBuf {
    Path::new(file).parent().unwrap_or(Path::new("")).to_path_buf()
}

// --- The project, and rust-analyzer on it ---

fn output(command: &mut Command) -> Result<String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command.output().map_err(|e| format!("{name}: {e}"))?;
    if !out.status.success() {
        return Err(format!("{name}: {}", text(&out.stderr).trim()));
    }
    Ok(text(&out.stdout))
}

/// What follows `flag` in the makefiles, once each.
fn flag_values(makefiles: &str, flag: &str) -> BTreeSet<String> {
    let words: Vec<&str> = makefiles.lines().filter(|l| !l.starts_with('#')).flat_map(str::split_whitespace).collect();
    words.windows(2).filter(|w| w[0] == flag && !w[1].contains('$')).map(|w| w[1].to_string()).collect()
}

/// Deletes its folder when it goes away.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn index(root: &Path, scratch: &Path, target: &str, edition: &str, roots: &[&String]) -> Result<Vec<u8>> {
    // rust-analyzer looks for the manifest above the folder it indexes. A link to that
    // folder lets it be found without writing anything in the project.
    let place = scratch.join(target);
    let link = place.join("src");
    let io = |e: std::io::Error| format!("{}: {e}", place.display());
    fs::create_dir_all(&place).map_err(io)?;
    std::os::unix::fs::symlink(root, &link).map_err(io)?;

    let sysroot = output(Command::new("rustc").args(["--print", "sysroot"]))?;
    let sysroot = sysroot.trim();
    let cfg = output(Command::new("rustc").args(["-O", "--print", "cfg", "--target", target]))?;
    let cfg: Vec<&str> = cfg.lines().collect();
    let crates: Vec<String> = roots
        .iter()
        .map(|file| {
            let name = Path::new(file).file_stem().unwrap_or_default().to_string_lossy();
            // Without a name, a version and a repository the symbols of a crate are left out.
            format!(
                r#"{{"display_name":{name:?},"version":"0.0.0","repository":"local","root_module":{:?},
                "edition":{edition:?},"target":{target:?},"cfg":{cfg:?},"deps":[],"is_workspace_member":true,
                "source":{{"include_dirs":[{link:?}],"exclude_dirs":[{:?},{:?}]}}}}"#,
                link.join(file), link.join("build"), link.join(".git"),
            )
        })
        .collect();
    let manifest = format!(
        r#"{{"sysroot":{sysroot:?},"sysroot_src":"{sysroot}/lib/rustlib/src/rust/library","crates":[{}]}}"#,
        crates.join(",")
    );
    fs::write(place.join("rust-project.json"), manifest).map_err(io)?;
    let mut command = Command::new("rust-analyzer");
    output(command.current_dir(&place).args(["scip", "src", "--output", "index.scip"]))
        .map_err(|e| format!("{e}\n(is it there? rustup component add rust-analyzer rust-src)"))?;
    fs::read(place.join("index.scip")).map_err(io)
}

fn analyse(root: &Path) -> Result<(Map, Vec<String>)> {
    let list = output(Command::new("git").current_dir(root).args(["ls-files", "-co", "--exclude-standard", "-z"]))?;
    let files: Vec<String> = list.split('\0').filter(|f| root.join(f).is_file()).map(String::from).collect();
    let read = |file: &str| fs::read(root.join(file)).map(|b| text(&b)).unwrap_or_default();

    let is_makefile = |f: &&String| f.ends_with("Makefile") || f.ends_with(".mk");
    let makefiles: String = files.iter().filter(is_makefile).map(|f| read(f) + "\n").collect();
    let targets: Vec<String> = flag_values(&makefiles, "--target").into_iter().collect();
    if targets.is_empty() {
        return Err("no `--target` in the makefiles".into());
    }
    let edition = flag_values(&makefiles, "--edition").pop_last().unwrap_or("2024".into());
    let is_root = |f: &&String| f.ends_with(".rs") && read(f).lines().any(|l| l == "#![no_main]");
    let roots: Vec<&String> = files.iter().filter(is_root).collect();
    if roots.is_empty() {
        return Err("no file with `#![no_main]`".into());
    }
    if root.join("rust-project.json").exists() {
        return Err("rust-project.json in the project would be used instead of ours: move it".into());
    }

    // The real path: on macOS the usual one goes through a link, and rust-analyzer then
    // takes every file for one outside the project.
    let temp = env::temp_dir().canonicalize().map_err(|e| e.to_string())?;
    let scratch = Scratch(temp.join(format!("xref-{}", std::process::id())));
    let indexes: Vec<Result<Vec<u8>>> = thread::scope(|s| {
        let (scratch, edition, roots) = (&scratch.0, &edition, &roots);
        let running: Vec<_> =
            targets.iter().map(|t| s.spawn(move || index(root, scratch, t, edition, roots))).collect();
        running.into_iter().map(|r| r.join().unwrap_or(Err("indexing failed".into()))).collect()
    });
    let mut map = Map::default();
    for (n, index) in indexes.into_iter().enumerate() {
        let index = index?;
        add_target(&mut map, 1 << n, &index, &files, &read)?;
    }
    map.targets = targets.iter().map(|t| t.split('-').next().unwrap_or(t).to_string()).collect();
    Ok((map, files))
}

// --- The answers ---

impl Map {
    /// Nothing if it holds for all targets, otherwise which.
    fn tag(&self, mask: u32) -> String {
        let named: Vec<&str> =
            self.targets.iter().enumerate().filter(|(n, _)| mask & 1 << n != 0).map(|(_, t)| t.as_str()).collect();
        if named.len() == self.targets.len() { String::new() } else { format!("  [{}]", named.join(", ")) }
    }

    fn files(&self, only: Option<&str>) -> String {
        // file -> file -> names
        let mut uses: BTreeMap<&str, BTreeMap<&str, (BTreeSet<&str>, u32)>> = BTreeMap::new();
        let mut users = uses.clone();
        for (u, mask) in self.uses.iter().filter(|(u, _)| u.file != u.to_file) {
            for (side, a, b) in [(&mut uses, &u.file, &u.to_file), (&mut users, &u.to_file, &u.file)] {
                let entry = side.entry(a).or_default().entry(b).or_default();
                entry.0.insert(u.to.as_str());
                entry.1 |= mask;
            }
        }
        let mut out = String::new();
        let all: BTreeSet<&str> = uses.keys().chain(users.keys()).copied().collect();
        for file in all.into_iter().filter(|f| only.is_none_or(|o| o == *f)) {
            out += &format!("{file}\n");
            for (title, side) in [("uses", &uses), ("used by", &users)] {
                for (other, (names, mask)) in side.get(file).into_iter().flatten() {
                    let tag = self.tag(*mask);
                    if only.is_none() {
                        out += &format!("  {title} {other}{tag}\n");
                    } else {
                        let names: Vec<&str> = names.iter().copied().collect();
                        out += &format!("  {title} {other}{tag}: {}\n", names.join(", "));
                    }
                }
            }
        }
        out
    }

    fn who(&self, query: &str) -> String {
        self.about(query, |u| (&u.to, &u.from))
    }

    fn calls(&self, query: &str) -> String {
        self.about(query, |u| (&u.from, &u.to))
    }

    /// `ends` gives, of a use, the end that is asked about and the one to show.
    fn about(&self, query: &str, ends: impl Fn(&Use) -> (&String, &String)) -> String {
        let mut names: BTreeMap<&str, Vec<(&Def, u32)>> = BTreeMap::new();
        for (def, mask) in self.defs.iter().filter(|(d, _)| matches(&d.name, query)) {
            names.entry(&def.name).or_default().push((def, *mask));
        }
        let mut out = String::new();
        for (name, defs) in names {
            out += &format!("{name}\n");
            for (def, mask) in &defs {
                out += &format!("  defined in {}:{}{}\n", def.file, def.line, self.tag(*mask));
            }
            // (who, file, targets) -> lines
            let mut found: BTreeMap<(&str, &str, u32), BTreeSet<usize>> = BTreeMap::new();
            for (u, mask) in self.uses.iter().filter(|(u, _)| !u.is_import && ends(u).0 == name) {
                found.entry((ends(u).1, &u.file, *mask)).or_default().insert(u.line);
            }
            for ((other, file, mask), lines) in &found {
                let other = if other.is_empty() { "(top level)" } else { other };
                let lines: Vec<String> = lines.iter().map(usize::to_string).collect();
                out += &format!("    {other}  {file}:{}{}\n", lines.join(","), self.tag(*mask));
            }
            if found.is_empty() {
                out += "    nothing found\n";
            }
            let traits: BTreeSet<&String> = defs.iter().filter_map(|(d, _)| d.of_trait.as_ref()).collect();
            for of_trait in traits {
                let last = name.rsplit("::").next().unwrap_or(name);
                out += &format!("    part of a trait: see also {of_trait}::{last}\n");
            }
        }
        out
    }
}

fn run(args: &[&str]) -> Result<String> {
    if !matches!(args, ["files" | "list"] | ["files" | "who" | "calls", _]) {
        return Err(USAGE.into());
    }
    let here = env::current_dir().map_err(|e| e.to_string())?;
    let root = PathBuf::from(output(Command::new("git").args(["rev-parse", "--show-toplevel"]))?.trim_end());
    let (map, files) = analyse(&root)?;
    let answer = match args {
        ["files"] => map.files(None),
        ["list"] => {
            let uses = map.uses.keys().filter(|u| !u.is_import);
            uses.map(|u| format!("{}\t{}\t{}\t{}\t{}\n", u.from, u.file, u.line, u.to, u.to_file)).collect()
        }
        ["files", file] => {
            // As typed from here, or from the root.
            let full = here.join(file).canonicalize().ok();
            let from_here = full.and_then(|f| Some(f.strip_prefix(root.canonicalize().ok()?).ok()?.to_str()?.to_string()));
            let file = from_here.filter(|f| files.contains(f)).unwrap_or(file.to_string());
            map.files(Some(&file))
        }
        ["who", name] => map.who(name),
        [_, name] => map.calls(name),
        _ => String::new(),
    };
    if answer.is_empty() { Err(format!("{}: not found", args.last().unwrap_or(&""))) } else { Ok(answer) }
}

fn main() -> ExitCode {
    use std::io::Write;
    let args: Vec<String> = env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(answer) => {
            // Not print!: it panics when the reader, such as `head`, leaves early.
            let _ = std::io::stdout().write_all(answer.as_bytes());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(readable("fat/impl#[Fat][Files]read()."), ("fat::Fat::read".into(), Some("Files".into())));
        assert_eq!(readable("lock/impl#[`Lock<T>`]with()."), ("lock::Lock::with".into(), None));
        assert_eq!(readable("console/kprint!"), ("console::kprint!".into(), None));
        assert!(matches("arch::pit::ticks", "arch::ticks"));
        assert!(matches("console::kprint!", "kprint"));
        assert!(!matches("arch::pit::ticks", "pit::arch::ticks"));
        assert!(!matches("arch::pit::ticks", "pit"));
    }

    /// A whole project, two targets: needs git, rustc and rust-analyzer.
    #[test]
    fn project() {
        let root = Scratch(env::temp_dir().join(format!("xref-test-{}", std::process::id())));
        let write = |file: &str, body: &str| {
            let path = root.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, body).unwrap();
        };
        write("Makefile", "A := --edition 2024 --target x86_64-unknown-none\nB := --target aarch64-unknown-none-softfloat\n");
        write("k/boot.s", "start:\n    call entry // not helper\nlabel:\n");
        write("k/other.rs", "pub fn helper() {}\npub struct S;\nimpl S {\n    pub fn go(&self) { helper() }\n}\n");
        write("k/main.rs", r#"#![no_std]
#![no_main]
mod other;
use other::S;
unsafe extern "C" {
    static label: u8;
}
macro_rules! say {
    () => { $crate::other::helper() };
}
#[unsafe(no_mangle)]
extern "C" fn entry() {
    S.go();
    say!();
    #[cfg(target_arch = "x86_64")]
    only();
    let _ = &raw const label;
}
#[cfg(target_arch = "x86_64")]
fn only() {}
"#);
        output(Command::new("git").arg("init").arg(&root.0)).unwrap();
        let (map, _) = analyse(&root.0).unwrap();
        assert_eq!(map.who("helper"), "other::helper\n  defined in k/other.rs:1\n    \
            other::S::go  k/other.rs:4\n    say!  k/main.rs:9\n");
        assert_eq!(map.who("entry"), "entry\n  defined in k/main.rs:12\n    (assembly)  k/boot.s:2\n");
        assert_eq!(map.who("only"), "only\n  defined in k/main.rs:20  [x86_64]\n    entry  k/main.rs:16  [x86_64]\n");
        assert_eq!(map.who("label"), "label\n  defined in k/boot.s:3\n  defined in k/main.rs:6\n    entry  k/main.rs:17\n");
        assert_eq!(map.files(Some("k/other.rs")), "k/other.rs\n  used by k/main.rs: \
            other::S, other::S::go, other::helper\n");
        assert_eq!(map.files(Some("k/boot.s")), "k/boot.s\n  uses k/main.rs: entry\n  used by k/main.rs: label\n");
    }
}
