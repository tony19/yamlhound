# Compiler and library problems in Blood 0.0.28

Found while writing `impl/blood`, on macOS arm64. No compiler bug and no wrong result of the standard library was found.
These are limits that got in the way.

## `regex` refuses more than 31 nested groups

REGEX.md allows 50. The error is "groups nest too deep". No compile option raises the limit.

```blood
namespace rx

priv fn nested(depth: u64) -> str {
    let pattern = "x"
    for _ in 0..depth { pattern = "(?:a|${pattern})" }
    pattern
}

pub fn main() -> u8 {
    provide { std.sys.Host } {
        for depth in [31u64, 32] {
            let options = regex.CompileOptions { budget: .Runtime }
            let result = try regex.Matcher.compile(nested(depth), options)
            std.sys.Stdio.eprintln("${depth}: ${result.is_ok()}")    // 31: true, 32: false
        }
    }
    0
}
```

Workaround: `pattern.blood` leaves out groups that change nothing, so `((((x))))` works at any allowed depth. Only a
pattern that really needs 32 or more groups inside each other is refused, with our message for unsupported patterns.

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

## `std.tasks` runs at most 64 jobs at once

A larger `-j` counts as 64. The output is the same.
