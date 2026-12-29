# How it works

| File | What it does |
|---|---|
| `src/lex.rs` | text into tokens; drops comments, keeps the code in f-strings and templates |
| `src/parse.rs` | of one file: what it defines, imports and mentions |
| `src/lib.rs` | ties each mention to a definition, and writes the answers |
| `src/main.rs` | reads the files and the command line |

There is no grammar for each language. Definitions are recognised by their shape (`fn`
and a name; a type, a name, brackets and a brace), and every other name is a mention.
Mentions of what the project does not define are dropped.

## Which definition

1. **A path** (`task::sleep`, `Lock::new`): the first name is replaced by what was
   imported with it, then the definition with those names in that order is taken.
   `pub use` and `export ... from` are followed.
2. **A name alone**: this file, then what it imports. In C, what is not `static`,
   better if in an included header; in Java, the same package.
3. **A method** (`x.read()`): of the type written where `x` is declared, or of the type
   around for `self` and `this`. With no known type, the methods with that name of the types this
   file mentions, marked `?`.

Variables hide functions with the same name.

## What it does not see

- Types that are not written: in `let x = f(); x.read()` nobody says what `x` is.
- Inheritance: a method of the parent called on the child is a guess, at best.
- Fields and Rust enum variants.
- Functions chosen while running: pointers, reflection, names in strings.
- C code made by joining pieces of names in macros (`##`), and `-I` options: headers are
  looked for by the end of their path.
- `#if` and `#[cfg]` are not evaluated: all branches count.
