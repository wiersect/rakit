# Rakit

**Bootstrap compiler 0.0.12** · Linux x86-64 · Source files use `.rakit`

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

## What's new in 0.0.12

### Write a single byte

A [byte literal](docs/language-v0.1.md#byte-literals) has type `u8`.
Use printable ASCII such as `b'A'`, an escape such as `b'\n'`, or
two hexadecimal digits such as `b'\xFF'`. The following program prints
`42` by converting two ASCII digits to numbers.

```rakit
fn main() -> i32 {
    let digits = "42"
    let tens = digits[0] - b'0'
    let ones = digits[1] - b'0'
    io.println(tens * 10 + ones)
    return 0
}
```

The [hex utility](examples/hex.rakit) converts a stream of bytes to
uppercase hexadecimal and back. Run these commands to encode a line of
text, then decode a sequence of hexadecimal pairs.

```sh
./bin/rakitc examples/hex.rakit -o hex
printf 'Rakit\n' | ./hex
printf '52 61 6b 69 74 0a' | ./hex -d
```

```text
52616B69740A
Rakit
```

Encoding adds a final newline. Decoding ignores ASCII whitespace and
accepts either case. If a digit is invalid or a pair is incomplete,
`hex -d` writes the complete pairs before the error and exits with 1.

### Find declarations across a project

`--emit symbols` lists constants, structs and functions in local modules
and the entry file. Use it to find the declaration behind an import alias.

```sh
./bin/rakitc --emit symbols examples/telemetry/main.rakit
```

```text
27..35 pub const sensors.scale.MAX_CODE
67..79 pub const sensors.scale.REFERENCE_MV
104..111 pub struct sensors.scale.Reading
235..245 pub fn sensors.scale.millivolts
35..43 const MIDPOINT
87..91 fn main
```

The [entry file](examples/telemetry/main.rakit) calls `adc.millivolts`.
The listing uses the defining module's name, `sensors.scale`. Bytes
235 through 244 in [scale.rakit](examples/telemetry/sensors/scale.rakit)
spell `millivolts`. Each file starts counting at zero.

The [Rakit symbol tool](examples/lexer/symbols.rakit) builds the same
index and checks references to public functions, constants and structs
in local imports. Compare the two listings for the tool's own sources.

```sh
./bin/rakitc examples/lexer/symbols.rakit -o symbols
demo=$(mktemp -d)
./bin/rakitc --emit symbols examples/lexer/symbols.rakit -o "$demo/rust.txt"
./symbols examples/lexer/symbols.rakit > "$demo/rakit.txt"
diff -u "$demo/rust.txt" "$demo/rakit.txt"
```

An empty diff means the listings match. Both tools omit embedded standard
modules. The standalone tool has [fixed storage limits](docs/compiler.md#index-project-symbols)
and leaves standard library exports, local scopes, types and borrows to
the Rust compiler. Use `rakitc --check` to validate the whole program.

## Loop over an integer range

Use `for i in 0..samples.len` to visit each valid index. This program
prints `42`.

```rakit
fn main() -> i32 {
    let samples = [10, 13, 19]
    var total = 0
    for i in 0..samples.len {
        total += samples[i]
    }
    io.println(total)
    return 0
}
```

A [range loop](docs/language-v0.1.md#range-loops) evaluates its bounds
once, from left to right. The counter starts at the lower bound and stops
before the upper bound. Use `continue` to advance or `break` to exit.
Both run any deferred calls for the scopes they leave.

## List module dependencies

Use `--emit deps` to see which modules a program needs. For example,
the [telemetry program](examples/telemetry/main.rakit) imports a sensor
module that uses the standard math library.

```sh
./bin/rakitc --emit deps examples/telemetry/main.rakit
```

```text
std.math
sensors/scale.rakit
```

Each dependency appears once, before its importers. Local paths start
at the entry file's directory. The listing omits the entry file itself.

The [standalone dependency tool](examples/lexer/deps.rakit) is written in
Rakit. It uses [`fs.open_child`](docs/language-v0.1.md#opening-a-child-by-name)
to open each path component relative to a directory descriptor. Run it
on the same example, then compare both tools on `deps` itself.

```sh
./bin/rakitc examples/lexer/deps.rakit -o deps
./deps examples/telemetry/main.rakit
demo=$(mktemp -d)
./bin/rakitc --emit deps examples/lexer/deps.rakit -o "$demo/rust.txt"
./deps examples/lexer/deps.rakit > "$demo/rakit.txt"
diff -u "$demo/rust.txt" "$demo/rakit.txt"
```

An empty diff means the two listings match. The standalone tool parses
up to 256 modules, refuses symbolic links below the entry directory and
leaves name resolution to the Rust compiler. See the
[dependency limits](docs/compiler.md#list-module-dependencies). Use
`rakitc --check` to check types and borrows.

## Count bytes in a stream

The [frequency counter](examples/freq.rakit) reads a stream in 4 KiB
chunks. For each input byte it increments one of 256 counters with
`counts[buffer[i] as u32] += 1`. The first column shows the hexadecimal
byte value and the second shows the decimal count.

```sh
./bin/rakitc examples/freq.rakit -o freq
printf 'abracadabra' | ./freq
```

```text
61 5
62 2
63 1
64 1
72 2
```

For example, the byte `61` represents the letter `a`, which appears
five times. Run `./freq < examples/hello.rakit` to count the bytes in
a file. The tool also accepts binary data.

The arithmetic operators `+=`, `-=`, `*=`, `/=` and `%=` work on writable
integers, as do `&=`, `|=`, `^=`, `<<=` and `>>=`. Rakit computes the
destination once and saves its value before evaluating the right operand.
The ordinary overflow, division and shift checks apply. See
[compound assignment](docs/language-v0.1.md#compound-assignment) for details.

## Inspect the syntax tree

```sh
./bin/rakitc --emit ast examples/hello.rakit
```

```text
fn main() -> i32
  call io.println
    text "Hello, Rakit!"
  return
    integer 0
```

Indentation shows the parent of each expression. The string is an
argument to `io.println`, while the integer belongs to `return`.
Try `--emit ast examples/freq.rakit` and look for `assign +=` to see
how the parser groups the two index operations.

To compare both implementations, build the [Rakit AST tool](examples/lexer/ast.rakit)
and run it on the parser's own source. An empty diff means the listings match.

```sh
./bin/rakitc examples/lexer/ast.rakit -o ast
demo=$(mktemp -d)
./bin/rakitc --emit ast examples/lexer/syntax.rakit -o "$demo/rust.txt"
./ast < examples/lexer/syntax.rakit > "$demo/rakit.txt"
diff -u "$demo/rust.txt" "$demo/rakit.txt"
```

The standalone tool reads a single file up to 65,536 bytes and 8,192 tokens.
The Rust compiler resolves imports before printing its tree. Both views show
only the entry file. Use `--check` to check types and borrows.

## Inspect a module

Use `--emit outline` to find the constants, structs and functions in a
file, even if it has no `main`. Try the [sensor module](examples/telemetry/sensors/scale.rakit).

```sh
./bin/rakitc --emit outline examples/telemetry/sensors/scale.rakit
```

```text
27..35 pub const MAX_CODE
67..79 pub const REFERENCE_MV
104..111 pub struct Reading
235..245 pub fn millivolts
```

Each range covers the declaration's name in UTF-8 bytes. The first byte
is zero and the end is exclusive. The compiler resolves imports and parses
function bodies. Use `--check` on the entry program for type and borrow checks.

The [standalone outline tool](examples/lexer/outline.rakit) uses the Rakit
lexer and parser. It reads a single file from standard input and can
inspect a module without its dependencies. Compare the two listings.

```sh
./bin/rakitc examples/lexer/outline.rakit -o outline
demo=$(mktemp -d)
./bin/rakitc --emit outline examples/lexer/syntax.rakit -o "$demo/rust.txt"
./outline < examples/lexer/syntax.rakit > "$demo/rakit.txt"
diff -u "$demo/rust.txt" "$demo/rakit.txt"
```

An empty diff means the declarations match. The standalone tool accepts
up to 65,536 bytes and 8,192 tokens. It reports syntax errors by byte
offset and waits until the entire file parses before printing. It skips
name resolution and type checking. The [bootstrap compiler](docs/compiler.md#self-hosting-plan)
still uses its Rust parser.

### Guard an indexed read

Short-circuit `&&` and `||` let you check a bound before using an index.
This program prints `missing`, `CRLF` and `CR` on separate lines.
When an index is negative, `||` skips the second comparison. When the
index points to the final byte, `&&` skips the read of the next byte.

```rakit
fn inspect(data: &[u8], i: i32) -> i32 {
    if i < 0 || i >= data.len {
        io.println("missing")
    } else if data[i] == b'\r' && i + 1 < data.len && data[i + 1] == b'\n' {
        io.println("CRLF")
    } else if data[i] == b'\r' {
        io.println("CR")
    } else {
        io.println("other")
    }
    return 0
}

fn main() -> i32 {
    let data = "\r\n\r"
    inspect(data, -1)
    inspect(data, 0)
    inspect(data, 2)
    return 0
}
```

Both operands must have type `bool`. Comparisons bind more tightly than
`&&`, which binds more tightly than `||`. The same short-circuit rules
apply to [constant expressions](docs/language-v0.1.md#constants).

## Inspect individual tokens

Rakit can store structs in fixed arrays and lend a range of them to a
function. The [lexer written in Rakit](examples/lexer/main.rakit) uses
this feature to record the kind and byte range of each token. Compile
it and give it a line of source code.

```sh
./bin/rakitc examples/lexer/main.rakit -o tokens
printf 'let n = 0x2a\n' | ./tokens
```

```text
0..3 keyword let
4..5 name n
6..7 symbol =
8..12 integer 0x2a
```

Ranges count bytes from zero and exclude the end. The lexer preserves the
original spelling, including quotes and escapes. It skips comments and
whitespace. It accepts one UTF-8 source file on standard input, up to
65,536 bytes and 8,192 tokens. It checks the entire input before printing.

The bootstrap compiler still uses its Rust lexer. Compare both lexers
on the [Rakit scanner's own source](examples/lexer/scan.rakit).
If the listings match, `diff` prints nothing and exits with status 0.

```sh
demo=$(mktemp -d)
./bin/rakitc --emit tokens examples/lexer/scan.rakit -o "$demo/rust.txt"
./tokens < examples/lexer/scan.rakit > "$demo/rakit.txt"
diff -u "$demo/rust.txt" "$demo/rakit.txt"
```

### Update a record through a slice

This program prints `42`. The slice starts at the second record, so
`items[0]` in `increment` updates `counts[1]` in `main`.

```rakit
struct Count { code: u8, total: i32 }

fn increment(items: &mut [Count]) -> i32 {
    items[0].total = items[0].total + 1
    return items[0].total
}

fn main() -> i32 {
    var counts = [Count { code: 0, total: 0 }; 3]
    counts[1] = Count { code: 7, total: 41 }
    io.println(increment(&mut counts[1..]))
    return 0
}
```

Each element occupies `size_of(Count)` bytes. A repeated initializer
runs once and creates independent records. Read fields directly, borrow
a record with `&counts[i]` or replace it with a new value. See
[arrays of structs](docs/language-v0.1.md#arrays-of-structs) for the
rules on moves, packed layout and mutation.

## Write and copy files

Rakit can create files, append data and copy binary streams. The
`defer` statement schedules a call for the end of a block, so a function
can release resources even when it returns early.

Try the [append](examples/append.rakit) and [copy](examples/copy.rakit)
examples in a fresh directory. These commands leave the files available
for inspection.

```sh
./bin/rakitc examples/append.rakit -o append
./bin/rakitc examples/copy.rakit -o copy
demo=$(mktemp -d)
./append "$demo/events.log" "started"
./copy "$demo/events.log" "$demo/snapshot.log"
./append "$demo/events.log" "finished"
cat "$demo/events.log"
cat "$demo/snapshot.log"
```

```text
started
finished
started
```

The snapshot contains only the first entry. Running the same copy command
again exits with status 1 and leaves the snapshot intact. `fs.create`
requires a new path. `fs.append` creates a missing file and places each
write at the end of an existing file.

### Schedule cleanup at block exit

```rakit
import std.fs

fn write_message(path: &[u8]) -> i32 {
    let fd = fs.create(path)
    if fd < 0 { return 1 }
    defer fs.close(fd)
    if fs.write_all(fd, "Hello, Rakit!\n") < 0 { return 1 }
    return 0
}

fn main() -> i32 {
    return write_message("greeting.txt")
}
```

Each path after `defer` closes the descriptor on a normal return.
Arguments are evaluated immediately. The block executes deferred calls in
reverse order and discards their results. The [copy example](examples/copy.rakit)
closes its destination explicitly so it can report a close error. A failed
write can leave partial data. Traps skip deferred calls.

See [deferred calls](docs/language-v0.1.md#deferred-calls) and
[file input and output](docs/language-v0.1.md#file-input-and-output) for
details.

## Read arguments and files

Rakit programs can read command-line arguments, open files by path and
send diagnostics to standard error. Text literals now work as immutable
byte slices. The [cat](examples/cat.rakit) and [head](examples/head.rakit)
examples put these features together. Compile both and use a pipeline
to show the first two lines of a Rakit source file.

```sh
./bin/rakitc examples/cat.rakit -o cat
./bin/rakitc examples/head.rakit -o head
./cat examples/hello.rakit | ./head 2
```

```text
fn main() -> i32 {
    io.println("Hello, Rakit!")
```

`./cat` accepts several paths and reads standard input when given no
arguments or a single dash. It reports errors to standard error and
continues with the next file. `./head` accepts an optional decimal line
count, defaults to 10 and rejects counts outside the `u32` range.

### Use an argument as a path

This program prints how many bytes it read in the first block. Pass it
one path. It checks the result of each operation and closes the file
even when the read fails.

```rakit
import std.env
import std.fs

fn main() -> i32 {
    if env.arg_count() != 2 {
        io.write_err("Expected one path\n")
        return 2
    }
    let path = env.arg(1)
    let fd = fs.open(path)
    if fd < 0 {
        io.write_err("Could not open ")
        io.write_err(path)
        io.write_err("\n")
        return 1
    }
    var buffer: [u8; 4096] = [0; 4096]
    let n = fs.read(fd, &mut buffer[..])
    let closed = fs.close(fd)
    if n < 0 { return 1 }
    if closed < 0 { return 1 }
    io.println(n)
    return 0
}
```

`env.arg_count()` includes the program name at index 0. Both `env.arg(1)`
and a text literal have type `&[u8]`. Indexing and `.len` work in bytes.
Arguments preserve the original Linux bytes, including non-UTF-8 names.

The [file functions](docs/language-v0.1.md#file-input-and-output) return negative
Linux error numbers on failure. A read can return fewer bytes than the
buffer holds. To copy a whole file, keep reading until a nonempty read
request returns zero, as shown in [cat.rakit](examples/cat.rakit).

## Stream data through a pipe

Rakit programs can read and write binary data through standard input
and output. The [uppercase filter](examples/upper.rakit) changes only
ASCII letters. The [word counter](examples/wc.rakit) counts line feeds,
words separated by ASCII whitespace, and bytes. Both reuse a 4 KiB buffer
and accept input larger than the buffer.

```sh
./bin/rakitc examples/upper.rakit -o upper
./bin/rakitc examples/wc.rakit -o wc
printf 'Hello, Rakit!\nTwo words\n' | ./upper
```

```text
HELLO, RAKIT!
TWO WORDS
```

Pipe the same input through both programs.

```sh
printf 'Hello, Rakit!\nTwo words\n' | ./upper | ./wc
```

```text
2
4
24
```

### Borrow a byte range

This complete program copies standard input to standard output, including
null bytes and data that is not valid UTF-8.

```rakit
fn main() -> i32 {
    var buffer: [u8; 4096] = [0; 4096]
    while true {
        let n = io.read(&mut buffer[..])
        if n == 0 { break }
        io.write(&buffer[..n])
    }
    return 0
}
```

- `[0; 4096]` fills a fixed array with zeroes. A repeat initializer
  evaluates its first expression once.
- `&mut buffer[..]` lends the whole array to `io.read` as a writable slice.
  The call returns the number of bytes received. A short read can occur
  before the end of input.
- `&buffer[..n]` lends the first `n` bytes to `io.write` as a shared slice.
  The call writes the entire range without appending a newline.

A slice carries an address and a length. Creating one leaves the data in
place. The compiler checks literal bounds against known lengths. An invalid
range at runtime exits with status 103. See [slices and ranges](docs/language-v0.1.md#slices-and-ranges)
and [byte input and output](docs/language-v0.1.md#byte-input-and-output).

## Organize a multi-file program

Programs can span several source files. The [telemetry example](examples/telemetry/main.rakit)
reads a channel and converts its 10-bit sample to millivolts. Its entry file
imports the [conversion module](examples/telemetry/sensors/scale.rakit) as
`adc`. That module uses `std.math` to clamp the reading before scaling it.

```rakit
import sensors.scale as adc

const MIDPOINT: u16 = ((adc.MAX_CODE + 1) / 2) as u16

fn main() -> i32 {
    let sample = adc.Reading { channel: 3, raw: MIDPOINT }
    io.println("Channel")
    io.println(sample.channel)
    io.println("Millivolts")
    io.println(adc.millivolts(&sample))
    return 0
}
```

```sh
./bin/rakitc examples/telemetry/main.rakit -o telemetry
./telemetry
```

```text
Channel
3
Millivolts
1652
```

Each dotted path starts in the entry file's directory. Here
`sensors.scale` resolves to `sensors/scale.rakit`. Only declarations
marked `pub` are visible through the alias. Imported modules can share
dependencies and the compiler loads each module path once.

The compiler computes `MIDPOINT` as 512 at compile time. The `as u16`
conversion checks that the result fits. An out-of-range cast in a constant
fails compilation. In a function, a failed cast exits with status 106.

### Embedded standard library

The compiler includes the standard modules. You can copy `bin/rakitc` to a
different directory and use the same imports. Five modules include Rakit
source. The compiler provides the low-level file and process operations.

| Import | Available operations |
| --- | --- |
| [`std.math`](std/math.rakit) | `min`, `max` and `clamp` for `i32`, `magnitude` from `i32` to `u32`, and `gcd` for `u64` |
| [`std.bits`](std/bits.rakit) | `WIDTH`, `count_ones`, `is_power_of_two`, `rotate_left` and `rotate_right` for 64-bit unsigned integers |
| [`std.ascii`](std/ascii.rakit) | `LF`, `SPACE`, `is_alpha`, `is_digit`, `is_space`, `to_lower`, `to_upper` and decimal `parse_u32` |
| [`std.bytes`](std/bytes.rakit) | `find`, `count`, `equal` and `fill` on byte slices |
| [`std.env`](docs/language-v0.1.md#process-arguments) | `arg_count` and `arg` for command-line arguments |
| [`std.fs`](docs/language-v0.1.md#file-input-and-output) | `open`, `open_child`, `create`, `append`, `read`, `write`, `close` and two [Rakit helpers](std/fs.rakit), `write_all` and `copy` |
| `std.io` | `read`, `write` and `write_err` for byte slices, `println` for shared byte slices and scalars. The `io` name also works without an import. |

The [letter counter](examples/stdlib.rakit) uses a bit mask to count the
distinct letters in six ASCII bytes, ignoring case. It prints **5**.

```sh
./bin/rakitc examples/stdlib.rakit -o stdlib
./stdlib
```

See [modules and visibility](docs/language-v0.1.md#modules-and-visibility),
[constants](docs/language-v0.1.md#constants) and
[checked integer casts](docs/language-v0.1.md#checked-integer-casts) for the
language rules.

## Inspect memory layout and bits

Rakit supports signed and unsigned integers at 8, 16, 32 and 64 bits.
Write hexadecimal values with `0x` and use `&`, `|`, `^`, `~`, `<<` and `>>`
to operate on the bits of the declared type. Arithmetic checks overflow at
that width. Negative or out-of-range shift counts exit with status 105.

The [layout example](examples/layout.rakit) compares two versions of a header.
Both contain a one-byte flag field, a four-byte sequence number and a
two-byte length. The packed version places the sequence number immediately
after the flags.

```sh
./bin/rakitc --emit layout examples/layout.rakit
```

```text
Header (size 12, align 4)
  +0  flags: u8
  +4  sequence: u32
  +8  length: u16
PackedHeader (size 7, align 1)
  +0  flags: u8
  +1  sequence: u32
  +5  length: u16
```

Use `size_of`, `align_of` and `offset_of` inside a program to check the
same layout. This example extracts a version number from the high four
bits and tests the lowest bit of a flag byte.

```rakit
packed struct Header {
    flags: u8,
    sequence: u32,
    length: u16,
}

fn main() -> i32 {
    let h = Header { flags: 0xA1, sequence: 42, length: 512 }
    io.println(h.flags >> 4)
    io.println(h.flags & 0x01 != 0)
    io.println(offset_of(Header, sequence))
    return 0
}
```

It prints `10`, `true` and `1` on separate lines. Packed fields can be
unaligned on x86-64. Packing preserves the target's native byte order.

## Modify an array through a reference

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
| [hex.rakit](examples/hex.rakit) | Encode bytes as hex or decode pairs with `-d` | 0 on success, 1 for malformed hex, 2 for usage |
| [freq.rakit](examples/freq.rakit) | Count byte frequencies with indexed compound assignment | 0 |
| [lexer/symbols.rakit](examples/lexer/symbols.rakit) | Index a project and check references to local exports | 0 on success, 1 for input or import errors, 2 for usage or storage limits |
| [lexer/deps.rakit](examples/lexer/deps.rakit) | Read a project and list its dependencies in load order | 0 on success, 1 for invalid input or imports, 2 for usage or storage limits |
| [lexer/ast.rakit](examples/lexer/ast.rakit) | Parse a file and walk the retained syntax tree | 0 on success, 1 for invalid input, 2 for capacity limits |
| [lexer/outline.rakit](examples/lexer/outline.rakit) | Parse a single file and list declarations in source order | 0 on success, 1 for invalid syntax or input, 2 for capacity limits |
| [lexer/main.rakit](examples/lexer/main.rakit) | Scan UTF-8 input and list tokens with byte ranges | 0 on success, 1 for invalid source, 2 for capacity limits |
| [copy.rakit](examples/copy.rakit) | Copy a file into a new destination with a 16 KiB buffer | 0 on success, 1 on I/O failure, 2 for invalid arguments |
| [append.rakit](examples/append.rakit) | Append a line to a log file | 0 on success, 1 on I/O failure, 2 for invalid arguments |
| [cat.rakit](examples/cat.rakit) | Concatenate files and standard input in argument order | 0 on success, 1 on input failure |
| [head.rakit](examples/head.rakit) | Read the first N lines from standard input | 0 on success, 2 for invalid arguments |
| [wc.rakit](examples/wc.rakit) | Count lines, words and bytes across read boundaries | 0 |
| [upper.rakit](examples/upper.rakit) | Convert ASCII to uppercase in place and stream the result | 0 |
| [telemetry/main.rakit](examples/telemetry/main.rakit) | Convert a sensor reading using a local module and checked casts | 0 |
| [stdlib.rakit](examples/stdlib.rakit) | Count letters using `std.ascii` and `std.bits` | 0 |
| [layout.rakit](examples/layout.rakit) | Compare struct layouts and update packed fields | 0 |
| [bitset.rakit](examples/bitset.rakit) | Set and count bits in a 64-bit channel mask | 0 |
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
| `--emit tokens` | List byte ranges, kinds and spelling for the entry file without parsing or loading imports |
| `--emit deps` | List each imported module once in dependency order, excluding the entry file |
| `--emit symbols` | List local project declarations with qualified names and file-relative byte ranges |
| `--emit outline` | Parse the file and its imports, then list declarations from the entry file in source order |
| `--emit ast` | Print the entry file's syntax tree after parsing and import resolution |
| `--emit layout` | Print struct sizes, alignment and byte offsets in declaration order |
| `--emit ir` | Print the typed intermediate representation |
| `--emit asm` | Print NASM assembly |
| `--emit exe` | Build a native program, the default mode |
| `-o PATH` | Select a destination for text output or the executable |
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

Version 0.0.12 supports multi-file programs with integer and boolean values,
compile-time constants, mutable locals, fixed arrays of scalars or structs, scoped
references, borrowed slices, functions, recursion, branches, loops,
deferred calls, command-line arguments, standard streams and file I/O.
Generated programs use Linux system calls and require no C runtime or
garbage collector.

Text literals and command-line arguments provide read-only byte slices
that live for the duration of the process. For local storage, the compiler
uses lexical borrow scopes and treats each array or struct as one region.
It rejects reference returns and moves of outer aggregates inside
loops. Struct fields must be scalars. Pass structs by reference to functions.
Raw pointers, heap allocation, growable strings, random-access file I/O,
inline assembly and self-hosting remain future work. See the
[language draft](docs/language-v0.1.md) for implementation limits.
