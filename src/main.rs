// SPDX-License-Identifier: GPL-2.0-only
// Copyright (c) 2026 KekkoTech Softwares
//
// main.rs — the command, for systems with files: Windows, Linux, macOS.

use arianna::{Project, is_read};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

const USAGE: &str = "\
Arianna - KekkoTech Dependency Tracer

usage: ktdt [-C DIR] files [FILE]   what each file (or this one) uses, and who uses it
       ktdt [-C DIR] who NAME       where NAME is defined, and who uses it
       ktdt [-C DIR] calls NAME     what NAME uses
       ktdt [-C DIR] list           every use, one per line, separated by tabs

DIR is the root of the project; without it, the folder with .git around this one.
NAME is a function, type, constant or macro: with, Lock::with, Lock.with";

/// Code that was not written here, or that a tool writes.
const SKIPPED: [&str; 9] =
    ["node_modules", "target", "build", "dist", "out", "venv", "__pycache__", "vendor", "third_party"];
/// Past this it is generated code, or data.
const MAX_SIZE: u64 = 2 << 20;

fn collect(root: &Path, folder: &Path, files: &mut Vec<(String, String)>) {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) => return eprintln!("ktdt: {}: {error}", folder.display()),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // Links are not followed: they can go around in circles.
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() && !name.starts_with('.') && !SKIPPED.contains(&name.as_str()) {
            collect(root, &path, files);
        } else if kind.is_file() && is_read(&name) {
            if entry.metadata().is_ok_and(|m| m.len() > MAX_SIZE) {
                eprintln!("ktdt: {}: too big, skipped", path.display());
                continue;
            }
            match fs::read(&path) {
                Ok(bytes) => files.push((from_root(root, &path), String::from_utf8_lossy(&bytes).into_owned())),
                Err(error) => eprintln!("ktdt: {}: {error}", path.display()),
            }
        }
    }
}

/// With `/` on Windows too.
fn from_root(root: &Path, path: &Path) -> String {
    let path = path.strip_prefix(root).unwrap_or(path);
    path.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn run(args: &[String]) -> Result<String, String> {
    let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
    let here = env::current_dir().map_err(|e| e.to_string())?;
    let mut root = here.ancestors().find(|p| p.join(".git").exists()).unwrap_or(&here).to_path_buf();
    if let ["-C", folder, ..] = args[..] {
        root = PathBuf::from(folder);
        args.drain(..2);
    }
    if !matches!(args[..], ["files" | "list"] | ["files" | "who" | "calls", _]) {
        return Err(USAGE.into());
    }
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    let mut files = Vec::new();
    collect(&root, &root, &mut files);
    let project = Project::new(&files);
    let answer = match args[..] {
        ["files"] => project.files(None),
        ["files", file] => {
            // As typed from here or, failing that, from the root.
            let full = [here.join(file), root.join(file)].into_iter().find_map(|f| f.canonicalize().ok());
            project.files(Some(&full.map_or(file.into(), |f| from_root(&root, &f))))
        }
        ["who", name] => project.who(name),
        ["calls", name] => project.calls(name),
        _ => {
            let line = |(from, file, line, to, to_file, guess)| {
                format!("{from}\t{file}\t{line}\t{to}\t{to_file}\t{}\n", if guess { "?" } else { "" })
            };
            Some(project.uses().into_iter().map(line).collect())
        }
    };
    answer.ok_or_else(|| format!("ktdt: {}: not found", args.last().unwrap_or(&"")))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match run(&args) {
        Ok(answer) => {
            // Not print!, that panics when the reader (`head`) leaves early.
            let _ = std::io::stdout().write_all(answer.as_bytes());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
