# Compiler and library problems in Blood 0.0.28

Found while writing `impl/blood`, on macOS arm64. No compiler bug and no wrong result of the standard library was found.
These are limits that got in the way.

## `regex` has lower limits than REGEX.md

REGEX.md allows groups 50 levels deep, and doesn't limit the length of a pattern. The engine has four limits, all fixed
in its source (`pkg/regex`). `CompileOptions { budget: .Runtime }` gives the highest ones.

| Limit | In the source |
|---|---|
| 31 groups inside each other | `PAT_DEPTH` |
| 2,097,152 nodes, or instructions, after writing out all repeats | `PIKE_RUNTIME_MAX_OPS` |
| 16,384 different sets of characters | `PAT_RUNTIME_ATOMS` |
| 1,048,576 bytes of pattern | `PAT_RUNTIME_BYTES` |

The count of nodes is too high for `X+` and `X{m,}`. `pat_node_cost` in `parse/analyze.blood` counts `X` m + 1 times,
but `pike_lower` in `pike/compile.blood` writes it m times, because the last copy is also the loop. So each `+` around
another one doubles the count, though the program hardly grows. `*` doesn't have this problem.

```blood
namespace rx

priv fn is_accepted(before: str, after: str, depth: u64) -> bool {
    let pattern = "a"
    for _ in 0..depth { pattern = "${before}${pattern}${after}" }
    (try regex.Matcher.compile(pattern, regex.CompileOptions { budget: .Runtime })).is_ok()
}

pub fn main() -> u8 {
    provide { std.sys.Host } {
        for (before, after, depth) in [
            ("(?:a|", ")", 31u64), ("(?:a|", ")", 32),    // true, false: "groups nest too deep"
            ("(?:x", ")*", 31), ("(?:x", ")+", 19),       // true, true
            ("(?:x", ")+", 20),                           // false: "exceeds the 2097152 node budget"
        ] {
            std.sys.Stdio.eprintln("${before}${after} ${depth}: ${is_accepted(before, after, depth)}")
        }
    }
    0
}
```

Workaround: `pattern.blood` makes patterns smaller before the engine sees them, without changing what they match.

- Groups that change nothing are left out, so `((((x))))` works at any allowed depth. `a|(b|c)` becomes `a|b|c`.
- A repeat of a repeat becomes one repeat where that is the same: `(X+)+` is `X+`, `(X*){3}` is `X*`, `(X+){1000}` is
  `X{1000,}`, `(X{1,2}){3,}` is `X{3,}`.
- `X+` becomes `X*` if `X` can match nothing.
- Each set of characters is written as short as possible.

### What is still refused

Such a pattern is a config error, with our message for unsupported patterns. Python and the other versions accept it.

- **More than 31 groups inside each other** that are needed: those with a `|`, and those with a quantifier around more
  than one part. Example: `(x|y(x|y(…)z)z)` with 32 levels.
- **More than 2,097,152 parts after writing out all repeats.** A character, set, `^`, `$` or `\b` counts as 1, and each
  `|` as 1. `X{m}` counts as m times `X`, `X{m,n}` as n times `X` plus n − m, `X*` as `X` plus 1 or 2, and `X+` and
  `X{m,}` as m + 1 times `X` plus 1. Examples of the first ones that are refused:
  - `(abab…){1000}` with 2,098 characters in the group. A pattern that has more than about 60 different characters
    reaches the limit earlier, because the engine then counts the bytes of our symbols: at 1,074 characters with 100
    different ones, and at 734 if all are different.
  - `+` inside each other with something else between them: `(x(x(…)+)+)+` with 20 levels, `(x(x(…)+y)+y)+` with 19, and
    `((x(x(…)+)+)+){1000}` with 11 levels inside the `{1000}`.
- **More than 16,384 different characters and sets,** compared as they are written, so `a` and `\x61` are two. With `\b`
  it is one less.
- **Very long patterns.** Of ordinary characters, 262,144 always fit, and up to 1,048,576 if at most 51 are different and
  there is no `\b`. Sets, `\n`, `$`, groups and repeats take more space.

Refusing takes linear time. Searching takes time in proportion to the size of the pattern times the length of the value.

## A copied view still counts as borrowed

`src` is a copy, and the bytes that it points to don't belong to the scanner. The compiler still refuses the call,
because it can't tell that they are independent.

```blood
namespace lend

@derive(Copy)
struct Source { bytes: [u8] }

struct Scanner { src: Source, at: u64 = 0 }

fn Scanner.next(mut s: Scanner) -> u8 {
    s.at += 1
    s.src.bytes[s.at - 1]
}

fn first(mut s: Scanner) -> u8 {
    let src = s.src
    let _ = s.next()    // refused: LenderKilled
    src.bytes[0]
}
```

Workaround: pass `src` to the function next to the scanner.

## `std.tasks` runs about one job for each CPU at once

Measured with files that are pipes: two more than there are CPUs, 20 on the Mac with 18. Other `fork`s wait until one of
them ends, even if all of them only wait for a pipe. `BLOOD_THREADS` changes the number, but a program can't.
A larger `-j` therefore has no effect. The output is the same.
