# Inside rakitc 0.0.2

The bootstrap compiler builds a single Rakit source file for Linux x86-64.
The Rust library exposes `compile(&str)`, which returns a checked `Program`
or one `Diagnostic`. The command-line driver selects the output and runs
external tools only for native builds.

## Compilation path

| Stage | Source | Responsibility |
| --- | --- | --- |
| Tokenization | [lexer.rs](../src/lexer.rs) | Recognize tokens and preserve byte ranges in UTF-8 input |
| Parsing | [parser.rs](../src/parser.rs), [ast.rs](../src/ast.rs) | Build a syntax tree with source spans and operator precedence |
| Semantic analysis | [check.rs](../src/check.rs) | Resolve signatures and bindings, check types and control flow, and lower expressions |
| Storage and borrowing | [check/storage.rs](../src/check/storage.rs) | Check moves, borrows and writes, and lower array and reference operations |
| Typed IR | [ir.rs](../src/ir.rs) | Represent values and addresses as numbered slots and control flow as branches and labels |
| Code generation | [backend.rs](../src/backend.rs) | Lay out stack frames and emit NASM instructions, calls and runtime checks |
| Output | [main.rs](../src/main.rs) | Write text or invoke NASM and GNU ld, then install the result |
| Error reporting | [diagnostic.rs](../src/diagnostic.rs) | Show the filename, one-based location, source line and caret range |

The parser uses precedence climbing for binary operators. It limits both
recursive descent and the height of the tree. A long left-associative
expression can produce a deep tree even when the parser uses little stack.

The checker collects signatures before checking bodies, so functions can
call one another in any order. It checks each initializer before introducing
the binding into its scope. Every function must return a scalar on all
paths. A `return`, `break` or `continue` ends the current path. The checker
rejects unreachable statements and treats a `while` body as potentially
skipped.

## Follow a value into machine code

Use the same input for both inspections.

```sh
./bin/rakitc --emit ir examples/main.rakit
./bin/rakitc --emit asm examples/main.rakit
```

The two constants occupy slots `%0` and `%1`. The addition produces
`%2: i32 = Add %0, %1`. The immutable bindings `a` and `b` name the
constant slots directly. Each of these three scalar slots takes four
bytes. The backend emits the following sequence.

```asm
mov eax, [rbp - 4]
mov ecx, [rbp - 8]
add eax, ecx
jo rakit_overflow
mov [rbp - 12], eax
```

The type of the operands determines which flag the backend tests. Checked
signed addition branches on overflow with `jo`. Checked unsigned addition
branches on carry with `jc`. An explicit wrapping addition keeps the low
32 bits without either branch. The release profile optimizes the Rust
compiler itself. It leaves these Rakit arithmetic semantics unchanged.

## Storage and control flow

A scalar `var` owns a separate slot. The IR uses `copy` to initialize it,
assign to it and capture its current value on a read. In an expression
such as `x + increment(&mut x)`, the left operand keeps the value of `x`
from before the call.

IR labels are local to each function. An `if_false` instruction skips the
true branch or exits a loop. The checker tracks the innermost loop's
condition and exit labels for `continue` and `break`. Slots are allocated
once per function call and reused across iterations.

An array literal initializes contiguous storage. Binding an existing
array to a new name transfers its slot and invalidates the old name
without copying elements. At a branch join, an array is unavailable if
any path reaching the join moved it. The checker rejects moves of an
outer array inside a loop.

The checker tracks shared and exclusive borrows by owner slot. A borrow
of one element covers the whole array. A named borrow lasts until its
block ends. A temporary reference argument stays borrowed through the
remaining arguments and the call. Functions cannot return references or
arrays. These rules require no runtime borrow table.

## Follow a reference into machine code

The [backend tests](../src/backend.rs) include this mixed-argument call.

```rakit
fn get(index: i32, values: &[i32; 2]) -> i32 {
    return values[index]
}

fn main() -> i32 {
    let values = [31, 42]
    return get(1, &values)
}
```

The caller uses `address` to take the address of the array's first element.
The length is part of the type, so `.len` lowers to an `i32` constant.
The callee's IR separates address calculation from the scalar read.

```text
fn get(%0: i32, %1: &[i32; 2]) -> i32 {
  %2: &i32 = index_checked %1, %0
  %3: i32 = load %2
  return %3
}
```

The checker rejects out-of-range literal indices. The backend checks each
emitted `index_checked` before forming the address. The unsigned `jae`
branch catches both negative `i32` indices and values at or above the length.

```asm
mov eax, [rbp - 4]
cmp eax, 2
jae rakit_bounds
mov rcx, [rbp - 16]
lea rax, [rcx + rax * 4]
```

The same check protects writes through `store` and borrows of elements.
The program exits with **103** on a bounds violation, **101** on checked
arithmetic overflow and **102** on division or remainder by zero. A
normal return can produce the same exit status.

## Standard output

The parser recognizes `io.println` as a statement. The checker lowers
a literal to `PrintText` and a scalar to `PrintValue`. The
[output emitter](../src/backend/output.rs) generates only the helpers the
program uses. Literal text goes into the read-only section as numeric UTF-8
bytes. The assembler never interprets the source text as instructions.

The [integer formatter](../src/backend/integer.asm) builds decimal digits
backward in a stack buffer. It widens signed values before negation so
that the minimum `i32` prints correctly. The
[write helper](../src/backend/write.asm) uses the Linux write system call,
retries an interrupted write and handles partial writes. If the system
call reports a permanent error, the program exits with status 104. The
operating system can also terminate the program with a signal, for
example when the reader of a pipe exits.

## Calls and process startup

At process entry, `_start` calls `rakit_fn_main`. It passes the returned
value to the Linux exit system call. The generated program uses no dynamic
loader or external libraries.

Calls accept up to six arguments. Each argument uses one register selected
by position and type. In `get(1, &values)`, the index travels in `edi`
and the array address in `rsi`. The result travels in `eax`.

| Argument | 1 | 2 | 3 | 4 | 5 | 6 |
| --- | --- | --- | --- | --- | --- | --- |
| Scalar | `edi` | `esi` | `edx` | `ecx` | `r8d` | `r9d` |
| Reference | `rdi` | `rsi` | `rdx` | `rcx` | `r8` | `r9` |

The caller evaluates arguments left to right before loading the registers.
The callee saves them in its first slots. Scalars, including booleans,
occupy four bytes each. An inline array uses four bytes per element.
References occupy eight bytes and start at eight-byte boundaries.

Each function saves `rbp` and rounds its slot area up to 16 bytes for
call alignment. The checker uses the backend's `frame_size` calculation
to reject a padded slot area larger than **1 MiB per function**. This
limit excludes the return address and saved frame pointer. Deep recursion
can still exhaust the process stack. The backend marks the stack
non-executable.

This layout favors readable output. Register allocation, stack-slot reuse,
inlining and redundant check elimination are open optimization work.
There is no stable public foreign-function interface.

## Rebuild an executable manually

From the project root, the following commands reproduce the native tool
chain with an intermediate assembly file.

```sh
./bin/rakitc --emit asm examples/main.rakit -o main.asm
nasm -f elf64 -o main.o main.asm
ld -m elf_x86_64 -o main main.o
readelf -l main
./main
echo $?
```

The program headers should show a read/write `GNU_STACK` without execute
permission. The program should exit with 30. The normal driver performs
assembly and linking in a private staging directory beside the requested
output. It renames the final file into place only after both tools succeed.

## Verification

```sh
cargo fmt --check
cargo clippy --all-targets --locked --offline -- -D warnings
cargo test --locked --offline
cargo test --release --locked --offline
```

Formatting and linting require Rustfmt and Clippy. The native test suite
also needs an executable temporary directory. Tests that launch a program
check its process status. The arithmetic tests compare full 32-bit values
inside Rakit before reducing the outcome to a small exit code.

| Test group | Focus |
| --- | --- |
| Parser and backend unit tests | Precedence, source boundaries, nesting, symbol names and stack layout |
| [Semantic checks](../tests/check.rs) | Entry points, visibility, branch coverage, type inference and rejected programs |
| [Command-line tests](../tests/cli.rs) | Text output without external tools, source preservation, errors and temporary files |
| [Native tests](../tests/native.rs) | ELF execution, arithmetic, recursion, loops, mixed arguments, borrowing, bounds traps and exact output |

## Self-hosting plan

1. **Stage 0, current.** Build `rakitc` from Rust. Version 0.0.2 supports
   loops, fixed-size arrays and scoped borrows. Keep accepted and rejected
   programs as a common test suite for future compilers.
2. **Stage 1, planned.** Extend Rakit with facilities for representing
   syntax trees, reading source files and writing output. Write a second
   compiler in Rakit. Build it with Stage 0 and run the same tests with
   both compilers.
3. **Stage 2, planned.** Use the Stage 1 binary to rebuild its Rakit sources.
   Run the tests again and compare normalized IR, emitted assembly and
   executable behavior across generations. Investigate any unexpected
   differences before using the new binary as the bootstrap seed.

A self-hosted compiler can still depend on NASM and GNU ld. Replacing those
tools with a native object writer and linker is an independent project.
