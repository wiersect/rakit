# Rakit language specification

**Version 0.1 draft** · **Reference compiler 0.0.12** · **Linux x86-64**

The [executable core](#executable-core) describes programs accepted by
`rakitc` today. The [memory and safety proposal](#memory-and-safety-proposal)
covers future work.

## Executable core

### Source text

Each source module occupies one UTF-8 file with a `.rakit` extension. Names are
case-sensitive and match `[A-Za-z_][A-Za-z0-9_]*`. A `//` comment extends
to the next line feed or end of file. A line break acts like a space.

Rakit reserves all scalar type names as well as `import`, `as`, `pub`,
`const`, `fn`, `struct`, `let`, `var`, `mut`, `defer`, `return`, `if`, `else`,
`while`, `for`, `in`, `break`, `continue`, `true` and `false`. The word
`packed` acts as a modifier before `struct` and remains available as a
name elsewhere.

A decimal integer uses one or more digits. A hexadecimal integer starts
with `0x` or `0X` followed by one or more hexadecimal digits. Both forms
forbid separators and type suffixes. The sign is a separate operator.

The lexer takes the longest matching operator at each position. For
example, `x<<=2` contains one `<<=` token. Whitespace between symbols
splits the token, so `x << = 2` is invalid. A pair of adjacent slashes
starts a comment, while `/=` assigns a quotient.

### Grammar

Quoted characters are literal tokens. Braces indicate repetition and
square brackets indicate optional syntax. The lexical rules above define
`name`, `decimal` and `hex`. See [byte literals](#byte-literals) for
`byte` and [text literals](#text-literals) for `text`. The type and
storage rules below further restrict expressions.

```ebnf
module      = { import }, { declaration } ;
import      = "import", name, { ".", name }, [ "as", name ], [ ";" ] ;
declaration = [ "pub" ], ( function | structure | constant ) ;
constant    = "const", name, ":", scalar, "=", expression, [ ";" ] ;
qualified   = [ name, "." ], name ;
structure   = [ "packed" ], "struct", name, "{", field, { ",", field }, [ "," ], "}" ;
field       = name, ":", scalar ;
function    = "fn", name, "(", [ parameters ], ")", "->", type, block ;
parameters  = parameter, { ",", parameter }, [ "," ] ;
parameter   = name, ":", type ;
type        = [ "&", [ "mut" ] ], ( element | "[", element, ";", decimal, "]" )
            | "&", [ "mut" ], "[", element, "]" ;
element     = scalar | qualified ;
scalar      = integer | "bool" ;
integer     = "i8" | "u8" | "i16" | "u16" | "i32" | "u32" | "i64" | "u64" ;
block       = "{", { statement }, "}" ;
statement   = simple, [ ";" ] | block | conditional | "while", expression, block
            | "for", name, "in", expression, "..", expression, block ;
conditional = "if", expression, block, [ "else", ( block | conditional ) ] ;
simple      = ( "let" | "var" ), name, [ ":", type ], "=", expression
            | target, assignment, expression | [ "defer" ], invocation
            | "return", expression | "break" | "continue" ;
invocation  = call | output, ".", "println", "(", expression, ")" ;
output      = "io" | name ;
target      = "*", name | name, [ "[", expression, "]" ], [ ".", name ] ;
assignment  = "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^="
            | "<<=" | ">>=" ;
call        = qualified, "(", [ arguments ], ")" ;
expression  = logical_and, { "||", logical_and } ;
logical_and = equality, { "&&", equality } ;
equality    = comparison, { ( "==" | "!=" ), comparison } ;
comparison  = bit_or, { ( "<" | "<=" | ">" | ">=" ), bit_or } ;
bit_or      = bit_xor, { "|", bit_xor } ;
bit_xor     = bit_and, { "^", bit_and } ;
bit_and     = shift, { "&", shift } ;
shift       = sum, { ( "<<" | ">>" ), sum } ;
sum         = product, { ( "+" | "-" ), product } ;
product     = cast, { ( "*" | "/" | "%" ), cast } ;
cast        = unary, { "as", integer } ;
unary       = ( "-" | "!" | "~" | "*" | "&", [ "mut" ] ), unary | postfix ;
postfix     = primary, { "[", ( expression | range ), "]" | ".", name } ;
range       = [ expression ], "..", [ expression ] ;
primary     = decimal | hex | byte | text | "true" | "false" | qualified | call | layout
            | "[", arguments, "]" | "[", expression, ";", decimal, "]"
            | "(", expression, ")"
            | qualified, "{", init, { ",", init }, [ "," ], "}"
            | ( "add" | "sub" | "mul" ), ".", "wrap",
              "(", expression, ",", expression, [ "," ], ")" ;
init        = name, ":", expression ;
arguments   = expression, { ",", expression }, [ "," ] ;
layout      = ( "size_of" | "align_of" ), "(", qualified, [ "," ], ")"
            | "offset_of", "(", qualified, ",", name, [ "," ], ")" ;
```

Semicolons are optional after simple statements. When an expression is
followed by `*`, a name and an assignment operator, those three tokens
start a new statement. For example, `let n = 2 *p += n` binds `n` to
`2` and then adds `n` to the value at `p`. In `2 * p == 4`, the `*`
still denotes multiplication.
Use a semicolon before a parenthesized statement to separate it from a
possible call. A struct literal begins with `Name { field:`, so the
braces in `if flag { work() }` delimit a block.

### Modules and visibility

Imports precede every declaration. In any source file, `import foo.bar`
loads `foo/bar.rakit` relative to the entry file's directory. Paths consist
of identifiers separated by dots. Parent traversal is unavailable, and a
symlink that resolves outside the entry directory is rejected.

The default alias is the last component, so `bar.read()` calls a function in
`foo.bar`. Write `import foo.bar as data` to use `data.read()` instead.
Within a module, each path and alias must be unique. A declaration cannot
reuse an import alias. The aliases `add`,
`sub` and `mul` are reserved, and only `std.io` may use `io`. The compiler
loads each module path once across the program and rejects import cycles.

Declarations are private by default. Use `pub fn`, `pub const`, `pub struct`
or `pub packed struct` to export a declaration. All fields of a public
struct are visible. Public function signatures cannot expose private
structs, including the element types of arrays and slices. For example,
`data.Header` can appear in a type such as `&[data.Header]`, a literal or
a layout query. Imports are local to the importing module and cannot be
re-exported.

The compiler embeds [`std.math`](../std/math.rakit),
[`std.ascii`](../std/ascii.rakit), [`std.bits`](../std/bits.rakit) and
[`std.bytes`](../std/bytes.rakit). The built-in `std.io` module provides
`io.println`, `io.read`, `io.write` and `io.write_err` without an import.
An explicit import can give it another name. Use `import std.env` for
[process arguments](#process-arguments) and `import std.fs` for
[file input and output](#file-input-and-output).

```rakit
import std.bits
import std.io as out

const FLAGS: u64 = MASK as u64
const MASK: u8 = 0xf0

fn main() -> i32 {
    out.println(bits.count_ones(FLAGS))
    return 0
}
```

This program prints `4`. The compiler evaluates `FLAGS` before execution.
The call to `bits.count_ones` runs inside `main`.

### Constants

A top-level `const` requires an explicit scalar type and an initializer.
Its value can be read but has no storage to assign to or borrow.
The compiler evaluates every constant, including unused declarations.
An initializer can use scalar literals, other constants (including forward
references), arithmetic, bitwise operations, comparisons, boolean
operators, wrapping intrinsics, layout queries and integer casts.
Function calls are invalid. A dependency chain may contain at most 128
constants and cannot contain a cycle.

The same numeric rules apply at compile time and runtime. Evaluating
an overflowing operation, division by zero, an invalid shift or an
out-of-range cast in a constant produces a compiler diagnostic.
Short-circuit evaluation also applies to constants. For example,
`const OK: bool = true || 1 / 0 == 0` evaluates to `true`. A skipped
operand still undergoes name resolution, dependency analysis and type
checking. Calls, cycles and literals outside their type's range remain
invalid even in a skipped operand.

### Functions and control flow

The entry module defines exactly one `fn main() -> i32`. Functions and
struct types are visible throughout the file. The compiler checks every
function, including unused ones. Recursion and forward calls are allowed.

A user-defined function accepts scalars and references and returns one scalar.
Arguments evaluate left to right and must match the parameter types
exactly. Scalars copy their current values. References lend storage to
the callee. A standalone call discards its result.

The compiler allows six argument registers per function. Each slice uses
two consecutive registers for its address and element count. Every other
parameter uses one. For example, a function can take two slices and two
integers, or three slices.

An `if`, `else if` or `while` condition must have type `bool`. Branch and
loop bodies require braces. An `if` chain tests its conditions in order,
executes the first matching block and skips all remaining branches.
An optional final `else` runs when every condition is false.

A `while` loop tests its condition before each iteration. A `for` loop
visits an [integer range](#range-loops). Both `break` and `continue`
apply to the nearest enclosing loop and are invalid outside a loop.
`break` exits the loop. `continue` skips the rest of the body and
retests the `while` condition or advances the `for` counter.

A function cannot fall through its closing brace. The checker considers
both arms of an `if`, treats an absent `else` as an empty block and assumes
every loop could run zero times. These rules apply even to literal
conditions. Statements after an unconditional `return`, `break` or
`continue` are unreachable and rejected. The same applies after a block
or conditional for which no path falls through.

### Range loops

`for i in start..end { ... }` counts up by one from `start` and stops
before `end`. Both bounds are required. A typed bound supplies the
integer type for the other bound and the counter. If neither bound has
a type, both default to `i32`. The bounds must match in width and
signedness. For example, with `let limit: u8 = 255`, the loop
`for i in 253..limit { io.println(i) }` prints `253` and `254`.
The counter can reach the maximum value of its type without overflowing
because the loop exits before incrementing that value.

The loop evaluates `start` first and `end` second, once each. It saves
each value immediately. Changing either source variable later leaves
the saved bounds intact. If `start >= end`, both expressions still run
and the loop skips its body.

The counter is immutable and visible only in the body. It follows the
same naming and [borrowing rules](#ownership-and-borrowing) as a `let`
binding. Each iteration has its own block scope. Its [deferred calls](#deferred-calls)
run before the counter advances, including on `continue`. A `break` or
`return` runs the cleanup for the scopes it exits and skips the increment.

This program totals the hours worked and counts days with a shift.
The range `0..hours.len` visits each valid index once.

```rakit
fn main() -> i32 {
    let hours = [8, 0, 6, 8, 4, 0, 0]
    var days = 0
    var total = 0
    for i in 0..hours.len {
        if hours[i] == 0 { continue }
        days += 1
        total += hours[i]
    }
    io.println(days)
    io.println(total)
    return 0
}
```

The program prints `4` and `26` on separate lines.

### Deferred calls

`defer` schedules one call for the end of the surrounding block. It accepts
local functions, qualified calls such as `fs.close(fd)` and `io.println`,
including calls through import aliases. Arguments evaluate immediately,
once each, from left to right. The call captures each scalar's current
value. A reference or slice keeps its shared or exclusive borrow active
through the end of the block. The call's result is discarded.

Each block runs its deferred calls in reverse registration order. Reaching
the closing brace runs that block's calls. A `return` first computes the
return value, then runs deferred calls from the innermost block outward.
`break` and `continue` run calls only for the blocks they exit, including
the current loop iteration. A trap or terminating signal skips any pending
calls.

```rakit
fn main() -> i32 {
    var n = 1
    defer io.println(n)
    n = 2
    defer io.println(n)
    return 0
}
```

This prints `2` followed by `1` on separate lines. The first call retains
the value of `n` from before the assignment.

### Names, values and memory

Parameters and `let` bindings are immutable. A `var` binding is mutable.
Each local requires an initializer. Its name becomes visible after the
initializer finishes and remains in scope until the block ends. A binding
cannot reuse a visible local, parameter, module constant or import alias.
Sibling blocks may reuse local names. Functions and local values have
separate namespaces.

| Signed type | Unsigned type | Size and natural alignment |
| --- | --- | --- |
| `i8` | `u8` | 1 byte |
| `i16` | `u16` | 2 bytes |
| `i32` | `u32` | 4 bytes |
| `i64` | `u64` | 8 bytes |

A signed integer of width *N* uses two's complement and ranges from
−2<sup>N−1</sup> through 2<sup>N−1</sup> − 1. An unsigned integer ranges
from 0 through 2<sup>N</sup> − 1. A `bool` uses four bytes, aligned to
four bytes, with `false` encoded as 0 and `true` as 1.

Scalars copy on read. Assignment preserves the target type. Every call
owns its stack frame. The compiler places fixed-size arrays and structs
directly in that frame.

### Compound assignment

Use `+=`, `-=`, `*=`, `/=` and `%=` for arithmetic, `&=`, `|=` and
`^=` for bitwise operations, and `<<=` and `>>=` for shifts. Each update
is a statement. Assignments cannot be chained or used as expressions.

The target must be a writable integer. It can be a `var` binding, a
dereference such as `*p`, an array or slice element, or a field such as
`item.count` or `items[i].count`. The same rules apply to packed fields.
An exclusive reference permits updates through the reference. The usual
[borrowing rules](#ownership-and-borrowing) prevent updates through a
shared reference or direct writes to a borrowed owner. Booleans, whole
arrays and whole structs cannot be updated with a compound operator.

The target supplies the expected type for the right operand, including
a shift count. For example, if `x` is a `u8`, then `x += 2` uses a `u8`
literal. A typed `i32` operand requires an explicit cast to `u8`.

An update such as `items[next()].count += amount(&mut items[0])` on a
nonempty array of records takes three steps.

1. Call `next()` once, check the index and locate the field. An invalid
   index traps before `amount` runs.
2. Save the field's current value, then evaluate the right operand once.
3. Add the saved value and the returned amount, then write the result
   to the original field. If `next()` returned zero and `amount` changed
   that same field, the addition still uses the saved value.

Each update follows the [ordinary operator rules](#operators-and-failure-behavior)
for overflow, division by zero and shift counts. A trap prevents the
final store.

This program adds a delivery to stock, removes sold items and packs
the rest into boxes of twelve.

```rakit
fn pack(stock: &mut u32) -> u32 {
    let boxes = *stock / 12
    *stock %= 12
    return boxes
}

fn main() -> i32 {
    var stock: u32 = 30
    stock += 20
    stock -= 8
    let boxes = pack(&mut stock)
    io.println(boxes)
    io.println(stock)
    return 0
}
```

Of the 42 items, 36 fill three boxes. The program prints `3` and `6` on
separate lines for the full boxes and the remaining loose items.

### Literal typing

An annotation, assignment target, field, parameter or return type can
supply the expected integer type. Otherwise, a typed operand on either
side of an operation can supply it. Comparisons resolve their operands
separately from their `bool` result. Untyped integer expressions default
to `i32`. No implicit conversions change width, signedness or boolean type.

Decimal and hex literals denote magnitudes. The compiler checks that a
literal, including a leading minus when present, fits the selected type.
For example, `let low: i8 = -128` and `let mask: u8 = 0xff` are valid.
The initializer in `let x: i8 = 0xff` is 255 and exceeds the signed range.

### Byte literals

A byte literal has type `u8`. For example, `b'A'` represents 65. The
lowercase `b` must immediately precede the opening single quote.
Elsewhere `b` remains a valid name.
The quotes enclose exactly one printable ASCII character from
space through `~` (0x20 through 0x7E), or one escape. A single quote
and a backslash must be escaped.

| Escape | Byte |
| --- | --- |
| `\'`, `\"`, `\\` | Single quote, double quote, backslash |
| `\n`, `\r`, `\t`, `\0` | Line feed, carriage return, tab, null byte |
| `\xHH` | Any byte from 0 through 255, using a lowercase `x` and exactly two hexadecimal digits of either case |

For example, `b'\xFF'` represents 255. A character such as `é` takes
two UTF-8 bytes. Write `[b'\xc3', b'\xa9']` for the byte array or `"é"`
for a [text slice](#text-literals).

The type stays `u8` in constant expressions and function bodies.
In `b'A' + 1` the integer literal takes type `u8`. Use `b'A' as i32` to
widen the value. Array lengths and repeat counts require decimal literals.

```rakit
fn main() -> i32 {
    let message = [b'O', b'K', b'\n']
    io.write(&message[..])
    io.println(b'K')
    return 0
}
```

`io.write` sends the three bytes to standard output, producing `OK` and
a line feed. `io.println` prints the numeric value `75` on the next line.

### Checked integer casts

`expr as T` converts between integer types while preserving the mathematical
value. If that value is outside the range of `T`, the operation fails
instead of wrapping. For example, `255 as u8` succeeds and `-1 as u8`
fails. Boolean and reference conversions are unavailable.

The operand is typed independently of the destination. An untyped literal
defaults to `i32`, so `4294967295 as u64` fails before the cast. Use
`let wide: u64 = 4294967295` to supply the intended literal type directly.
Casts follow prefix operators and group left to right. In
`-1 as i64 as i16`, both casts receive the value −1.

### Arrays and indexing

A fixed array `[T; N]` owns `N` contiguous elements of one scalar or struct
type. Elements cannot be references or nested arrays. The length in a
type is a decimal integer from 1 through 65,536. An array literal such
as `[3, 7, 9]` or `[Point { x: 1 }, Point { x: 2 }]` initializes a binding.
Elements evaluate left to right. An annotation fixes the length and type.
Otherwise the checker uses the first typed element as context and defaults
untyped integers to `i32`.

The repeat initializer `[expr; N]` evaluates `expr` once, then copies its
result into `N` independent elements. The repeat count must be a decimal
literal from 1 through 65,536. For example,
`var buffer: [u8; 4096] = [0; 4096]` creates a zeroed byte array. A named
struct moves into either form of initializer. After
`let points = [origin; 3]`, `origin` is no longer usable.

For a named array or array reference, `values.len` is an `i32` constant.
An index must have type `i32` or `u32`. The compiler rejects a literal
index outside `0` through `N - 1`, including a negative literal. Other
indices undergo a runtime check before reading, writing or borrowing.
For both `values[i] = expr` and [compound assignment](#compound-assignment),
the target index is checked before `expr` executes.

### Arrays of structs

Read a scalar field directly with `items[i].tag` or borrow the element
with `&items[i]`. An indexed struct cannot move out of its array or slice,
so `let item = items[i]` is invalid. With writable access, use
`items[i].tag = value`, `&mut items[i].tag` or `&mut items[i]`. A whole
element can be replaced with a struct literal or a moved named struct of
the same type. Distinct struct declarations define different types even
when their layouts match.

```rakit
packed struct Entry { tag: u8, count: u32 }

fn update(items: &mut [Entry]) -> i32 {
    items[0].count += 1
    return 0
}

fn main() -> i32 {
    let seed = Entry { tag: 1, count: 10 }
    var entries: [Entry; 3] = [seed; 3]
    update(&mut entries[1..])
    let replacement = Entry { tag: 2, count: 20 }
    entries[2] = replacement
    io.println(entries[0].count)
    io.println(entries[1].count)
    io.println(entries[2].count)
    return 0
}
```

The program prints `10`, `11` and `20` on separate lines. The slice starts
at the second element, so `items[0]` refers to `entries[1]`. Each entry
occupies five bytes, including its one-byte tag.

### Slices and ranges

A slice borrows contiguous scalar or struct elements without copying
them. A shared slice has type `&[T]` and an exclusive slice has type
`&mut [T]`. Both carry an address and a runtime `i32` element count.
Bare `[T]` is invalid.

Borrow a range of a named array, array reference or slice. Text literals
and `env.arg(i)` also allow direct range borrows. Use `&a[lo..hi]`
for read access and `&mut a[lo..hi]` for write access. The range includes
`lo` and excludes `hi`. Omitted bounds default to zero and `a.len`.
Consequently, `&a[..hi]` borrows a prefix, `&a[lo..]` a suffix and
`&a[..]` the entire sequence. A range requires an explicit borrow.
`&a` on a fixed array produces a fixed array reference, a distinct type.

Both endpoints accept `i32` or `u32` and evaluate left to right before
the borrow starts. The bounds must satisfy `0 <= lo <= hi <= a.len`.
Equal endpoints form an empty slice, including at the end of a sequence.
The compiler rejects negative literal endpoints, reversed literal bounds
and literal endpoints beyond a known fixed length. Runtime checks enforce
the remaining bounds when creating the slice, even if it is never read.

For `let view = &a[2..5]`, `view.len` is 3 and `view[0]` refers to `a[2]`.
Indices and further ranges are relative to the current slice. An invalid
dynamic index or range exits with status 103.

[`std.bytes`](../std/bytes.rakit) operates on `u8` slices. `find` returns
the first matching index or −1, `count` counts occurrences and `equal`
compares both lengths and contents. `fill` sets every byte of an exclusive
slice to the specified value and returns the number written.

### Structs and layout

A struct has at least one uniquely named scalar field. The field name
`len` is reserved for arrays and slices. A literal must initialize every
field exactly once. Initializers evaluate in written order. Storage follows
declaration order. A named struct, struct reference or indexed struct
supports direct field access such as `header.tag` or `headers[i].tag`.

Each ordinary field starts at the next offset aligned to its scalar
size. The struct alignment equals the largest field alignment. The total
size includes any trailing padding needed to reach a multiple of that
alignment. A `packed struct` uses alignment 1 with no padding. Its fields
may have unaligned addresses. The Linux x86-64 backend permits direct
loads, stores and borrows of these fields. Packing preserves the target's
little-endian byte order.

Array and slice indexing uses the full element size as the byte stride.
For a struct `T`, element `i` starts `i * size_of(T)` bytes from the base,
including any padding in preceding elements. The stride may be any valid
struct size, including odd sizes for packed structs.

```rakit
struct Header { tag: u8, count: u32 }
packed struct Compact { tag: u8, count: u32 }

fn main() -> i32 {
    var h = Compact { count: 10, tag: 0x80 }
    h.tag |= 0x01
    io.println(h.tag)
    io.println(size_of(Header))
    io.println(align_of(Compact))
    io.println(offset_of(Compact, count))
    return 0
}
```

This program prints `129`, `8`, `1` and `1` on separate lines. The three
layout queries produce compile-time `i32` values in bytes. Their first
argument must name a declared struct for the parser to recognize a query.
`offset_of` counts from the start of that struct. Use
`rakitc --emit layout file.rakit` to inspect all declared layouts.

### Ownership and borrowing

Initializing a new binding from a named array or struct transfers its
storage without copying. Moving a whole array transfers all of its
elements. The old name becomes unusable. A move on any branch that reaches
a join invalidates the old name after the join.
An outer binding cannot move inside a loop. Mutate individual elements
or fields through a `var` or an exclusive reference. A named array or
struct cannot be reassigned as a whole.

```rakit
fn main() -> i32 {
    let input = [3, 7, 9]
    var data = input
    {
        let p: &mut i32 = &mut data[1]
        *p += 2
    }
    io.println(data[1])
    return 0
}
```

This program prints `9`. Reading `input` after the move or accessing
`data` directly during the exclusive borrow would fail at compile time.

- A shared borrow `&x` permits multiple readers and prevents mutation or
  movement. An exclusive borrow `&mut x` requires writable storage and
  blocks direct access through its owner.
- A reference holds a typed 64-bit address. A slice also carries a length.
  Use `*p` to read a named scalar reference and `*p = value` to write
  through an exclusive one.
  Index array references and access struct fields directly.
- Borrowing one element or field covers the entire array or struct.
  For example, `&mut entries[0].tag` blocks direct access to
  `entries[1].count` even though the index and field differ.
- A range borrow also covers the whole source. Two disjoint ranges cannot
  be borrowed exclusively at once. A child slice borrowed exclusively
  from a writable slice blocks access through its parent for the child's
  lifetime. Shared slices can only yield shared borrows.
- A named reference uses `let` and lasts to the end of its block. A
  standalone block can shorten that lifetime. A reference argument stays
  borrowed through evaluation of later arguments and the call.
- Pass an existing reference directly to a matching parameter. References
  cannot be copied into another binding, reassigned, nested, returned or
  stored in arrays or structs. The language has no null literal, pointer
  arithmetic or integer-to-pointer conversion.

### Text literals

A double-quoted literal is an immutable slice of UTF-8 bytes with type
`&[u8]`. Bind it with `let` or pass it directly to a shared byte-slice
parameter. Lengths, indices and range bounds count bytes. For example,
`"é".len` is 2 and `"é"[0]` is `0xc3`. A byte range may split a UTF-8
character. The slice contains exactly the decoded bytes.

Supported escapes are `\"`, `\\`, `\n`, `\t`, `\r` and `\0` for a quote,
backslash, line feed, tab, carriage return and null byte. Unescaped
physical line breaks and unknown escapes are invalid.

The standard library provides
[`ascii.parse_u32(text, &mut result)`](../std/ascii.rakit). It accepts a
nonempty sequence of ASCII decimal digits, including leading zeroes, and
stores a `u32` on success. An invalid byte or a value larger than
4,294,967,295 returns `false` and leaves `result` unchanged.

### Process arguments

After `import std.env`, `env.arg_count()` returns an `i32` count that
includes the program name at index 0. `env.arg(i)` takes an `i32` index
and returns an immutable `&[u8]` without the terminating null byte.
An index below zero or at least the argument count exits with status 103.
Arguments may contain non-UTF-8 bytes.

Like a text literal, `env.arg(i)` supports `.len`, indexing and a shared
range borrow directly. A named slice uses `let`. The usual reference
rules prohibit copying it into another binding or returning it from
a user-defined function.

### Standard output

`io.println` takes one scalar or shared byte slice and appends a line
feed. Integers print in decimal and booleans as `true` or `false`. A
slice is written byte for byte, including embedded nulls.

```rakit
import std.env

fn main() -> i32 {
    let label = "first argument"
    io.println(label)
    if env.arg_count() > 1 {
        io.println(env.arg(1))
    } else {
        io.println(&"missing"[..])
    }
    return 0
}
```

### Byte input and output

`io.read(dst)` takes one `&mut [u8]` and reads up to `dst.len` bytes from
standard input. It returns the number read as an `i32`. A short read
leaves the remaining bytes untouched. For a nonempty destination, zero
indicates end of input.

`io.write(src)` takes one `&[u8]` and writes all bytes to standard output.
`io.write_err(src)` does the same for standard error. Each returns
`src.len` as an `i32` and preserves zero bytes without adding a line feed.
For example, `io.write_err("missing path\n")` includes its own newline.
All three operations retry interrupted system calls. An empty slice
returns zero without issuing a system call.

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

This program copies standard input byte for byte. The exclusive borrow
ends when `io.read` returns. The next call borrows only the bytes read.

### File input and output

After `import std.fs`, all file functions return an `i32`. A negative
result is a negated Linux error number. Check the result before using it
as a descriptor or byte count. File descriptors have type `i32`.

`fs.open`, `fs.create` and `fs.append` copy a shared `&[u8]` path and return
a nonnegative descriptor on success. An embedded null byte fails with −22
and a path longer than 4,095 bytes fails with −36. Both creation operations
request mode `0600` (owner read and write) before the process umask applies.

| Call | Behavior |
| --- | --- |
| `fs.open(path)` | Opens a file or directory for reading. |
| `fs.open_child(dir, name)` | Opens one regular file or directory for reading relative to an open directory descriptor. |
| `fs.create(path)` | Creates a new file for writing. Fails if the path already exists. |
| `fs.append(path)` | Opens a file for appending or creates it if absent. Refuses a symbolic link in the final path component. |
| `fs.read(fd, dst)` | Reads once into an `&mut [u8]`, retrying interrupted reads. Returns the byte count, which may be shorter than the destination. End of file and an empty destination both return zero. |
| `fs.write(fd, data)` | Writes once from an `&[u8]`, retrying interrupted writes. Returns the byte count, which may be shorter than the slice. An empty slice returns zero. |
| `fs.write_all(fd, data)` | Writes the entire `&[u8]` slice. Returns its length on success or the first negative error, even after a partial write. Zero progress with bytes remaining returns −5. |
| `fs.copy(src, dst, buffer)` | Streams bytes until end of file using an `&mut [u8]` buffer. Returns zero on success, −22 for an empty buffer or the first read or write error. Leaves both descriptors open. |
| `fs.close(fd)` | Closes the descriptor once. Returns zero on success and never retries. |

The compiler embeds the [Rakit implementations](../std/fs.rakit) of
`fs.write_all` and `fs.copy`. The caller must use distinct source and
destination files for `fs.copy` and close each descriptor it opens. This
example takes a source path and a new destination path. It schedules each
close immediately after checking the descriptor, so the source also closes
if creating the destination fails.

```rakit
import std.env
import std.fs

fn main() -> i32 {
    if env.arg_count() != 3 { return 2 }
    let src = fs.open(env.arg(1))
    if src < 0 { return 1 }
    defer fs.close(src)
    let dst = fs.create(env.arg(2))
    if dst < 0 { return 1 }
    defer fs.close(dst)
    var buffer: [u8; 4096] = [0; 4096]
    if fs.copy(src, dst, &mut buffer[..]) < 0 { return 1 }
    return 0
}
```

The example ignores close errors. Call `fs.close` explicitly if the program
needs to check its result. A write or copy error can leave partial output.

#### Opening a child by name

`fs.open_child(dir: i32, name: &[u8]) -> i32` looks up a single name
relative to `dir`. For example, after `let dir = fs.open("reports")`
succeeds, `fs.open_child(dir, "daily.txt")` opens the file inside that
directory. The caller owns both descriptors and must close each one
after use. An unsuccessful call leaves `dir` open.

The function checks its arguments in order. A negative descriptor returns
−9, including Linux's `AT_FDCWD` (−100) for the current directory. A name
longer than 4,095 bytes returns −36. An empty name, `.`, `..` or a name
containing a slash or a null byte returns −22.

The function calls Linux `openat` with `O_NOFOLLOW`, `O_NONBLOCK` and
`O_CLOEXEC`. A symbolic link returns −40. Opening a FIFO for reading
does not wait for a writer. After opening the child, the function uses
`fstat` to check its type. It returns the descriptor for a regular file
or directory. For any other type, including a FIFO, it closes the child
and returns −22. A failed `fstat` also closes the child. Interrupted
`openat` and `fstat` calls are retried. Other failures return the
corresponding negative Linux error number. For example, a regular file
used as the parent returns −20.

### Operators and failure behavior

Precedence decreases down the table. Postfix and binary operators group
left to right. Prefix operators group right to left. Binary operands
evaluate left to right. Both operands of a binary operation must have
the same type, including shift counts.

| Operators | Operand types | Result |
| --- | --- | --- |
| `[i]`, `[lo..hi]`, `.len`, `.field` | Array, slice, struct or corresponding reference | Element, range to borrow, `i32` length or field |
| Prefix `&`, `&mut`, `*`, `-`, `!`, `~` | See prefix rules below | Reference or scalar |
| `as T` | Integer | Destination integer type `T` |
| `*`, `/`, `%` | Integer | Operand type |
| `+`, `-` | Integer | Operand type |
| `<<`, `>>` | Integer | Operand type |
| `&` (AND) | Integer | Operand type |
| `^` (XOR) | Integer | Operand type |
| `\|` (OR) | Integer | Operand type |
| `<`, `<=`, `>`, `>=` | Integer | `bool` |
| `==`, `!=` | Scalar | `bool` |
| `&&` (logical AND) | `bool` | `bool` |
| `\|\|` (logical OR) | `bool` | `bool` |

Prefix `&` and `&mut` borrow storage. Prefix `*` reads a scalar reference.
Unary minus requires a signed integer, `!` inverts a boolean and `~`
complements an integer at its declared width.

Logical operators evaluate the left operand exactly once. For `a && b`,
the right operand runs only when `a` is true. For `a || b`, it runs only
when `a` is false. A skipped operand has no side effects and cannot trap.
The compiler checks types, moves and borrows on both sides.

```rakit
fn classify(input: &[u8]) -> i32 {
    if input.len == 0 || input[0] != b'/' {
        return 0
    } else if input.len >= 2 && input[1] == b'/' {
        return 2
    } else {
        return 1
    }
}

fn main() -> i32 {
    io.println(classify(""))
    io.println(classify("/"))
    io.println(classify("// comment"))
    return 0
}
```

The example prints `0`, `1` and `2` on separate lines. The length checks
guard both indexing operations.

Ordinary arithmetic checks overflow in every build. Signed division
truncates toward zero. A nonzero remainder has the dividend's sign.
`add.wrap(a, b)`, `sub.wrap(a, b)` and `mul.wrap(a, b)` keep the low
*N* bits of the exact result at the operand width. Wrapping applies
only to that operation. In `add.wrap(a + b, c)`, the inner sum still
checks overflow.

A left shift inserts zeros and discards high bits without trapping.
A right shift propagates the sign bit for signed integers and inserts
zeros for unsigned integers. The count must be in the range 0 through *N* − 1.
The runtime checks the full count before shifting.

| Event | Process exit status |
| --- | --- |
| Normal return from `main` | Low eight bits of its `i32` result |
| Arithmetic overflow, unsigned underflow or negation of the signed minimum | 101 |
| Signed minimum divided by −1 or reduced modulo −1 | 101 |
| Division or remainder with a zero divisor | 102 |
| Invalid array, slice or process argument index, or invalid slice range | 103 |
| Unrecoverable write error on standard output or standard error | 104 |
| Shift count negative or at least the operand width in bits | 105 |
| Integer cast outside the destination range | 106 |
| Unrecoverable standard input read error | 107 |

The first trap exits without a message. Programs may also return these
statuses explicitly. In a function body, expressions such as `1 / 0`,
`1 << 32` and `256 as u8` pass type checking and trap when evaluated.

### Bootstrap limits

Import chains may contain up to 64 modules including the entry module.
Expression nesting is limited to 64 levels, including grouped expressions,
calls, operators and leaves. Blocks, branches and loops share a separate
64-level limit per function. Each `else if` counts as an `if` nested
inside the preceding `else`. Each struct and each function's local storage
area must fit within 1 MiB. The local limit includes temporary slots,
padding and all fixed array storage. An array of `N` structs of type `T`
requires `N * size_of(T)` bytes. Recursion can exhaust the process stack.
There is no bound on total stack use and no stable external calling
convention.

## Memory and safety proposal

**Draft only.** These features remain outside compiler 0.0.12.

Dynamic allocation would require an explicit allocator, a fallible result and
destruction rules for every path out of a scope.

Proposed machine features include carry flags and target-specific
instructions. Raw addresses and assembly would require an explicit
`unsafe` boundary. A proposed `@no_alloc` contract would cover transitive
calls. Proving stack limits would also require bounds on recursion.

Self-hosting depends on data structures, text handling and file operations.
The [bootstrap plan](compiler.md#self-hosting-plan) describes that transition.
