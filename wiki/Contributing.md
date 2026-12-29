# Contributing

```
cargo test
cargo check --lib --target x86_64-unknown-none   # the library needs no system
```

- No dependencies, no `unsafe`. The library uses only `alloc`.
- A warning is a bug.
- A fix comes with a test that fails without it, in `tests/languages.rs`: a small project
  as text, and the exact answer expected.
- `cut_short` reads every beginning and every end of some files: half-written code must
  never make it panic. A new construct gets a line there too.

## Measuring

`tools/xref.rs` answers the same questions for Rust projects without Cargo, by asking
rust-analyzer. It is slower and does one language, but it knows the types. From the
project to measure, with `ktdt` and `tools` being where this repository is:

```
rustup component add rust-analyzer rust-src
rustc --edition 2024 -O -o xref tools/xref.rs
ktdt list > a
xref list > b
python3 tools/compare.py a b . -v
```

`-v` shows what differs. Not all of it is wrong: rust-analyzer does not know what
assembly and linker scripts define.

## Adding a language

1. `Lang` in `src/lex.rs`: its extensions; its comments and strings, if they are not
   those of C.
2. An `..._item` function in `src/parse.rs`, that recognises its definitions and calls
   `define()`, and `import()` for what it imports.
3. In `src/lib.rs`, `bare()`: which names are seen without an import. `has_modules()`: whether
   the file is part of the names.
4. A test, and a line in `cut_short`.
