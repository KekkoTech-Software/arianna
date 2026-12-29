# Arianna

**KekkoTech Dependency Tracer**: which file, and which function, uses what.
Quale file, e quale funzione, usa cosa.

The command is `ktdt`. The name is from the thread that Ariadne gave to Theseus, to find
his way in the labyrinth. · Il comando è `ktdt`. Il nome viene dal filo che Arianna diede
a Teseo, per orientarsi nel labirinto.

**[English](#english) · [Italiano](#italiano)**

---

## English

A command that reads a project and answers three questions: what does this file
depend on, who uses this function, what does this function use. It reads the source
directly: no build, no configuration, no index to keep up to date, no dependencies.

Languages: **C, C++, Rust, Java, Python, TypeScript, JavaScript**, and the assembly
and linker scripts around them.

```
$ ktdt who syscall::pause
kernel::syscall::pause  kernel/syscall.rs:45
  kernel::syscall::dispatch  kernel/syscall.rs:27,33

$ ktdt files kernel/elf.rs
kernel/elf.rs
  uses arch/aarch64/mod.rs: arch::aarch64::ELF_MACHINE
  uses arch/x86_64/mod.rs: arch::x86_64::ELF_MACHINE
  used by kernel/mm/space.rs: kernel::elf::Elf, kernel::elf::Elf::segments
  used by kernel/task.rs: kernel::elf::Elf, kernel::elf::Elf::new
  used by kernel/user_test.rs: kernel::elf::Elf, kernel::elf::Elf::new
```

| Command | Answer |
|---|---|
| `ktdt files [FILE]` | what each file (or this one) uses, and who uses it |
| `ktdt who NAME` | where it is defined, and who uses it |
| `ktdt calls NAME` | what it uses |
| `ktdt list` | every use, one per line, separated by tabs, for other tools |

The project is the folder with `.git` around the current one; `-C DIR` picks another.

### Build

It takes [Rust](https://rustup.rs) 1.88 or later.

```
cargo install --path .
```

### Systems

| System | State |
|---|---|
| macOS, Linux, Windows | the tests run on all three at every change |
| [K-ernel](https://github.com/KekkoTech-Softwares/K-ernel) | the library compiles for it; the command waits for programs to be able to open files |

### How far to trust it

It recognises code by its shape, it is not a compiler. A line marked `?` is a guess: a
method is called on a value whose type is not known, and only the name is the same.
Measured on K-ernel, against what rust-analyzer finds, 99.1% of what is not marked is
right, and 94.8% of the uses are found. It was tuned on that same project, and the other
languages have tests but no such measure: expect less elsewhere.
[How it works](wiki/How-it-works.md) says what it does not see.

### License

[GPL-2.0-only](LICENSE). The [wiki](wiki/Home.md) is the place to start for contributing.

---

## Italiano

Un comando che legge un progetto e risponde a tre domande: da cosa dipende questo
file, chi usa questa funzione, cosa usa questa funzione. Legge direttamente i
sorgenti: niente compilazione, niente configurazione, nessun indice da aggiornare,
nessuna dipendenza.

Linguaggi: **C, C++, Rust, Java, Python, TypeScript, JavaScript**, più l'assembly e i
linker script che ci stanno intorno.

| Comando | Risposta |
|---|---|
| `ktdt files [FILE]` | cosa usa ogni file (o questo), e chi lo usa |
| `ktdt who NOME` | dove è definito, e chi lo usa |
| `ktdt calls NOME` | cosa usa |
| `ktdt list` | ogni uso, uno per riga, separato da tabulazioni, per altri strumenti |

Il progetto è la cartella con `.git` che contiene quella corrente; `-C DIR` ne sceglie
un'altra. Si installa con `cargo install --path .` e richiede Rust 1.88 o successivo.

**Sistemi.** macOS, Linux e Windows: i test girano su tutti e tre a ogni modifica. K-ernel: la libreria compila; il comando aspetta che i
programmi possano aprire file.

**Quanto fidarsi.** Riconosce il codice dalla forma, non è un compilatore. Una riga con
`?` è un'ipotesi: il tipo del valore non è noto e coincide solo il nome. Misurato su
K-ernel contro rust-analyzer, il 99,1% di ciò che non è segnato è giusto, e il 94,8%
degli usi viene trovato. È stato messo a punto su quello stesso progetto, e per gli
altri linguaggi ci sono test ma non questa misura: altrove è lecito aspettarsi meno.

**Licenza:** [GPL-2.0-only](LICENSE).

---

## References · Riferimenti

- [Project page](https://softwares.kekkotech.com/open-source/arianna/) · Pagina del progetto
- [K-ernel](https://github.com/KekkoTech-Softwares/K-ernel): the kernel Arianna was born for,
  and is measured on · il kernel per cui è nato, e su cui è misurato
- [rust-analyzer](https://rust-analyzer.github.io): what its answers are compared with ·
  il termine di paragone delle sue risposte
- [SCIP](https://github.com/scip-code/scip): the format of the index that the comparison reads ·
  il formato dell'indice letto dal confronto

Copyright &copy; 2026 KekkoTech Softwares.
