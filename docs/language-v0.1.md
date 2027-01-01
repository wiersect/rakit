# Rakit language specification

**Version 0.1 draft** · **Reference compiler 0.0.2** · **Linux x86-64**

The [executable core](#executable-core) defines what the bootstrap compiler
accepts today. The [memory and safety proposal](#memory-and-safety-proposal)
describes the next design work. Its examples are design sketches.

Rakit aims to make it possible to answer three questions from a function
and its compiled output. What values can it access? Which operations can
fail? Which instructions and allocations does it require?

## Executable core

### Source text

A program occupies one UTF-8 file with a `.rakit` extension. Names are
case-sensitive. A name starts with an ASCII letter or underscore and
continues with ASCII letters, digits or underscores. Whitespace separates
tokens. A `//` comment extends to the next line feed or the end of the file.
Comments may contain any UTF-8 text.

The reserved words are `fn`, `let`, `var`, `mut`, `return`, `if`, `else`,
`while`, `break`, `continue`, `true`, `false`, `i32`, `u32` and `bool`. The three wrapping operations have special syntax
only when written with `.wrap`. A function may be named `add`.

### Grammar

Braces in quotes are literal characters. Unquoted braces indicate repetition.
Square brackets indicate an optional part. `name` follows the lexical rule
above. `number` is one or more decimal digits with no suffix or separator.

```ebnf
program     = function, { function } ;
function    = "fn", name, "(", [ parameters ], ")", "->", type, block ;
parameters  = parameter, { ",", parameter }, [ "," ] ;
parameter   = name, ":", type ;
type        = [ "&", [ "mut" ] ], ( scalar | "[", scalar, ";", number, "]" ) ;
scalar      = "i32" | "u32" | "bool" ;
block       = "{", { statement }, "}" ;
statement   = simple, [ ";" ] | block | "while", expression, block
            | "if", expression, block, [ "else", block ] ;
simple      = ( "let" | "var" ), name, [ ":", type ], "=", expression
            | target, "=", expression | call
            | "return", expression | "break" | "continue"
            | "io", ".", "println", "(", ( text | expression ), ")" ;
target      = name | "*", name | name, "[", expression, "]" ;
call        = name, "(", [ arguments ], ")" ;
expression  = equality ;
equality    = comparison, { ( "==" | "!=" ), comparison } ;
comparison  = sum, { ( "<" | "<=" | ">" | ">=" ), sum } ;
sum         = product, { ( "+" | "-" ), product } ;
product     = unary, { ( "*" | "/" | "%" ), unary } ;
unary       = ( "-" | "!" | "*" | "&", [ "mut" ] ), unary | postfix ;
postfix     = primary, { "[", expression, "]" | ".", "len" } ;
primary     = number | "true" | "false" | name | call
            | "[", arguments, "]"
            | ( "add" | "sub" | "mul" ), ".", "wrap",
              "(", expression, ",", expression, [ "," ], ")"
            | "(", expression, ")" ;
arguments   = expression, { ",", expression }, [ "," ] ;
```

A line break behaves like a space. A semicolon may terminate any simple
statement. When the parser sees `* name =` following an expression, it
starts a dereference assignment. Use a semicolon before a parenthesized
statement to avoid ambiguity with a call. Branch and loop bodies require
braces. The grammar describes expression forms before type checking. The
storage rules below restrict where arrays and references may appear.
The [standard output](#standard-output) section defines `text`.

### Functions and control flow

Every program defines exactly one `fn main() -> i32`. It takes no arguments.
Every function declares its parameter and result types. The compiler checks
all function bodies, including unused ones. Names are visible throughout
the file, so a function may call a later definition or call itself.

Each call evaluates its arguments left to right. A function accepts up to
six scalar or reference parameters and must return a scalar. Each argument
must exactly match the declared type. Scalar arguments copy their current
value. Reference arguments lend the caller's storage to the callee. A
standalone function call discards the scalar result.

A `while` condition must be a `bool`. The program evaluates it before every
iteration. A `break` exits the nearest enclosing loop. A `continue` jumps
to its condition. Both statements are illegal outside a loop. The checker
assumes that a loop might execute zero times, even if its condition is
the literal `true`.

A `return` ends a path immediately. An `if` requires a `bool` condition and
executes exactly the selected block. An absent `else` behaves like an empty
block. Every path through a function must reach a return. This is a
structural check. Even `if true { return 1 }` requires a return on the
other path. Unreachable statements after a return, break or continue are
errors. The same rule applies when neither arm of a branch can fall through.

```rakit
fn distance(a: i32, b: i32) -> i32 {
    if a >= b {
        return a - b
    }
    return b - a
}

fn main() -> i32 {
    return distance(3, 11)
}
```

This example returns 8. If the mathematical distance exceeds the largest
`i32`, subtraction traps under the checked arithmetic rules below.

### Names, values and memory

A parameter or `let` introduces an immutable binding. A `var` introduces a
mutable binding. Every local binding needs an initializer and becomes
visible after that initializer finishes. Assignment preserves the declared
or inferred type. For an indexed assignment the program checks the target
index before evaluating the right side, then writes the result.
Its scope ends at the closing brace of its block. A binding cannot reuse
a visible binding name. Sibling branches may use the same local name.
Functions and local values occupy separate namespaces. In `f(x)`, `f`
always denotes a function.

| Type | Values | Representation in the current backend |
| --- | --- | --- |
| `i32` | −2,147,483,648 through 2,147,483,647 | 32-bit two's complement |
| `u32` | 0 through 4,294,967,295 | 32-bit unsigned |
| `bool` | `false`, `true` | 32-bit slot containing 0 or 1 |

Scalar values copy. Each call owns its stack frame. Recursion can exhaust
the process stack. The compiler provides no bound on total stack use.

### Arrays and indexing

A fixed array `[T; N]` owns `N` contiguous four-byte scalar elements. The
length must be a decimal integer from 1 through 65,536. A literal such as
`[3, 7, 9]` may initialize a binding. All elements must have the same
scalar type. An annotation sets the element type and length. Otherwise
the checker uses the first typed element as context and defaults a list
of untyped decimal literals to `i32`. Elements evaluate left to right.

`values.len` is an `i32` constant. `values[i]` accepts an `i32` or `u32`
index. A decimal literal outside the range from zero through `N - 1`
triggers a compile-time error, including a negative literal. Other indices
are checked at runtime, even if an optimizer could infer their values.
An invalid index exits with status 103 before a read, write or borrow.

Use `var` to change individual elements. Whole-array reassignment and
nested arrays are unsupported. Pass an array by reference to a function
using `&[T; N]` or `&mut [T; N]`. Index a named array reference directly.

### Ownership and borrowing

A new binding initialized from an existing array takes ownership of its
storage. The old name becomes unusable. No elements are copied. If one
branch moves the array and reaches a join, the old name is unavailable
after the join. A branch that returns does not affect the remaining paths.
An array declared outside a loop cannot move inside that loop.

```rakit
fn main() -> i32 {
    let input = [3, 7, 9]
    var data = input
    {
        let p: &mut i32 = &mut data[1]
        *p = *p + 2
    }
    io.println(data[1])
    return 0
}
```

This program prints 9. Using `input` after its move would fail at compile
time. Accessing `data` directly inside the inner block after borrowing it
would also fail. The following rules govern all reference bindings.

- A shared borrow `&x` permits simultaneous readers and prevents mutation
  or movement of the borrowed storage. An exclusive borrow `&mut x`
  requires mutable storage and blocks direct access through the owner.
- A reference holds a typed 64-bit address. Use `*p` to read a named
  scalar reference and `*p = value` to write through an exclusive one.
  A reference to an array supports indexing and `.len`.
- An element borrow covers its whole array. Even two distinct indices
  cannot be borrowed exclusively at once. The compiler tracks a borrow
  of an element through a named array reference in the same way.
- A named borrow uses `let` and lasts through the end of its block. A
  standalone braced block shortens its scope. A temporary borrow used as
  an argument lasts through evaluation of later arguments and the call.
- A named reference can be passed directly to a matching parameter.
  This temporarily lends it to the callee. A second exclusive use in
  the same call is rejected.
- References cannot be copied into another binding, reassigned, nested,
  returned or placed in an array. There is no null literal, pointer
  arithmetic or integer-to-pointer conversion.

### Standard output

`io.println` is a built-in statement taking one scalar expression or one
double-quoted UTF-8 text literal. It writes the value and a line feed
to standard output. Integers print in decimal. Booleans print as `true`
or `false`. The statement does not require an import. Text literals are
available only as direct arguments to this statement.

Text may include escaped quotes (`\"`), backslashes (`\\`), line feeds
(`\n`), tabs (`\t`), carriage returns (`\r`) and null bytes (`\0`).
Unescaped physical line breaks and unknown escapes are invalid.

### Literal typing

1. An explicit binding type, an assignment target, a parameter or a return type supplies
   the expected integer type for an arithmetic expression.
2. In the absence of such a type, a typed operand on either side supplies
   the integer type. This includes a typed operand inside an arithmetic
   subexpression. A comparison supplies its own `bool` result and resolves
   its operands separately.
3. A decimal literal with no integer context defaults to `i32`. The
   expression `-2147483648` is valid. Unary minus always requires `i32`.
4. A literal outside the selected type's range is a compile-time error.
   A previously typed value never changes signedness implicitly.
   Boolean values and integers never convert implicitly.

```rakit
fn main() -> i32 {
    let limit: u32 = 4294967295
    let next = sub.wrap(limit, 1)
    if 4294967294 == next {
        return 0
    }
    return 1
}
```

Here `next` is a `u32`. The left literal of the equality inherits that
type from the right operand. Removing the type on `limit` would make its
initializer exceed the default `i32` range.

### Operators and failure behavior

Operators appear below in decreasing binding strength. Binary operators
within a row group left to right. Unary operators group right to left.
Binary operands evaluate left to right. The first trap ends the process.

| Operators | Operand types | Result |
| --- | --- | --- |
| Postfix `[i]`, `.len` | Named array or array reference | Element type or `i32` length |
| Prefix `&`, `&mut`, `*` | Borrowable storage or a scalar reference | Reference or scalar |
| Prefix `-`, `!` | `i32` for negation, `bool` for logical inversion | Operand type |
| `*`, `/`, `%` | Same integer type | Operand type |
| `+`, `-` | Same integer type | Operand type |
| `<`, `<=`, `>`, `>=` | Same integer type | `bool` |
| `==`, `!=` | Same scalar type | `bool` |

Ordinary integer arithmetic checks overflow in every build. Signed division
truncates toward zero. A nonzero signed remainder has the dividend's sign.
For example, `-7 / 3` yields `-2` and `-7 % 3` yields `-1`.

`add.wrap(a, b)`, `sub.wrap(a, b)` and `mul.wrap(a, b)` each require two
operands of one integer type. They compute the low 32 bits of the exact
result and interpret the bits in the operand type. The choice to wrap
applies to that operation only. In `add.wrap(a + b, c)`, the inner
addition still checks for overflow.

| Event | Observable process status |
| --- | --- |
| Normal return from `main` | Least significant eight bits of the returned `i32` |
| Overflow, unsigned underflow or negation of the minimum `i32` | 101 |
| Minimum `i32` divided by −1 or reduced modulo −1 | 101 |
| Division or remainder with a zero divisor | 102 |
| Index outside an array | 103 |
| Unrecoverable write error reported by the operating system | 104 |

Traps use the Linux exit system call and print no message. A program
can also return these status values explicitly.
The checker validates types and the range of literals. Expressions such
as `1 / 0` pass type checking and trap when evaluated.

### Bootstrap limits

The parser limits expression nesting to 64 levels, including grouped
expressions, calls, operators and the final leaf. Each function may nest
up to 64 levels of blocks, branches and loops. The compiler rejects
a local slot area larger than 1 MiB per function, including temporary
slots and padding. The internal calling convention and slot layout are
implementation details. They carry no compatibility guarantee for other
compilers or future releases.

## Memory and safety proposal

**Draft only.** The syntax and rules in this section are proposals for the
next implementation milestones. Compiler 0.0.2 does not parse them.

### Slices and dynamic storage

A future `u8` value occupies one byte. The proposed `usize` has the target's
address width. A slice `&[T]` would borrow a sequence of elements with a
runtime length, allowing one function to accept different array lengths.

```text
fn first_or_zero(bytes: &[u8]) -> u8 {
    if bytes.len == 0 {
        return 0
    }
    return bytes[0]
}
```

Heap allocation would require an explicit allocator and a fallible result.
The design needs to define destruction on normal returns, early returns,
loop exits and error paths before adding heap owners.

### Machine operations and safety boundaries

Typed operations such as `sub.wrap` provide the first layer of hardware
control. Future operations may expose carry flags and selected instruction
families. Raw pointer dereferences and arbitrary target assembly require
an explicit `unsafe` boundary. An assembly block must identify its target,
inputs, outputs, clobbered registers and memory effects. The programmer
is responsible for contracts the compiler cannot prove. Ordinary type
and scope rules still apply around the block.

The proposed `@no_alloc` contract covers the transitive set of calls.
A function with an unknown allocation effect cannot satisfy this contract.
Stack limits need a separate proof that includes frame sizes, call paths
and recursion. The draft makes no timing guarantee.

Self-hosting comes later. It requires data structures, text handling,
file operations and enough of the memory model to implement the compiler
in Rakit. The [bootstrap plan](compiler.md#self-hosting-plan) defines how
to verify that transition.
