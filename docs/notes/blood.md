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
