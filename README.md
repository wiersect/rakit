# Rakit

**Bootstrap compiler 0.0.2** · Linux x86-64 · Source files use `.rakit`

Rakit is a small, statically typed systems language. You can inspect the typed
operations and the x86-64 instructions behind a program, then build a native ELF
executable. The compiler is written in Rust and has no third-party crate
dependencies.

[Language specification, v0.1 draft](docs/language-v0.1.md) · [Compiler internals](docs/compiler.md) · [Examples](examples)

## Run the first program

Use Linux x86-64 with NASM and GNU ld on `PATH`. On Debian or Ubuntu the
packages are `nasm` and `binutils`. Run the commands from the project root.

**From a Git checkout**, build the compiler with Rust and Cargo first.

```sh
cargo build --release --locked --offline
mkdir -p bin
cp target/release/rakitc bin/rakitc
```

**From the binary ZIP**, the compiler is already in `bin/`. It uses glibc
2.39 or later and libgcc_s. On older distributions, use the build steps
above to replace it with a local build.

Compile and run [hello.rakit](examples/hello.rakit).

```sh
./bin/rakitc examples/hello.rakit -o hello
./hello
```

```text
Hello, Rakit!
```

The entire program uses one output statement and returns 0 to the shell.

```rakit
fn main() -> i32 {
    io.println("Hello, Rakit!")
    return 0
}
```

## What's new in 0.0.2

The [readings example](examples/readings.rakit) clamps four sensor readings
to a maximum of 15. The loop lends one element at a time to a function that
can update it. A second function borrows the array for reading.

```sh
./bin/rakitc examples/readings.rakit -o readings
./readings
```

```text
Adjusted total
42
```

The original values `[3, 25, 9, 42]` become `[3, 15, 9, 15]`. The following
smaller example shows how an exclusive borrow ends at the closing brace.

```rakit
fn main() -> i32 {
    var readings = [3, 25, 9, 42]
    {
        let sample = &mut readings[1]
        *sample = 15
    }
    io.println(readings[1])
    return 0
}
```

Moving the print statement inside the inner block would access the array
during the exclusive borrow. The checker rejects that program. You can read
through `*sample` inside the block instead.

See [ownership and borrowing](docs/language-v0.1.md#ownership-and-borrowing)
for the exact rules. To inspect the actual address calculations and bounds
checks, run `./bin/rakitc --emit asm examples/readings.rakit`.

## Return a value to the shell

The original [addition example](examples/main.rakit) returns its result as a
process exit status. The shell reports only the low eight bits. These commands
print **30**. Run them interactively because a script with `set -e` will stop
at the nonzero status.

```sh
./bin/rakitc examples/main.rakit -o main
./main
echo $?
```

## Inspect a build

These three commands work without NASM or ld.

```sh
./bin/rakitc --check examples/main.rakit
./bin/rakitc --emit ir examples/main.rakit
./bin/rakitc --emit asm examples/main.rakit -o main.asm
```

The checker is silent on success. The IR shows the operands and their types.

```text
fn main() -> i32 {
  %0: i32 = const 10
  %1: i32 = const 20
  %2: i32 = Add %0, %1
  return %2
}
```

Look for `add eax, ecx` in `main.asm`. The next instruction, `jo rakit_overflow`,
checks for signed overflow. With `add.wrap(a, b)`, the compiler deliberately
omits this branch and keeps the low 32 bits.

## Try a hardware counter

A device counter rolls over from 4,294,967,295 to 0. A reading of 3 taken
after a reading of 4,294,967,294 represents five ticks if the interval is
shorter than one full cycle. This function models that behavior explicitly.

```rakit
fn elapsed(start: u32, end: u32) -> u32 {
    return sub.wrap(end, start)
}
```

| Complete program | What it exercises | Exit status |
| --- | --- | ---: |
| [hello.rakit](examples/hello.rakit) | Print a UTF-8 literal | 0 |
| [readings.rakit](examples/readings.rakit) | Loop over an array, change elements by reference and print the sum | 0 |
| [ownership.rakit](examples/ownership.rakit) | Transfer an array and scope its borrows | 32 |
| [main.rakit](examples/main.rakit) | Typed bindings and checked addition | 30 |
| [counter.rakit](examples/counter.rakit) | Unsigned wraparound and a branch | 0 |
| [factorial.rakit](examples/factorial.rakit) | Recursion, forward calls and early returns | 120 |

## Command reference

```text
rakitc [OPTIONS] <FILE.rakit>
```

| Option | Behavior |
| --- | --- |
| `--check` | Validate types, control flow, moves and borrows without writing a file |
| `--emit ir` | Print the typed intermediate representation |
| `--emit asm` | Print NASM assembly |
| `--emit exe` | Build a native program, the default mode |
| `-o PATH` | Select a destination for assembly, IR or the executable |
| `--help`, `--version` | Show usage or the compiler version |

With no `-o`, an executable goes beside its source with the last `.rakit`
extension removed. Text goes to standard output. The driver builds in a
temporary directory and replaces the destination only after success. It
refuses to replace existing `.rakit` files or symlinks. An implicit output
path also protects an existing file that lacks an ELF header.

The compiler exits with 0 on success and 1 on failure. A type error points
to the first offending expression. For example, a function declared to
return `i32` cannot return `true`.

```text
bad.rakit:2:12: error: expected i32, found bool
2 |     return true
  |            ^^^^
```

## Build from source

Use a Rust toolchain with Cargo (minimum Rust 1.74). The compiler builds
offline. Native builds of Rakit programs also require NASM and GNU ld.

```sh
cargo build --release --locked --offline
./target/release/rakitc examples/main.rakit -o main
cargo test --locked --offline
```

The test suite checks parsing, diagnostics, type rules, code generation and
process exit statuses. It prints a skip notice for native tests when the host
or external tools are unavailable. To run every test, use Linux x86-64 with
`nasm` and `ld` installed.

## Current boundary

Version 0.0.2 supports single-file programs with scalar values, mutable
locals, fixed arrays, scoped references, functions, recursion, branches,
loops, and standard output. Generated programs use Linux system calls and
require no C runtime or garbage collector.

References are typed, non-null pointers to live stack storage. The compiler
uses lexical borrow scopes and treats each array as one borrowable region.
It rejects reference returns and moves of outer arrays inside loops.
Raw pointers, heap allocation, general string values, file input, inline
assembly and self-hosting remain future work. See the
[language draft](docs/language-v0.1.md) for implementation limits.
