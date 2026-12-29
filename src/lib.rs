// SPDX-License-Identifier: GPL-2.0-only
// Copyright (c) 2026 KekkoTech Softwares
//
// lib.rs — ties what each file mentions to what the project defines, and answers.
//
// It only needs `alloc`: files come in as text and answers go out as text, so it runs on
// any system that can call it, K-ernel included.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod lex;
mod parse;

pub use lex::Lang;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use parse::{Before, Def, Mention, Parsed, What, module_of};

struct File {
    path: String,
    lang: Lang,
    parsed: Parsed,
    /// Of its definition number n, the number in the project.
    first_def: usize,
    /// Every name in it.
    words: BTreeSet<String>,
    /// Of a variable, the first owner that says its type.
    hinted: BTreeMap<String, Option<usize>>,
    /// C: the files it includes, and those they include.
    reach: BTreeSet<usize>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
struct Use {
    to: usize,
    from: Option<usize>,
    file: usize,
    line: u32,
    is_import: bool,
    /// The type of the value is not known: only the name is the same.
    is_guess: bool,
}

pub struct Project {
    files: Vec<File>,
    /// (file, definition)
    defs: Vec<(usize, Def)>,
    uses: BTreeSet<Use>,
    /// One file names another.
    includes: BTreeSet<(usize, usize)>,
}

/// What the whole project defines.
struct Seen<'a> {
    /// By their last name.
    defs: BTreeMap<&'a str, Vec<usize>>,
    /// The module it is seen from, and what it stands for.
    reexports: BTreeMap<&'a str, Vec<(Vec<String>, &'a Vec<String>)>>,
    /// The files by the last name of their module, and the modules by file.
    files: BTreeMap<&'a str, Vec<usize>>,
    modules: &'a [Vec<String>],
}

/// How many names of `path` are skipped to find those of `query` in it, in order; the last
/// has to be the same. `arch::ticks` is in `arch::pit::ticks`, and skips one.
fn distance(path: &[String], query: &[String]) -> Option<usize> {
    let (last, before) = query.split_last()?;
    let (name, mut rest) = path.split_last()?;
    if name != last {
        return None;
    }
    let mut skipped = 0;
    for wanted in before.iter().rev() {
        let at = rest.iter().rposition(|n| n == wanted)?;
        skipped += rest.len() - 1 - at;
        rest = &rest[..at];
    }
    Some(skipped)
}

/// Whether a file with this name is of any use to `Project::new`.
pub fn is_read(path: &str) -> bool {
    Lang::of(path).is_some() || path.rsplit('/').next() == Some("Cargo.toml")
}

/// The name of the crate in a Cargo.toml, as the code writes it: that of the library or,
/// if it has none of its own, that of the package.
fn crate_name(manifest: &str) -> Option<String> {
    let name_in = |section: &str| {
        let lines = manifest.lines().map(str::trim).skip_while(|l| *l != section).skip(1);
        let line = lines.take_while(|l| !l.starts_with('[')).find(|l| {
            l.strip_prefix("name").is_some_and(|rest| rest.trim_start().starts_with('='))
        })?;
        Some(line.split('"').nth(1)?.replace('-', "_"))
    };
    name_in("[lib]").or_else(|| name_in("[package]"))
}

/// Languages that can call each other by name.
fn is_family(a: Lang, b: Lang) -> bool {
    a == b || (a.is_c() && b.is_c()) || (a.is_asm() && b.is_asm())
}

impl Project {
    /// `files` are (path, text), the path from the root of the project with `/`. Those in a
    /// language it does not know are ignored.
    pub fn new<P: AsRef<str>, T: AsRef<str>>(files: &[(P, T)]) -> Project {
        let mut project =
            Project { files: Vec::new(), defs: Vec::new(), uses: BTreeSet::new(), includes: BTreeSet::new() };
        let mut crates: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (path, text) in files {
            let path = path.as_ref();
            if path.rsplit('/').next() == Some("Cargo.toml")
                && let Some(name) = crate_name(text.as_ref())
            {
                crates.insert(name, module_of(&parse::join(path, "src/lib.rs")));
            }
            let Some(lang) = Lang::of(path) else { continue };
            let parsed = parse::parse(path, lang, text.as_ref());
            let words = parsed.mentions.iter().filter_map(|m| m.path.last().cloned()).collect();
            // Backwards, so that the first one stays.
            let hinted = parsed.hints.keys().rev().map(|(owner, name)| (name.clone(), *owner)).collect();
            let reach = BTreeSet::new();
            project.files.push(File { path: path.into(), lang, parsed, first_def: 0, words, hinted, reach });
        }
        project.files.sort_by(|a, b| a.path.cmp(&b.path));
        project.rename_modules();
        project.name_defaults();
        project.name_crates(&crates);
        for (n, file) in project.files.iter_mut().enumerate() {
            file.first_def = project.defs.len();
            project.defs.extend(file.parsed.defs.iter().map(|d| (n, d.clone())));
        }
        project.follow_includes();
        project.resolve();
        project
    }

    /// `#[path = "paging.rs"] mod entry;`: inside, the module is `entry`.
    fn rename_modules(&mut self) {
        let renamed: Vec<(String, String)> =
            self.files.iter().flat_map(|f| f.parsed.renamed.iter().cloned()).collect();
        for (path, name) in renamed {
            let Some(file) = self.files.iter_mut().find(|f| f.path == path) else { continue };
            if path.ends_with("/mod.rs") {
                continue; // its name is that of the folder
            }
            for def in &mut file.parsed.defs {
                if let Some(module) = def.modules.checked_sub(1).and_then(|m| def.path.get_mut(m)) {
                    *module = name.clone();
                }
            }
        }
    }

    /// `import Name from "./x"`: what it is called there.
    fn name_defaults(&mut self) {
        let mut names: BTreeMap<Vec<String>, String> = BTreeMap::new();
        for file in &mut self.files {
            if let Some(name) = file.parsed.default_export.take() {
                names.insert(module_of(&file.path), name);
            }
        }
        for parsed in self.files.iter_mut().map(|f| &mut f.parsed) {
            let imports = parsed.mentions.iter_mut().filter(|m| m.is_import).map(|m| &mut m.path);
            let others = parsed.aliases.values_mut().chain(parsed.reexports.iter_mut().map(|r| &mut r.1));
            for path in imports.chain(others) {
                if let Some((last, module)) = path.split_last_mut()
                    && last == "default"
                    && let Some(name) = names.get(&*module)
                {
                    *last = name.clone();
                }
            }
        }
    }

    /// `use other_crate::x` is what is in the folder of that crate.
    fn name_crates(&mut self, crates: &BTreeMap<String, Vec<String>>) {
        for file in self.files.iter_mut().filter(|f| f.lang == Lang::Rust) {
            let parsed = &mut file.parsed;
            let mentions = parsed.mentions.iter_mut().filter(|m| m.is_import || m.path.len() > 1).map(|m| &mut m.path);
            let others = parsed.aliases.values_mut().chain(parsed.reexports.iter_mut().map(|r| &mut r.1));
            for path in mentions.chain(others).chain(&mut parsed.globs) {
                if let Some(folder) = path.first().and_then(|first| crates.get(first)) {
                    path.splice(..1, folder.iter().cloned());
                }
            }
        }
    }

    fn find_file(&self, by_name: &BTreeMap<&str, Vec<usize>>, from: &File, wanted: &str) -> Option<usize> {
        let exact = |path: &str| self.files.binary_search_by(|f| f.path.as_str().cmp(path)).ok();
        if from.lang.is_c() {
            // As the compiler does, next to the file; then anywhere, since the -I are not known.
            return exact(&parse::join(&from.path, wanted)).or_else(|| {
                let end = format!("/{}", wanted.trim_start_matches("../"));
                let name = wanted.rsplit('/').next()?;
                let found = by_name.get(name)?.iter().copied();
                found.filter(|&f| format!("/{}", self.files[f].path).ends_with(&end)).min_by_key(|&f| self.files[f].path.len())
            });
        }
        if from.lang == Lang::Script {
            // import "./x.js" also finds x.ts
            let stem = wanted.strip_suffix(".js").or(wanted.strip_suffix(".jsx")).unwrap_or(wanted);
            let ends = ["", ".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mts", ".mjs", ".cjs", "/index.ts", "/index.tsx", "/index.js"];
            return exact(wanted).or_else(|| ends.iter().find_map(|end| exact(&format!("{stem}{end}"))));
        }
        exact(wanted)
    }

    fn follow_includes(&mut self) {
        let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (n, file) in self.files.iter().enumerate() {
            by_name.entry(file.path.rsplit('/').next().unwrap_or_default()).or_default().push(n);
        }
        let mut direct: Vec<Vec<usize>> = Vec::new();
        for file in &self.files {
            let wanted = file.parsed.includes.iter();
            direct.push(wanted.filter_map(|(w, _)| self.find_file(&by_name, file, w)).collect());
        }
        for (n, found) in direct.iter().enumerate() {
            self.includes.extend(found.iter().filter(|&&f| f != n).map(|&f| (n, f)));
            if self.files[n].lang.is_c() {
                let mut reach = BTreeSet::new();
                let mut left = found.clone();
                while let Some(f) = left.pop() {
                    if reach.insert(f) {
                        left.extend(&direct[f]);
                    }
                }
                self.files[n].reach = reach;
            }
        }
    }

    /// The definitions that `path` names, also through a `pub use`, and how far they are.
    fn named(&self, seen: &Seen, path: &[String], left: u32) -> Vec<(usize, usize)> {
        let Some(name) = path.last() else { return Vec::new() };
        let all = seen.defs.get(name.as_str()).into_iter().flatten();
        let mut found: Vec<(usize, usize)> =
            all.filter_map(|&d| Some((d, distance(&self.defs[d].1.path, path)?))).collect();
        if left > 0 {
            for (module, to) in seen.reexports.get(name.as_str()).into_iter().flatten() {
                let mut full = module.clone();
                full.push(name.clone());
                if let Some(far) = distance(&full, path)
                    && path.len() > 1
                    && *to != path
                {
                    let mut behind = self.named(seen, to, left - 1);
                    let least = behind.iter().map(|b| b.1).min();
                    behind.retain(|b| Some(b.1) == least);
                    let behind: Vec<usize> = behind.into_iter().map(|b| b.0).collect();
                    found.extend(self.closest(behind, module).into_iter().map(|d| (d, far)));
                }
            }
        }
        found
    }

    /// Of definitions that are equally good, those whose path starts most like `module`.
    fn closest(&self, found: Vec<usize>, module: &[String]) -> Vec<usize> {
        let same = |d: usize| self.defs[d].1.path.iter().zip(module).take_while(|(a, b)| a == b).count();
        let most = found.iter().map(|&d| same(d)).max();
        found.into_iter().filter(|&d| Some(same(d)) == most).collect()
    }

    fn resolve(&mut self) {
        let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (n, (_, def)) in self.defs.iter().enumerate() {
            if !matches!(def.what, What::Scope { .. })
                && let Some(name) = def.path.last()
            {
                by_name.entry(name).or_default().push(n);
            }
        }
        let mut reexports: BTreeMap<&str, Vec<(Vec<String>, &Vec<String>)>> = BTreeMap::new();
        for file in &self.files {
            for (name, to) in &file.parsed.reexports {
                reexports.entry(name).or_default().push((module_of(&file.path), to));
            }
        }
        let modules: Vec<Vec<String>> = self.files.iter().map(|f| module_of(&f.path)).collect();
        let mut files_named: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (n, module) in modules.iter().enumerate() {
            if let Some(name) = module.last() {
                files_named.entry(name).or_default().push(n);
            }
        }
        let seen = Seen { defs: by_name, reexports, files: files_named, modules: &modules };
        let mut uses = BTreeSet::new();
        let mut includes = BTreeSet::new();
        for (n, file) in self.files.iter().enumerate() {
            for mention in &file.parsed.mentions {
                let from = mention.owner.map(|o| file.first_def + o);
                let (found, is_guess) = self.find(&seen, n, mention, &modules[n]);
                if found.is_empty() && mention.is_import && matches!(file.lang, Lang::Python | Lang::Java) {
                    // A module, not something in it.
                    let same = mention.path.last().and_then(|name| seen.files.get(name.as_str()));
                    let same = same.into_iter().flatten().filter(|&&f| self.files[f].lang == file.lang);
                    let near = nearest(same.filter_map(|&f| Some((f, distance(&modules[f], &mention.path)?))));
                    includes.extend(near.into_iter().filter(|&f| f != n).map(|f| (n, f)));
                }
                for to in found.into_iter().filter(|&to| Some(to) != from || mention.is_call) {
                    let (line, is_import) = (mention.line, mention.is_import);
                    uses.insert(Use { to, from, file: n, line, is_import, is_guess });
                }
            }
        }
        self.uses = uses;
        self.includes.append(&mut includes);
    }

    /// The definitions a mention can be about, and whether it is a guess.
    fn find(&self, seen: &Seen, file: usize, m: &Mention, module: &[String]) -> (Vec<usize>, bool) {
        let here = &self.files[file];
        let (parsed, lang) = (&here.parsed, here.lang);
        let mut path = m.path.clone();
        let mut alias_of = None;
        if !m.is_import
            && !m.has_unknown_start
            && let Some(first) = path.first()
            && let Some(full) = parsed.aliases.get(first)
        {
            alias_of = Some(full);
            path.splice(..1, full.iter().cloned());
        }
        let Some(name) = path.last() else { return (Vec::new(), false) };
        let none = Vec::new();
        let by_name = &seen.defs;
        let all = by_name.get(name.as_str()).unwrap_or(&none);

        if lang.is_asm() || m.is_asm {
            return (self.for_assembly(all, file), false);
        }
        let known: Vec<usize> =
            all.iter().copied().filter(|&d| is_family(self.files[self.defs[d].0].lang, lang)).collect();
        // foo! is a macro and foo is not, but `use foo` can be both.
        let can_be = |d: usize| {
            let (at, def) = &self.defs[d];
            let is_value = matches!(def.what, What::Function | What::Value | What::Macro);
            is_family(self.files[*at].lang, lang)
                && !(m.is_scope && is_value)
                && (lang != Lang::Rust || m.is_import || (def.what == What::Macro) == m.is_macro)
        };
        let known: Vec<usize> = known.into_iter().filter(|&d| can_be(d)).collect();
        let near = |path: &[String]| {
            let found = self.named(seen, path, 3).into_iter().filter(|f| can_be(f.0));
            self.closest(nearest(found), module)
        };

        if m.before == Before::Member {
            return self.member(seen, &known, near(&path), alias_of, file, m);
        }
        if m.before == Before::Path && m.has_unknown_start && path.len() == 1 {
            return (Vec::new(), false); // <T as Trait>::name
        }
        if m.before == Before::Path || (alias_of.is_some() && !self.is_hidden(here, m)) {
            if path.first().is_some_and(|p| p == "Self")
                && let Some(inside) = &m.inside
            {
                path[0] = inside.clone();
            }
            // `mod x { }` or a type of this file, before the others.
            let found = near(&path);
            if path.len() > 1 || m.is_import {
                let own: Vec<usize> = found.iter().copied().filter(|&d| self.defs[d].0 == file).collect();
                let is_whole = m.is_import || own.is_empty() || alias_of.is_some();
                return (self.bodies(by_name, if is_whole { found } else { own }), false);
            }
            return (self.bodies(by_name, found), false);
        }
        self.bare(by_name, &known, file, m)
    }

    fn is_hidden_at(&self, here: &File, m: &Mention) -> bool {
        here.parsed.variables.get(&(m.owner, m.path[0].clone())).is_some_and(|&line| m.line >= line)
    }

    /// A variable or a parameter has this name.
    fn is_hidden(&self, here: &File, m: &Mention) -> bool {
        let key = (m.owner, m.path[0].clone());
        // In `let a = a()` the second is not the variable.
        here.parsed.variables.get(&key).is_some_and(|&line| if m.is_call { m.line > line } else { m.line >= line })
            || (!m.is_call && here.parsed.locals.contains(&key))
    }

    /// A name alone.
    fn bare(&self, by_name: &BTreeMap<&str, Vec<usize>>, known: &[usize], file: usize, m: &Mention) -> (Vec<usize>, bool) {
        let here = &self.files[file];
        let lang = here.lang;
        let name = &m.path[0];
        if self.is_hidden(here, m) {
            return (Vec::new(), false);
        }
        // Methods without `this`, where the language allows it.
        let of_same_type = |d: &Def| {
            d.path.len() >= 2 && m.inside.as_ref() == Some(&d.path[d.path.len() - 2])
        };
        let has_implicit_this = matches!(lang, Lang::Java | Lang::Cpp);
        let can: Vec<usize> = known
            .iter()
            .copied()
            .filter(|&d| {
                let (at, def) = &self.defs[d];
                (!def.is_member || (has_implicit_this && (of_same_type(def) || (*at == file && lang == Lang::Java))))
                    && (!def.is_private || *at == file)
                    && (!def.is_nested || m.owner.is_some_and(|o| {
                        here.parsed.defs[o].path.starts_with(&def.path[..def.path.len() - 1])
                    }))
            })
            .collect();
        let own: Vec<usize> = can.iter().copied().filter(|&d| self.defs[d].0 == file).collect();
        if own.iter().any(|&d| !self.defs[d].1.is_declaration) || (!own.is_empty() && !lang.is_c()) {
            return (self.bodies(by_name, own), false);
        }
        if lang.is_c() {
            let bodies = self.bodies(by_name, can);
            let near: Vec<usize> =
                bodies.iter().copied().filter(|&d| here.reach.contains(&self.defs[d].0)).collect();
            let found = if near.is_empty() { bodies } else { near };
            let is_guess = found.len() > 1;
            return (found, is_guess);
        }
        if lang == Lang::Java {
            let folder = |f: usize| self.files[f].path.rsplit_once('/').map(|p| p.0);
            let same = can.iter().copied().filter(|&d| folder(self.defs[d].0) == folder(file));
            let same: Vec<usize> = same.collect();
            if !same.is_empty() {
                return (same, false);
            }
        }
        if m.is_macro {
            return (can, false); // from the file on, macros need no `use`
        }
        for glob in &here.parsed.globs {
            let mut path = glob.clone();
            path.push(name.clone());
            let found = nearest(can.iter().filter_map(|&d| Some((d, distance(&self.defs[d].1.path, &path)?))));
            if !glob.is_empty() && !found.is_empty() {
                return (self.bodies(by_name, found), false);
            }
        }
        (Vec::new(), false)
    }

    /// `value.name`
    fn member(&self, seen: &Seen, known: &[usize], near: Vec<usize>, alias_of: Option<&Vec<String>>, file: usize, m: &Mention) -> (Vec<usize>, bool) {
        let here = &self.files[file];
        let has_modules = !matches!(here.lang, Lang::Rust | Lang::C | Lang::Cpp);
        let none = (Vec::new(), false);
        let receiver = m.path.len().checked_sub(2).map(|n| m.path[n].as_str());
        let needs_call = matches!(here.lang, Lang::Rust | Lang::C | Lang::Cpp);
        if needs_call && !m.is_call {
            return none;
        }
        let parent = |d: usize| {
            let path = &self.defs[d].1.path;
            path.len().checked_sub(2).map(|n| path[n].as_str())
        };
        let methods: Vec<usize> = known.iter().copied().filter(|&d| self.defs[d].1.is_member).collect();
        let is_self = matches!(receiver, Some("self" | "this" | "cls"));
        if m.path.len() == 2 && is_self && !m.has_unknown_start {
            let same: Vec<usize> = methods.iter().copied().filter(|&d| parent(d) == m.inside.as_deref()).collect();
            let own: Vec<usize> = same.iter().copied().filter(|&d| self.defs[d].0 == file).collect();
            let found = if own.is_empty() { same } else { own };
            if !found.is_empty() {
                return (found, false);
            }
        }
        let is_type = |name: &str| {
            let mut all = seen.defs.get(name).into_iter().flatten().map(|&d| &self.defs[d]);
            all.any(|(at, def)| def.what == What::Type && is_family(self.files[*at].lang, here.lang))
        };
        // module.function, Type.method: not through a variable that has the same name.
        let is_place = (alias_of.is_some() || is_type(&m.path[0])) && !self.is_hidden_at(here, m);
        if has_modules && !m.has_unknown_start && is_place && !near.is_empty() {
            return (near, false);
        }
        if !m.is_call {
            return none;
        }
        if let Some(full) = alias_of {
            // Imported, from outside the project.
            let name = full.last().map_or("", String::as_str);
            let mut files = seen.files.get(name).into_iter().flatten();
            let is_ours = files.any(|&f| distance(&seen.modules[f], full).is_some());
            if !is_ours && self.named(seen, full, 3).is_empty() {
                return none;
            }
        }
        if let Some((types, is_sure)) = receiver.and_then(|r| self.hints(here, m, r)) {
            // Of types with the same name, the one of this file or the one imported.
            let is_of = |d: usize, name: &String| {
                let (at, def) = &self.defs[d];
                let is_here = here.parsed.defs.iter().any(|d| d.what == What::Type && d.path.last() == Some(name));
                let owner = &def.path[..def.path.len() - 1];
                match here.parsed.aliases.get(name) {
                    Some(full) => owner.last() == full.last() && (distance(owner, full).is_some() || full.len() < 2),
                    None => owner.last() == Some(name) && (!is_here || *at == file),
                }
            };
            let typed: Vec<usize> =
                methods.iter().copied().filter(|&d| types.iter().any(|t| is_of(d, t))).collect();
            if !typed.is_empty() {
                return (typed, false);
            }
            if is_sure && !types.iter().any(|t| is_type(t)) {
                return none;
            }
        }
        // The type is not known. It is worth a guess if this file knows of one that fits.
        let is_known = |d: &usize| {
            let (at, def) = &self.defs[*d];
            *at == file || parent(*d).is_some_and(|p| here.words.contains(p))
                || def.of_trait.as_ref().is_some_and(|t| here.words.contains(t))
        };
        (methods.into_iter().filter(is_known).collect(), true)
    }

    /// The types a variable is declared with; not sure when it is one of another function,
    /// or a field.
    fn hints<'a>(&self, file: &'a File, m: &Mention, name: &str) -> Option<(&'a Vec<String>, bool)> {
        let hints = &file.parsed.hints;
        if let Some(types) = hints.get(&(m.owner, name.into())) {
            return Some((types, true));
        }
        let owner = file.hinted.get(name)?;
        hints.get(&(*owner, name.into())).map(|types| (types, false))
    }

    /// Instead of a declaration, what it stands for, also in another language.
    fn bodies(&self, by_name: &BTreeMap<&str, Vec<usize>>, found: Vec<usize>) -> Vec<usize> {
        let mut out = BTreeSet::new();
        for d in found {
            let (at, def) = &self.defs[d];
            if !def.is_declaration {
                out.insert(d);
                continue;
            }
            let lang = self.files[*at].lang;
            let same = def.path.last().and_then(|n| by_name.get(n.as_str())).into_iter().flatten().copied();
            let bodies = same.filter(|&b| {
                let (file, body) = &self.defs[b];
                let theirs = self.files[*file].lang;
                let is_visible = !body.is_private && !body.is_declaration;
                let is_foreign = body.what == What::Label || theirs.is_c() || body.is_exported;
                is_visible && body.is_member == def.is_member && (is_family(theirs, lang) && lang.is_c() || is_foreign)
            });
            let bodies = self.closest(bodies.collect(), &def.path);
            if bodies.is_empty() {
                out.insert(d);
            }
            out.extend(bodies);
        }
        // A prototype that is in many headers is enough once, and only without a body.
        if out.iter().any(|&d| !self.defs[d].1.is_declaration) {
            out.retain(|&d| !self.defs[d].1.is_declaration);
        }
        out.into_iter().collect()
    }

    /// Assembly sees its labels, and what the other languages export.
    fn for_assembly(&self, all: &[usize], file: usize) -> Vec<usize> {
        let own: Vec<usize> =
            all.iter().copied().filter(|&d| self.defs[d].0 == file && self.defs[d].1.what == What::Label).collect();
        if !own.is_empty() {
            return own;
        }
        let folder = |f: usize| self.files[f].path.rsplit_once('/').map_or("", |p| p.0);
        all.iter()
            .copied()
            .filter(|&d| {
                let (at, def) = &self.defs[d];
                let is_c = self.files[*at].lang.is_c() && !def.is_private && !def.is_member && !def.is_declaration;
                let is_near = folder(*at) == folder(file) && !self.files[*at].path.ends_with(".ld");
                def.is_exported || (is_c && def.what != What::Macro) || (def.what == What::Label && is_near)
            })
            .collect()
    }

    // --- The answers ---

    /// Files are modules, and part of the names.
    fn has_modules(&self, file: usize) -> bool {
        matches!(self.files[file].lang, Lang::Rust | Lang::Python | Lang::Script)
    }

    fn name(&self, def: usize) -> String {
        let (file, def) = &self.defs[def];
        let from = if self.has_modules(*file) { 0 } else { def.modules };
        def.path.get(from..).unwrap_or(&def.path).join("::")
    }

    /// What each file uses and who uses it; of one alone, also which names.
    pub fn files(&self, only: Option<&str>) -> Option<String> {
        type Side = BTreeMap<usize, BTreeMap<usize, BTreeSet<String>>>;
        let (mut uses, mut users) = (Side::new(), Side::new());
        for &(from, to) in &self.includes {
            uses.entry(from).or_default().entry(to).or_default();
            users.entry(to).or_default().entry(from).or_default();
        }
        for u in &self.uses {
            let to = self.defs[u.to].0;
            // A guess is not enough to tie two files.
            if to != u.file && !u.is_guess {
                uses.entry(u.file).or_default().entry(to).or_default().insert(self.name(u.to));
                users.entry(to).or_default().entry(u.file).or_default().insert(self.name(u.to));
            }
        }
        let mut out = String::new();
        let shown = |f: &usize| only.is_none_or(|o| self.files[*f].path == o);
        for file in (0..self.files.len()).filter(shown) {
            out += &format!("{}\n", self.files[file].path);
            for (title, side) in [("uses", &uses), ("used by", &users)] {
                for (&other, names) in side.get(&file).into_iter().flatten() {
                    out += &format!("  {title} {}", self.files[other].path);
                    if only.is_some() && !names.is_empty() {
                        out += &format!(": {}", names.iter().cloned().collect::<Vec<_>>().join(", "));
                    }
                    out += "\n";
                }
            }
        }
        Some(out).filter(|o| !o.is_empty())
    }

    /// Where a name is defined, and who uses it.
    pub fn who(&self, query: &str) -> Option<String> {
        self.about(query, |u| (Some(u.to), u.from))
    }

    /// Where a name is defined, and what it uses.
    pub fn calls(&self, query: &str) -> Option<String> {
        self.about(query, |u| (u.from, Some(u.to)))
    }

    /// `ends` gives, of a use, the end that is asked about and the one to show.
    fn about(&self, query: &str, ends: impl Fn(&Use) -> (Option<usize>, Option<usize>)) -> Option<String> {
        let query: Vec<String> =
            query.split([':', '.']).map(|s| s.trim_end_matches('!')).filter(|s| !s.is_empty()).map(String::from).collect();
        let asked: Vec<usize> = (0..self.defs.len())
            .filter(|&d| !matches!(self.defs[d].1.what, What::Scope { .. }))
            .filter(|&d| {
                let (file, def) = &self.defs[d];
                let from = if self.has_modules(*file) { 0 } else { def.modules };
                distance(&def.path[from..], &query).is_some()
            })
            .collect();
        let has_body = asked.iter().any(|&d| !self.defs[d].1.is_declaration);
        let mut out = String::new();
        let mut has_guesses = false;
        for &d in &asked {
            let (file, def) = &self.defs[d];
            // (guess, who, file) -> lines: what is sure comes first
            let mut found: BTreeMap<(bool, String, usize), BTreeSet<u32>> = BTreeMap::new();
            for u in self.uses.iter().filter(|u| !u.is_import && ends(u).0 == Some(d)) {
                let other = ends(u).1.map_or("(top level)".to_string(), |o| self.name(o));
                found.entry((u.is_guess, other, u.file)).or_default().insert(u.line);
            }
            if def.is_declaration && has_body && found.is_empty() {
                continue;
            }
            let note = if def.is_declaration { "  (declaration)" } else { "" };
            out += &format!("{}  {}:{}{note}\n", self.name(d), self.files[*file].path, def.line);
            for ((is_guess, other, file), lines) in &found {
                let lines: Vec<String> = lines.iter().map(u32::to_string).collect();
                let mark = if *is_guess { "  ?" } else { "" };
                has_guesses |= is_guess;
                out += &format!("  {other}  {}:{}{mark}\n", self.files[*file].path, lines.join(","));
            }
            if found.is_empty() {
                out += "  nothing found\n";
            }
            if let (Some(of_trait), Some(name)) = (&def.of_trait, def.path.last()) {
                out += &format!("  part of a trait: see also {of_trait}::{name}\n");
            }
        }
        if has_guesses {
            out += "? = the type is not known, only the name is the same\n";
        }
        Some(out).filter(|o| !o.is_empty())
    }

    /// (from, file, line, to, file, guess) of every use, imports left out: for other tools.
    pub fn uses(&self) -> Vec<(String, &str, u32, String, &str, bool)> {
        let all = self.uses.iter().filter(|u| !u.is_import);
        all.map(|u| {
            let from = u.from.map_or(String::new(), |f| self.name(f));
            let to = &self.files[self.defs[u.to].0].path;
            (from, self.files[u.file].path.as_str(), u.line, self.name(u.to), to.as_str(), u.is_guess)
        })
        .collect()
    }
}

/// Those at the smallest distance.
fn nearest(found: impl Iterator<Item = (usize, usize)>) -> Vec<usize> {
    let found: Vec<(usize, usize)> = found.collect();
    let least = found.iter().map(|f| f.1).min();
    found.iter().filter(|f| Some(f.1) == least).map(|f| f.0).collect()
}
