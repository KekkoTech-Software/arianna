# Arianna on K-ernel

The library is `no_std`: it takes the files as text and gives the answers as text, and
asks the system for nothing but memory. It compiles for both architectures of K-ernel:

```
cargo check --lib --target x86_64-unknown-none
cargo check --lib --target aarch64-unknown-none-softfloat
```

The command does not run there yet. A program on K-ernel can write, wait, read a key and
end. To run `ktdt` it also needs:

- memory to ask for, behind a `GlobalAlloc`;
- a way to list a folder and to read a file;
- its arguments.

With those, what is left to write is another `main.rs`, of about a hundred lines.
