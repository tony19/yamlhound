# Blood notes

Blood 0.0.28 on macOS arm64, with Apple clang 21.0.0.

## Phase 0 trial: passed

A small scanner that walks a folder, reads files in parallel and prints counts in order.

| Check | Result |
|---|---|
| Same output as a Python version, on both corpora, at 1 and 18 workers | Match |
| 100 repeat runs at 18 workers | 100 identical |
| `--opt 3 --lto full` build | Works |
| Address and thread sanitizer runs | Nothing reported |
| 50 MB file, unsorted folder listing, regex with a runtime budget, stdin, environment, exit code 255 | Work |

Terminal detection was only checked with output that wasn't a terminal.

## Things to know

- Tests share a namespace with functions, so `test "scan"` clashes with `fn scan`.
- `b"..."` takes ASCII only. Write other bytes as `\xNN`.
- `std.sys.Fs.list` sorts by name. `std.os.list_dir` keeps directory order, and needs `std.os.Libc` and `ffi: Ffi {}`.
- `regex.Matcher` has no `is_match` method, although the package README mentions one. Use `is_match_bytes_at`.
- `main` provides the host services. Other functions list what they use in `needs { }`.
- The build cache is in `~/.cache/blood`. Blood has an error code for caches inside a checkout, so it stays there.
- `regex.Matcher.compile` needs `budget: .Runtime` for patterns that aren't known when compiling.
- `x ?? break` and `x ?? return y` handle a failure without naming it. `catch { _ => ... }` does the same, but
  `blood lint` warns about it, and warnings make it fail.
- `let` variables can always be changed. `match` and `is` can't change what they look at.
- Structs that hold views need `from { }` on functions that return them. A view that comes out of a `mut` parameter
  blocks later changes to it, so pass the source text separately.
- `blood lint` advises against `Copy` structs over 64 bytes. Advice doesn't make it fail.
- `blood test` caches results. Tests whose code didn't change aren't run again.
- Compiler and library limits are in [BLOOD_NOTES.md](../../BLOOD_NOTES.md).

## The program

It follows [the design](design.md), in `impl/blood/src`. What is different from the Rust version:

- **Config values.** Option checks read the YAML values directly. There is no second type for them.
- **Regular expressions.** Characters that a pattern treats the same become one symbol, in the pattern and in the text.
  The engine then only sees a small alphabet, and its own idea of `\w`, `\s` and `$` doesn't matter.
- **Large numbers.** Blood has no 128-bit integers. `Wide` holds two 64-bit parts, and stops at 4·10^36.
- **`-j`.** Whichever thread finishes the next file in order also prints it, and those that waited for it. There is no
  separate thread for printing. `std.tasks` runs at most 64 jobs at once.
- **Home folder.** It comes only from `HOME`. Rust and Python also look in the user database if `HOME` isn't set, which
  Blood's library can't do. Without `HOME`:
  - There is no user config, unless `XDG_CONFIG_HOME` or `YAMLLINT_CONFIG_FILE` gives a path without `~`.
  - A `~` or `~/…` in `YAMLLINT_CONFIG_FILE` leads nowhere, so the default config is used. It never means a folder with
    the name `~`.
  - The search for a project config goes up to `/` instead of stopping at the home folder.
- **Limits of regular expressions.** Patterns are refused if they have more than 31 needed groups inside each other, more
  than 2,097,152 parts after writing out all repeats, more than 16,384 different characters and sets, or are longer than
  about 262,144 characters (1,048,576 if few are different). Nested `+` counts double at each level, so
  `(x(x(…)+)+)+` is refused from 20 levels. [BLOOD_NOTES.md](../../BLOOD_NOTES.md#what-is-still-refused) has the details.

No `std.Unsafe` is used.
