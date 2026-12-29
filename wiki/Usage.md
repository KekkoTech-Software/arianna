# Usage

## Install

```
cargo install kts-arianna
```

It takes [Rust](https://rustup.rs) 1.88 or later. The command is `ari`.

## Names

A name is the last part, or more of it: `pause`, `syscall::pause`,
`kernel::syscall::pause`. `.` and `::` are the same. The parts have to be in order, but
some can be left out: `arch::ticks` finds `arch::x86_64::pit::ticks`.

In Rust, Python and TypeScript the file is part of the name. In C, C++ and Java it is not.

## who

Who uses a function, type, constant or macro, with file and lines.

```
$ ari who isr_dispatch
arch::x86_64::idt::isr_dispatch  arch/x86_64/idt.rs:313
  (top level)  arch/x86_64/idt.rs:85
```

`(top level)` is code outside every function: here, a `global_asm!`. A `use` or an
`import` is not a use, and is not shown; it does count for `files`.

- `?` at the end of a line: a guess, see [How it works](How-it-works.md).
- `part of a trait: see also Files::read`: the method is also called through the trait.
- `(declaration)`: the body was not found in the project.

## calls

The opposite: what a function uses.

```
$ ari calls syscall::dispatch
kernel::syscall::dispatch  kernel/syscall.rs:21
  arch::aarch64::timer::ticks  kernel/syscall.rs:30
  arch::x86_64::pit::ticks  kernel/syscall.rs:30
  kernel::syscall::TICK_MS  kernel/syscall.rs:27,30
  ...
```

When code is chosen at build time, as for two architectures, all the choices are shown.

## files

Without a file, the whole project. With one, also the names that tie it to the others.
Guesses are left out.

## list

Every use, one per line, separated by tabs: who, file, line, what, its file, `?`.
For example, the ten most used functions:

```
ari list | cut -f4 | sort | uniq -c | sort -rn | head
```

## What is read

All the files in a known language, except those in hidden folders and in
`node_modules`, `target`, `build`, `dist`, `out`, `venv`, `__pycache__`, `vendor` and
`third_party`, and those over 2 MiB. Links are not followed.

It ends with 0 if it found something, with 1 if not.
