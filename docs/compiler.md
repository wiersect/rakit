# Inside rakitc 0.0.12

The Rust bootstrap compiler builds a Rakit entry file and its imports into
one Linux x86-64 program. The [library](../src/lib.rs) exposes seven entry points.

| Entry point | Imports | Result |
| --- | --- | --- |
| `token_listing(&str)` | None | A text listing of tokens or a `Diagnostic` |
| `dependencies_file(path)` | Standard and local modules | A dependency listing in load order or an error string |
| `symbols_file(path)` | Standard and local modules | A qualified declaration listing for the local project or an error string |
| `outline_file(path)` | Standard and local modules | A source-ordered declaration listing or an error string |
| `ast_file(path)` | Standard and local modules | An indented syntax tree for the entry file or an error string |
| `compile(&str)` | Embedded standard modules | A checked `Program` or a `Diagnostic` |
| `compile_file(path)` | Standard and local modules | A checked `Program` or an error string identifying the source file |

A checked program exposes `layout()`, `ir()` and `assembly()`. The driver
uses `compile_file` for program checks, layout, IR, assembly and native
builds. Only native builds invoke external tools.

## Compilation path

| Stage | Source | Responsibility |
| --- | --- | --- |
| Module loading | [modules.rs](../src/modules.rs) | Read UTF-8 sources, track their byte ranges and visit dependencies |
| Tokenization | [lexer.rs](../src/lexer.rs) | Recognize tokens and preserve byte ranges in UTF-8 input |
| Parsing | [parser.rs](../src/parser.rs), [ast.rs](../src/ast.rs) | Build a syntax tree with source spans and operator precedence |
| Syntax inspection | [tree.rs](../src/tree.rs) | Render an outline or walk the parsed entry file in source order |
| Name resolution | [modules/resolve.rs](../src/modules/resolve.rs) | Check visibility and qualify names across modules |
| Built-in functions | [builtins.rs](../src/builtins.rs) | Share exported names, signatures and IR instructions for process and I/O operations |
| Struct layout | [layout.rs](../src/layout.rs) | Compute field offsets, size and alignment in bytes |
| Constant evaluation | [constants.rs](../src/constants.rs) | Resolve dependencies and evaluate typed scalar constants |
| Semantic analysis | [check.rs](../src/check.rs) | Resolve signatures and bindings, check types and control flow, and lower expressions |
| Calls and cleanup | [calls.rs](../src/check/calls.rs) | Check argument types, retain deferred borrows and emit cleanup paths |
| Storage and borrowing | [check/storage.rs](../src/check/storage.rs) | Check moves, borrows and writes, and lower array, struct and reference operations |
| Arrays and slices | [check/sequences.rs](../src/check/sequences.rs), [backend/sequences.rs](../src/backend/sequences.rs) | Check element types and ranges, fill repeated arrays and calculate addresses |
| Typed IR | [ir.rs](../src/ir.rs) | Represent values and addresses as numbered slots and control flow as branches and labels |
| Code generation | [backend.rs](../src/backend.rs), [arithmetic.rs](../src/backend/arithmetic.rs) | Lay out stack frames and emit NASM instructions, calls and runtime checks |
| Output | [main.rs](../src/main.rs) | Write text or invoke NASM and GNU ld, then install the result |
| Error reporting | [diagnostic.rs](../src/diagnostic.rs) | Show the filename, one-based location, source line and caret range |

## Compare token streams

`rakitc --emit tokens` reads just the named file. It accepts incomplete
syntax and unresolved imports as long as the input is lexically valid.
Each line contains a half-open byte range, a token kind and the exact
source spelling. The listing omits whitespace, comments and the internal
end-of-file marker. For example, `"é"` at the beginning of a file
produces `0..4 text "é"` because the character between the quotes occupies
two UTF-8 bytes.

The [Rakit example](../examples/lexer/main.rakit) checks
[UTF-8](../examples/lexer/utf8.rakit), then passes the source and a
mutable slice of 8,192 records to [the scanner](../examples/lexer/scan.rakit).
It keeps the bytes in a single 64 KiB buffer. Each `Token` stores two
`i32` offsets and a `u8` kind. With trailing padding the record occupies
12 bytes, so the token array takes 96 KiB. Printing borrows each spelling
from the input using the recorded offsets. The scanner reports lexical
errors by byte offset and rejects an input that overflows either buffer
before producing a listing. The Rust lexer uses growable storage.

## Compare declaration outlines

`rakitc --emit outline` loads the entry file and its imports. The Rust
parser builds the syntax tree and the resolver qualifies imported names.
The loader assigns the entry file the first range of source offsets.
Filtering declaration names to this range excludes imports. Sorting by
name offset restores source order across the separate constant, struct
and function tables. Each line gives the byte range of the name, visibility
when public, declaration kind and name. This mode stops before constant
evaluation, type checking and IR generation, so no `main` is required.

The [Rakit outline tool](../examples/lexer/outline.rakit) reads one file
from standard input. It walks the children of the module root to locate
the declarations. The [AST tool](../examples/lexer/ast.rakit) walks the
same tree down to individual expressions.

## Inspect a syntax tree

Run `rakitc --emit ast examples/freq.rakit` to see how the parser groups
operations. Each child is indented by two spaces under its parent. In
`counts[buffer[i] as u32] += 1`, the target and the right operand are
siblings. The cast belongs to the index expression.

```text
assign +=
  index
    name counts
    cast u32
      index
        name buffer
        name i
  integer 1
```

The [Rust renderer](../src/tree.rs) takes the tree shape from the parsed
module. It uses spans to recover original token spellings, including
import aliases, hexadecimal literals and text escapes. It normalizes
spacing in signatures and omits comments, imports and redundant parentheses.
An `else if` appears as a nested `if`. A bare empty `else` has no child
statements and is omitted. Like `--emit outline`, this mode stops before
type checking. It works on library files without a `main` function.

### How the Rakit parser stores nodes

The [standalone frontend](../examples/lexer/frontend.rakit) shares
[input handling](../examples/lexer/input.rakit) and tokenization with
the lexer. The [tag classifier](../examples/lexer/tags.rakit) assigns
one byte to each token. The [parser](../examples/lexer/syntax.rakit)
uses recursive descent for statements and precedence climbing for
expressions. It bounds expression height and block nesting at 64 levels.

Each [node](../examples/lexer/tree.rakit) uses one distinct token index
as its ID. A binary node uses the operator token. A declaration uses
the first token of its header. Its `end` field points just past the label
tokens. The links `first`, `last` and `next` connect children and siblings,
with −1 for a missing link. Keeping the last child lets the parser append
a sibling in constant time. A node occupies 20 bytes on x86-64, including
padding. The table has 8,192 token slots and one extra module root.

After a successful parse, the [renderer](../examples/lexer/render.rakit)
visits each node before its children. It loops over siblings so the number
of statements in a block does not increase the call depth. A syntax error
produces a byte offset on standard error and no partial tree.

The parser retains import nodes at the start of the module. The standalone
outline and AST tools skip these nodes and read only the entry source.
The project tools use their token ranges to recover paths and aliases.
The symbol tool also checks references to local exports. All tools
leave type checking and borrowing to the bootstrap compiler. The
[comparison tests](../tests/lexer_parity.rs) check token listings, declaration
outlines, syntax trees, dependencies and symbols for every example and
standard module.

## List module dependencies

`rakitc --emit deps` runs the regular loader and resolver. The loader
visits imports in source order and records a module after its dependencies
have loaded successfully. Cached modules already have a line in the list.
The listing omits the entry file and uses original module names regardless
of aliases. Standard modules keep dotted names such as `std.math`.
Local modules use paths such as `sensors/scale.rakit` relative to the entry
directory. A file with no imports produces an empty listing. This mode
needs neither a `main` function nor a native toolchain. Type and borrow
checks run separately with `--check`.

The [Rakit dependency tool](../examples/lexer/deps.rakit) takes an entry
path on the command line. Its [project loader](../examples/lexer/project.rakit)
opens the parent directory once, then looks
up the entry filename and each component of an import with `fs.open_child`.
This rejects symbolic links below the entry directory. The Rust loader
allows links whose targets stay inside the entry directory.

The tool parses one local file at a time. It stores each distinct path
once in a [module graph](../examples/lexer/graph.rakit) and records the
imports of each file in source order. All seven current standard modules
are leaves, so the tool can recognize their names without opening their
sources. After discovery, a depth-first traversal builds the output order.
A visit to an active module reports a cycle. A completed module stores its
subtree depth so a longer chain through a shared dependency still counts
toward the nesting limit. Output begins only after traversal succeeds.

| Standalone `deps` limit | Maximum |
| --- | --- |
| Source per file | 65,536 bytes and 8,192 tokens |
| Modules including the entry and standard modules | 256 |
| Imports across all files | 4,096 |
| Single normalized import path | 4,095 bytes |
| Stored paths including the entry filename | 65,536 bytes |
| Import chain including the entry | 64 modules |

The tool exits with 1 on input, syntax or import errors, including cycles
and excessive nesting. It exits with 2 for incorrect usage or exhausted
storage. The Rust loader shares the depth limit and allocates its module
tables dynamically.

## Index project symbols

`rakitc --emit symbols` uses the same loader as `--emit deps`. After
resolving a module, the loader passes its declarations to the
[outline renderer](../src/tree.rs) before merging them into the program.
Each declaration already has a qualified name. Subtracting the module's
source base from the name span gives a half-open range in the original
file. The range covers only the identifier. The module path in the
listing is the path used to import the file, independent of aliases.

Each local module appears once, after its dependencies. The entry file
comes last and its declarations have no prefix. Within a file, public
and private declarations appear in source order. An entry with no local
imports has the same listing as `--emit outline`. Embedded standard
modules participate in resolution and have no rows in the listing.

The [standalone symbol tool](../examples/lexer/symbols.rakit) shares the
Rakit project loader and its limits. It builds an [index](../examples/lexer/index.rakit)
in two phases.

1. For each file, save the declarations and their visibility. Use syntax
   nodes to distinguish function calls, struct constructors, type
   annotations and field expressions. When a field's base is an import
   alias, the member can name a constant or a type in a layout query.
   Resolve aliases to module IDs while the source is still available.
   Save each requested member's name, byte offset and expected kind.
2. After checking the graph for cycles, look up each request in the
   target module's public declarations. A packed struct satisfies a
   struct request. A user-defined function named `size_of`, `align_of`
   or `offset_of` can also accept a constant as its first argument.
   A missing, private or wrong-kind member produces a diagnostic before
   the tool writes any listing.

The index holds 8,192 records and 65,536 bytes of identifier text across
the project. Each declaration and each recorded use of a local import
counts separately. The tool exits with 2 if either table fills and
another record or byte is needed. Syntax, graph and reference errors
return 1. The tool skips standard library member lookup, local scope
checks and type checking. The Rust compiler remains responsible for
full name resolution and program validation.

## Loading and resolving imports

The [telemetry entry file](../examples/telemetry/main.rakit) begins with
`import sensors.scale as adc`. The loader resolves that path to
[sensors/scale.rakit](../examples/telemetry/sensors/scale.rakit) relative
to the entry file's directory. Nested imports use the same root.
The loader checks the resolved file path, rejects paths outside
that root and reports import cycles. It caches each dotted module path
and limits the active import chain to 64 modules including the entry.
Every source gets its own range of byte offsets. The file API maps
diagnostic spans back to the corresponding source before rendering them.

The compiler embeds the Rakit sources for [std.math](../std/math.rakit),
[std.ascii](../std/ascii.rakit), [std.bits](../std/bits.rakit),
[std.bytes](../std/bytes.rakit) and [std.fs](../std/fs.rakit). Editing
these files requires rebuilding the compiler.

The loader adds the intrinsic exports of `std.env`, `std.fs` and `std.io`
from the built-in function table to any functions declared in Rakit.
After resolving aliases, the checker uses each function's signature to
check arguments and borrows. It emits the corresponding IR instruction
for a built-in function. The parser also recognizes
the `io` prefix without an import and handles `io.println` as a statement.

The loader processes dependencies before their importers. Each module
exports its `pub` functions, structs and constants. An alias is local to the
importing file. For example, after `import std.math as m`, a call to
`m.min` resolves to `std.math.min`. Its assembly symbol is
`rakit_fn_std.math.min`. The backend assigns a short numeric symbol to
qualified names longer than 240 bytes. All loaded functions share one
assembly file, including unused functions.

## Checking the program

The parser collects struct names in declaration order before parsing the
module. Functions can use a type declared later in the file. The parser
uses precedence climbing for binary operators and limits both recursive
descent and tree height. A long left-associative expression can produce a
deep tree even when the parser uses little stack.

The syntax tree uses `Element` for the contents of arrays, fixed array
references and slices. `Element::Scalar` holds a scalar type.
`Element::Struct` holds the index of a declaration in the program's
struct table. Two declarations with identical layouts still denote
different types. The resolver checks this index when a public signature
mentions a struct, including through a slice or array reference, and
rejects private types.

The checker collects signatures before checking bodies, so functions can
call one another in any order. It checks each initializer before introducing
the binding into its scope. Every function must return a scalar on all
paths. A `return`, `break` or `continue` ends the current path. The checker
rejects unreachable statements and treats both `while` and `for` bodies
as potentially skipped.

### Compile-time constants and runtime casts

The compiler computes struct layouts first so constants can use
`size_of`, `align_of` and `offset_of`. It evaluates every constant,
including unused declarations. Forward references are allowed. The
evaluator rejects cycles, dependency chains deeper than 128 constants
and function calls in initializers. It caches each value with its type
and bit pattern. A use in a function becomes a `const` instruction.

For `&&` and `||`, dependency analysis visits both operands. When the
left value determines the result, the evaluator checks the right side
without performing arithmetic or conversions. This mode also applies
inside nested logical expressions. Invalid types and cyclic dependencies
still produce diagnostics. Each named constant is evaluated separately,
including constants referenced only from a skipped operand.

Inspect the telemetry program to see where each cast happens.

```sh
./bin/rakitc --emit ir examples/telemetry/main.rakit
```

In the entry file, `const MIDPOINT: u16 = ((adc.MAX_CODE + 1) / 2) as u16`
uses the imported constant `MAX_CODE` with value 1023. The evaluator
computes 512 and checks that it fits in `u16`. In `main`, the resulting
instruction is `%1: u16 = const 512`.

In `millivolts`, the input comes from a field. The first six instructions
read it, convert it to `i32` and call the imported clamp function.

```text
fn sensors.scale.millivolts(%0: &struct#0) -> u16 {
  %1: &u16 = field_addr %0 + 2
  %2: u16 = load %1
  %3: i32 = cast_checked %2
  %4: i32 = const 0
  %5: i32 = const 1023
  %6: i32 = call std.math.clamp(%3, %4, %5)
```

The `as` operator preserves the integer's mathematical value. A constant
such as `const LIMIT: u8 = 256 as u8` fails to compile. Evaluating the
same cast in a function exits with status 106. Casts accept only integer
types. The operand is evaluated once, with its own type. An untyped
literal defaults to `i32` before the cast.

The backend extends the source into `rax` according to its signedness.
For a signed-to-signed narrowing cast, it sign-extends the low destination
bits and compares the result with the original. Other narrowing casts
use an unsigned comparison against the destination maximum, which also
rejects negative inputs. For equal-width conversions between signed and
unsigned types, the top bit must be clear. Widening a signed value to an
unsigned type requires a nonnegative input. In the example, every `u16`
fits in `i32`, so zero extension suffices.

## Inspect a struct layout

Run these commands from the project root. Both check the complete
program and print text without invoking NASM or the linker.

```sh
./bin/rakitc --emit layout examples/layout.rakit
./bin/rakitc --emit ir examples/layout.rakit
```

The [layout example](../examples/layout.rakit) declares the same fields
in a regular struct and a packed struct. The first command reports byte
offsets from the start of each struct.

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

Fields are scalars and stay in declaration order. A regular struct aligns
each field to its width in bytes, then rounds the total size up to the
largest field alignment. `Header` has three padding bytes before
`sequence` and two at the end. A `packed struct` uses alignment 1 for
every field and the whole struct. The x86-64 backend can load and store
the unaligned `sequence` directly. The layout pass rejects structs larger
than 1 MiB.

The second command shows how the checker uses these offsets. Its output
starts with `struct#0 = Header` and `struct#1 = PackedHeader`. In `main`,
the checker evaluates field initializers in source order and records each
value slot with its byte offset in `InitStruct`.

```text
  %0: u8 = const 160
  %1: u32 = const 42
  %2: u16 = const 512
  %3: struct#1 = {+0: %0, +1: %1, +5: %2}
  %4: &mut struct#1 = address %3
  %5: i32 = call mark_ready(%4)
```

The `sequence` value in `%1` starts one byte into the packed object in
`%3`. Reading or writing a field uses `field_addr` followed by `load` or
`store`. The queries `size_of(Header)`, `align_of(Header)` and
`offset_of(PackedHeader, sequence)` lower to `i32` constants 12, 4 and 1.
No runtime lookup is necessary.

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

The type of the operands determines the register width and which flag the
backend tests. Checked signed addition branches on overflow with `jo`.
Checked unsigned addition branches on carry with `jc`. With `i32` inputs,
`add.wrap(a, b)` keeps the low 32 bits and omits the branch.

## Integer widths and checks

Decimal and hexadecimal literals take their type from context and default
to `i32`. Both operands must have the same type, including the count in a
shift. The checker tests a literal's magnitude before applying the sign,
so `let n: i8 = -128` fits. The IR stores each constant as a `u64` bit
pattern masked to its declared width. The text renderer interprets the
sign bit at that width when printing signed constants.

The backend selects instructions for the operand width directly.

| Types | Bytes | Left operand and result | Right operand |
| --- | ---: | --- | --- |
| `i8`, `u8` | 1 | `al` | `cl` |
| `i16`, `u16` | 2 | `ax` | `cx` |
| `i32`, `u32` | 4 | `eax` | `ecx` |
| `i64`, `u64` | 8 | `rax` | `rcx` |

- Checked subtraction uses the same flag rules as addition. Signed
  negation checks overflow. Multiplication uses `imul` for signed inputs
  and `mul` for unsigned inputs. Both checked forms test overflow.
  `add.wrap`, `sub.wrap` and `mul.wrap` keep the low bits at the operand width.
- Division and remainder check for zero and for the signed minimum
  divided by −1 before issuing `div` or `idiv`. The latter case traps for
  both operators. Byte division returns the remainder in `ah`. Wider
  divisions use `dx`, `edx` or `rdx`.
- `&`, `|`, `^` and `~` operate on the declared number of bits. Shifts compare
  the full count against that width using an unsigned comparison. This
  catches negative counts and oversized counts before x86 masks `cl`.
  Left shift uses `shl`. Right shift uses `sar` for signed integers and
  `shr` for unsigned integers.
- Comparisons use the operand width and signedness. The backend writes
  the condition to `al` and zero-extends it into `eax`, producing a
  four-byte `bool` with value 0 or 1.

The release profile optimizes the Rust compiler itself. It leaves these
Rakit arithmetic semantics unchanged.

## Storage and control flow

A scalar `var` owns a separate slot. The IR uses `copy` to initialize it,
assign to it and capture its current value on a read. In an expression
such as `x + increment(&mut x)`, the left operand keeps the value of `x`
from before the call.

For a compound assignment the checker computes the target once, including
any calls and bounds checks in its index. It saves the old value before
evaluating the right operand. The ordinary binary instruction applies the
target type's checks, then a single store or copy updates the destination.
For example, `rakitc --emit ir examples/freq.rakit` shows the counter address
in `%18`. The load and store both use that same address.

```text
%18: &mut u64 = index_checked %1, %17
%19: u64 = load %18
%20: u64 = const 1
%21: u64 = Add %19, %20
store %21 -> %18
```

IR labels are local to each function. An `if_false` instruction skips the
true branch or exits a loop. The checker tracks the innermost loop's
targets for `continue` and `break`. Slots are allocated once per function
call and reused across iterations.

For `for i in start..end`, the checker evaluates the lower bound and
copies it into a fresh counter slot before evaluating the upper bound.
It binds `i` as an immutable name in the body. Both bounds run once,
before the first `i < end` test. Fallthrough and `continue` advance the
counter by one before the next test. The strict comparison guarantees
the increment fits even when the upper bound is the type's maximum.
An empty range jumps straight to the exit.

The parser represents `else if` as one nested conditional in the preceding
`else` block. It follows the same scope, move and cleanup rules as an
explicitly nested branch. A logical expression first copies its left
operand to a fresh boolean slot. For `&&`, a false value jumps to the end.
For `||`, a false value branches to the right operand and a true value
jumps to the end. Only the path that evaluates the right operand replaces
the saved result. Both paths have the same result slot at the join.

Arrays and structs occupy inline storage. Binding either to a new name
transfers its slot and invalidates the old name without copying the data.
At a branch join, the original binding is unavailable if any path reaching
the join moved it. The checker rejects moves of an outer array or struct
inside a loop.

An array initializer or an indexed replacement can take a fresh struct
literal or move a named struct into the array. In `[seed; 3]`, the checker
consumes `seed` once and each element gets independent storage. Moving
`items[i]` out of an array or slice would leave a hole, so the checker
rejects that operation. Use `&items[i]` to borrow the struct or read a
scalar field such as `items[i].tag`.

The checker tracks shared and exclusive borrows by owner slot. A borrow
of one element covers the whole array, and a borrow of one field covers
the whole struct. For `&mut items[i].tag`, the temporary element pointer
locates the field while the exclusive borrow covers all of `items`.
A named borrow lasts until its block ends. A temporary
reference argument stays borrowed through the remaining arguments and
the call. Functions receive arrays and structs by reference and return
only scalars. These rules require no runtime borrow table.

## Lowering deferred calls

The [call checker](../src/check/calls.rs) prepares a call by evaluating
its arguments left to right into typed slots. For an ordinary call, the
checker emits the call instruction immediately and releases temporary
argument borrows. For `defer`, it keeps the prepared instruction and
retains the borrows until the block ends. Reading a mutable scalar makes
a snapshot in a separate slot. Reference arguments keep their addresses.

The checker remembers the number of pending calls on entry to each block
and loop. Fallthrough emits the block's calls in reverse order. A `break`
or `continue` runs calls registered since the current iteration began,
then branches to the appropriate target. A `break` exits the loop and
a `continue` reaches the `while` condition or the `for` increment.
A `return` with pending calls first copies the scalar result into a
dedicated slot. It runs all pending calls before returning the saved value.

The checker builds these early-exit paths after the main body of the
function. Jumps to the same destination reuse the portion of the path
that runs the same pending calls. This keeps the emitted instruction count
linear when a function alternates deferred calls with conditional returns.
The compiled program needs no runtime cleanup stack. Traps and signals
bypass these paths.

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
For this fixed array reference, the length is part of the type, so `.len`
lowers to an `i32` constant.
The callee's IR separates address calculation from the scalar read.

```text
fn get(%0: i32, %1: &[i32; 2]) -> i32 {
  %2: &i32 = index_checked %1, %0
  %3: i32 = load %2
  return %3
}
```

Indices must be `i32` or `u32`. The checker rejects negative literal
indices and literals beyond a known bound. The backend checks each
emitted `index_checked` before forming the address. The unsigned `jae`
branch catches both negative `i32` indices
and values at or above the length.

```asm
mov eax, [rbp - 4]
cmp eax, 2
jae rakit_bounds
mov rcx, [rbp - 16]
lea rax, [rcx + rax * 4]
```

The multiplier in `lea` is the element width in bytes. An array of `u8`
uses 1 and an array of `i64` uses 8. The same bounds check protects
writes through `store` and borrows of elements.

## Indexing and replacing structs

The stride of a struct array is its element's full size, including any
trailing padding. An array of `Header` uses 12 bytes per element. An array
of `PackedHeader` uses 7. The same stride applies to slices, whose length
always counts elements.

This program returns 42. The slice starts at `pairs[1]`, so writing to
`xs[1]` replaces `pairs[2]`.

```rakit
packed struct Pair { tag: u8, value: u16 }

fn update(xs: &mut [Pair], i: i32) -> u16 {
    xs[i] = Pair { tag: 3, value: 42 }
    return xs[i].value
}

fn main() -> i32 {
    let seed = Pair { tag: 1, value: 0 }
    var pairs = [seed; 3]
    return update(&mut pairs[1..], 1) as i32
}
```

In `update`, the checker emits the destination bounds check before
evaluating the replacement. The final field read has its own bounds check.

```text
fn update(%0: &mut [struct#0], %1: i32) -> u16 {
  %2: &mut struct#0 = index_checked %0, %1
  %3: u8 = const 3
  %4: u16 = const 42
  %5: struct#0 = {+0: %3, +1: %4}
  store_struct %5 -> %2
  %6: &struct#0 = index_checked %0, %1
  %7: &u16 = field_addr %6 + 1
  %8: u16 = load %7
  return %8
}
```

The x86-64 addressing modes support scales of 1, 2, 4 and 8. For any
other stride, the backend multiplies the checked, zero-extended index in
`rax` by the stride and adds the base address. For `Pair`, this gives
`base + i * 3`. The `value` field starts one byte further on. Slicing
uses the same calculation for the start and preserves the count in `edx`.

For a list of struct initializers, `InitArray` copies each source slot to
its position in the array. `StoreStruct` copies one slot to the checked
address. Both use `rep movsb` for the full struct size. Padding has no
language-level value and cannot be read through a field.

## Repeated arrays and borrowed slices

For `var buf: [u8; 4096] = [0; 4096]`, the checker evaluates the
initializer once and emits one `repeat` instruction. The backend loads
the value into the accumulator, points `rdi` at the first element and
sets `ecx` to the element count. It clears the direction flag and fills
the buffer with `rep stosb`. Wider elements use `stosw`, `stosd` or
`stosq`. Each element occupies distinct storage. The count must be a
literal from 1 through 65,536.

For the `pairs` array above, `main` emits `%3: [struct#0; 3] = repeat %2`.
The backend loads the element count into `r8d` and loops over the array.
Each iteration reloads the same source address, copies one struct with
`rep movsb` and leaves `rdi` pointing to the next element. The amount of
generated code stays constant as the array grows.

A slice borrows a contiguous range of an array, fixed array reference
or another slice. For `&buf[start..end]`, the checker evaluates the two
endpoints from left to right before starting the borrow. The default
start is zero and the default end is the current length. Endpoints use
`i32` or `u32`. The checker diagnoses reversed literal ranges and literal
endpoints outside known bounds.

The `slice_checked` instruction compares unsigned values to enforce
`start <= end <= length` before calculating an address. This permits
empty slices at any valid endpoint and rejects negative signed endpoints. A
slice stores the address of element `start` and the count `end - start`.
The `len` instruction reads that count. Further indexing or slicing
uses the current slice's address and count, so index zero always refers
to its first element. Accessing any element of an empty slice traps.

An exclusive slice borrows the whole source binding, even when it
covers only part of the data. Borrowing a mutable subslice also suspends
access through the parent slice for the duration of that borrow.

## Byte literals and process arguments

The lexer decodes a [byte literal](language-v0.1.md#byte-literals) once
and stores its value in `Kind::Byte`. Both the token and the source span
preserve the spelling. For example, `b'\x41'` gives an AST line of
`byte b'\x41'` and an IR constant of type `u8` with value 65. The
constant evaluator and the expression checker both use that fixed type
when inferring the width of a neighboring integer literal. The scanner
written in Rakit uses these literals to recognize punctuation and escapes.

A text literal in a value position produces a read-only `&[u8]`. The
`Bytes` instruction stores a pointer to the literal in `.rodata` and its
UTF-8 byte length in a slice slot. For example, `"Aλ\0"` occupies four
bytes, including the explicit NUL. The compiler adds no terminator or
newline to that value. Empty literals have length zero. Indexing and
slicing operate on bytes and can split a UTF-8 sequence.

When the IR contains `ArgCount` or `Arg`, the backend saves the initial
Linux stack pointer in `r15` before calling `main`. No generated function
or I/O helper changes this register. Programs that use neither instruction
skip this step.

- `env.arg_count()` reads the argument count at `[r15]` as an `i32`. The
  count includes the program name at index zero.
- `env.arg(i)` passes an `i32` index to the
  [argument helper](../src/backend/argument.asm). An unsigned comparison
  rejects negative indices and indices at or above the count. The helper
  loads the pointer at `r15 + 8 + i * 8` and scans to the first NUL.
  The returned `&[u8]` excludes that terminator and preserves arbitrary
  argument bytes, including non-UTF-8 input.

Both sources live for the duration of the process. Their slice descriptors
use ordinary frame slots. User-defined functions still return only scalars.

## File input and output

The `std.fs` functions use Linux file descriptors represented as `i32`.
They return negative Linux error numbers on failure. The caller checks
the result and closes each descriptor it opens.

| Call | Behavior |
| --- | --- |
| `fs.open(path)` | Open a shared byte slice as a read-only path. Return a nonnegative descriptor on success. |
| `fs.open_child(dir, name)` | Open a single regular file or directory for reading relative to a directory descriptor. |
| `fs.create(path)` | Create a new file for writing. Return a negative error when the path already exists. |
| `fs.append(path)` | Create or append to a file. Reject a symbolic link at the final path component. |
| `fs.write(fd, data)` | Return the result of one successful write, including a short count, or a negative error. |
| `fs.read(fd, buffer)` | Read once into a mutable byte slice, retrying an interrupted call. Return the byte count, or zero at EOF or for an empty buffer. |
| `fs.close(fd)` | Issue one close system call and return zero on success. Linux may release the descriptor even if the call reports an interruption, so the backend never retries it. |

The [open helper](../src/backend/open.asm) rejects paths longer than
4095 bytes with `-36` and embedded NUL bytes with `-22`. It copies the
selected path bytes into a temporary 4096-byte stack buffer, adds a
terminating NUL and calls Linux `open`. The backend selects the open flags
from `OpenMode`. Creation uses `O_WRONLY | O_CREAT | O_EXCL`. Append uses
`O_WRONLY | O_CREAT | O_APPEND | O_NOFOLLOW`. New files request mode
`0600` before the process umask. The helper retries interrupted calls and
releases its stack buffer before returning. File reads and
standard input share the same read loop. Only `io.read` converts a
negative result to exit status 107.

The [child lookup helper](../src/backend/open_child.asm) rejects negative
directory descriptors, empty names, `.`, `..`, slashes, NUL bytes and names
over 4,095 bytes. It calls `openat` with `O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK`
and reuses the path buffer for `fstat`. Nonblocking mode prevents a FIFO
from waiting for a writer. If the type check fails, the helper closes the
child descriptor and leaves the caller's directory open.

The [single-write helper](../src/backend/file_write.asm) retries an
interrupted write and returns zero immediately for an empty slice.
[std/fs.rakit](../std/fs.rakit) builds two public functions on these
instructions. `write_all` advances past each written prefix, returns the
first negative error, and reports `-5` if a nonempty write makes no
progress. `copy` reads into the caller's mutable buffer and writes each
filled prefix with `write_all`. The caller selects distinct files and
retains responsibility for both descriptors. Neither function rolls
back a partially written file.

## Standard input and output

The following loop copies raw bytes until end of input. It handles short
reads by writing only the prefix filled by each read.

```rakit
fn main() -> i32 {
    var buf: [u8; 4096] = [0; 4096]
    while true {
        let n = io.read(&mut buf[..])
        if n == 0 { break }
        io.write(&buf[..n])
    }
    return 0
}
```

The compiler lowers the two calls to `io.read` and `io.write` in the IR.
Both helpers receive the buffer address in `rsi` and its byte count in
`rdx`. They return an `i32` count in `eax`. An empty slice returns zero
without a system call. Both helpers retry interrupted calls.

- [Read](../src/backend/read.asm) takes `&mut [u8]` and reads from file
  descriptor 0. It returns after one successful read, including a short
  read. For a nonempty request, zero means end of input.
- `io.write` and `io.write_err` use the same
  [write helper](../src/backend/write.asm) for standard output
  (descriptor 1) and standard error (descriptor 2). Both accept `&[u8]`.
  After a partial write, the helper advances the pointer and retries
  with the remaining bytes. It returns the original length without
  adding a newline or interpreting the bytes as text.

### Formatted output

The checker lowers `io.println` on a text literal to `PrintText`, on a
shared byte slice to `PrintBytes` and on a scalar to `PrintValue`.
`PrintText` appends a line feed to the literal in the read-only section.
`PrintBytes` writes the selected bytes and then a separate line feed,
including for an empty slice. The [output emitter](../src/backend/output.rs)
encodes literal bytes as numbers so the assembler never interprets the
source text as instructions. It generates only the helpers the program uses.

The output emitter sign-extends narrow signed integers and zero-extends
narrow unsigned integers into `rax`. It loads 64-bit values directly.
For signed values it copies `rax` to `r8`. For unsigned values it clears
`r8`. The [integer formatter](../src/backend/integer.asm) tests the sign
bit of `r8` to decide whether to print a minus sign. It divides the
unsigned magnitude by ten to build decimal digits backward in a 24-byte
stack buffer. This handles both `-9223372036854775808` and
`18446744073709551615`. Booleans use a separate helper that selects
`true` or `false`.

Formatted output appends a newline and uses the same write helper.

## Runtime exit codes

| Exit code | Cause |
| ---: | --- |
| 101 | Checked arithmetic overflow, including `MIN / -1` and `MIN % -1` for signed integers |
| 102 | Division or remainder by zero |
| 103 | Array, slice or process argument index out of bounds, or invalid slice range |
| 104 | Standard output or standard error write failed or made no progress |
| 105 | Shift count below zero or at least the operand width in bits |
| 106 | Integer cast would change the mathematical value |
| 107 | Standard input read failed |

A normal return from `main` can produce the same status. The operating
system can also terminate the program with a signal, for example when the
reader of a pipe exits.

## Calls and process startup

At process entry, `_start` calls `rakit_fn_main`. It passes the returned
value to the Linux exit system call. The generated program uses no dynamic
loader or external libraries.

The checker enforces a six-register argument limit. Each scalar or
fixed-size reference uses one register. Each slice uses two consecutive
registers for its address and `i32` length. In `get(1, &values)`, the index
travels in `edi` and the array address in `rsi`. The `i32` result travels
in `eax`.

| Type | 1 | 2 | 3 | 4 | 5 | 6 | Return |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `i8`, `u8` | `dil` | `sil` | `dl` | `cl` | `r8b` | `r9b` | `al` |
| `i16`, `u16` | `di` | `si` | `dx` | `cx` | `r8w` | `r9w` | `ax` |
| `i32`, `u32`, `bool` | `edi` | `esi` | `edx` | `ecx` | `r8d` | `r9d` | `eax` |
| `i64`, `u64` | `rdi` | `rsi` | `rdx` | `rcx` | `r8` | `r9` | `rax` |
| Reference or slice address | `rdi` | `rsi` | `rdx` | `rcx` | `r8` | `r9` | Forbidden |

For `fn copy(n: u8, src: &[u8], pos: &i32, dst: &mut [u8]) -> i32`, four
source parameters occupy all six registers. The backend uses `dil` for
`n`, `rsi` and `edx` for `src`, `rcx` for `pos`, and `r8` and `r9d` for
`dst`. The same expansion runs at the call site and the function entry.

The caller evaluates arguments left to right before loading the registers.
The callee saves them in its first slots. Each scalar slot is aligned
to its width. An inline array uses the element alignment and stride.
An inline struct uses its computed size and alignment. A fixed-size
reference occupies eight bytes. A slice occupies 16 bytes, with an
eight-byte pointer at offset 0, a four-byte element count at offset 8
and four bytes of padding. Both representations use eight-byte alignment.
Slot offsets grow downward from `rbp`. Fields and elements run toward
higher addresses from the start of their slot.

Each function saves `rbp` and rounds its slot area up to 16 bytes for
call alignment. The checker uses the backend's `frame_size` calculation
to reject a padded slot area larger than **1 MiB per function**. This
includes temporary slots for struct initializers as well as the array
itself. Size multiplication and addition saturate on overflow. Failed
alignment calculations also produce the maximum size, so a large
declaration cannot wrap around to a small frame. The
limit excludes the return address, saved frame pointer and helper-local
storage such as the path buffer in `fs.open`. Deep recursion can still
exhaust the process stack. The backend marks the stack non-executable.

## Current limitations

The backend targets Linux x86-64 and uses an internal calling convention.
There is no stable public foreign-function interface. Each build checks
the entire import graph. The compiler emits one assembly file and has
no separate compilation or incremental object cache. Register allocation,
stack-slot reuse, inlining and redundant check elimination remain open
optimization work.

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
also needs Linux x86-64, NASM, GNU ld and an executable temporary
directory. Native tests check exit status and the exact bytes written to
standard output and standard error. Arithmetic tests compare full-width
values inside Rakit before reducing the outcome to a small exit code.

| Test group | Focus |
| --- | --- |
| Parser and backend unit tests | Precedence, source boundaries, nesting, symbol names and stack layout |
| [Semantic checks](../tests/check.rs) | Entry points, visibility, branch coverage, type inference and rejected programs |
| [Constant tests](../tests/constants.rs) | Dependency order, cycles, width limits and compile-time failures |
| [Cast tests](../tests/casts.rs) | All 64 integer type pairs, boundary values, traps and single evaluation |
| [Module tests](../tests/modules.rs) | Import resolution, aliases, visibility, cycles and diagnostic locations |
| [Dependency tests](../tests/dependencies.rs) | Traversal order, shared imports, cycles, depth, storage limits and output on failure |
| [Project symbols](../tests/symbols.rs) | Qualified names, file-relative spans, export visibility, layout queries and table limits |
| [Byte literals](../tests/byte_literals.rs) | Printable ASCII, all 256 hexadecimal values, malformed escapes, inferred widths, casts and traps |
| [Range loops](../tests/ranges.rs) | All integer widths, evaluation order, scope, nested loops and cleanup on early exits |
| [Slice tests](../tests/slices.rs) | Repeated arrays, range checks, nested borrows and register limits |
| [Struct array tests](../tests/struct_arrays.rs) | Padded and packed strides, field borrows, moves, indexed replacement and frame limits |
| [Logical expressions](../tests/logical.rs) | Operand order, side effects, skipped traps, constant checks and cleanup in conditional chains |
| [Outline tests](../tests/outline.rs) | Source ordering, UTF-8 byte ranges, module boundaries and diagnostics without a native toolchain |
| [Compound assignments](../tests/updates.rs) | Integer widths, target evaluation order, aliasing, bounds and arithmetic traps |
| [Syntax trees](../tests/ast.rs) | Source order, precedence, aliases, typed bindings, nested expressions and failed output replacement |
| [Frontend comparison](../tests/lexer_parity.rs) | Match tokens, declarations, trees, dependencies and symbols in both implementations and exercise malformed input, nesting and capacity limits |
| [Stream tests](../tests/streams.rs) | Binary data, partial reads, EOF, empty buffers and descriptor failures |
| [Process tests](../tests/process.rs) | Byte literals, argument indexing, non-UTF-8 arguments and standard error |
| [File tests](../tests/files.rs) | Binary file reads, path validation, descriptor errors and short reads |
| [Directory-relative reads](../tests/open_child.rs) | Component validation, descriptor ownership, symlinks and special files |
| [File output tests](../tests/file_output.rs) | Exclusive creation, append, copy, rejected paths and error handling |
| [Deferred call tests](../tests/defer.rs) | Capture order, borrows, loop exits, traps and shared cleanup paths |
| [Example tool tests](../tests/tools.rs) | Stream processing, hexadecimal encoding and decoding, decimal parsing, copying files and appending logs |
| [Command-line tests](../tests/cli.rs) | Text output without external tools, source preservation, errors and temporary files |
| [Native tests](../tests/native.rs) | ELF execution, integer widths, shifts, struct layout, recursion, loops, mixed arguments, borrowing, traps and exact output |

## Self-hosting plan

1. **Stage 0, current.** Build `rakitc` from Rust. Version 0.0.12 includes
   a standalone [lexer](../examples/lexer/scan.rakit),
   [parser](../examples/lexer/syntax.rakit), [project loader](../examples/lexer/project.rakit)
   and [symbol index](../examples/lexer/index.rakit) written in Rakit.
   They can parse their own sources and check references to local exports.
   The compiler uses the Rust implementations.
2. **Stage 1, planned.** Support larger inputs, retain signatures and
   resolve local bindings and standard library members in Rakit.
   Implement type checking, IR generation and the backend. Build that
   compiler with Stage 0 and run the same accepted and rejected programs
   through both compilers.
3. **Stage 2, planned.** Use the Stage 1 binary to rebuild its Rakit sources.
   Run the tests again and compare normalized IR, emitted assembly and
   executable behavior across generations. Investigate any unexpected
   differences before using the new binary as the bootstrap seed.

A self-hosted compiler can still depend on NASM and GNU ld. Replacing those
tools with a native object writer and linker is an independent project.
