# Speed round of the Rust port

What was tried in `impl/rust`, what it changed, and how to do the same in Blood. The rules are in
[benchmarks.md](../specs/benchmarks.md), the design in [design.md](design.md).

## How to measure

```sh
cd impl/rust
cargo build --release                      # the headline build
cargo build --profile unchecked            # the same without overflow checks
cargo run --release --example inprocess -- 5 -c CONFIG --no-compat FOLDER
```

`examples/inprocess.rs` loads the files first, then lints them all in each round. It prints instructions, CPU time and
allocations per round. None of it is in the program.

The Mac was busy, so changes were judged by **instructions**: they vary by about 0.1% in-process and 1% for the whole
program. Old and new binaries took turns, and the lowest value of each counts.

**Workloads:** both corpora with the default config and with a config that reports little ("quiet"), in both modes. Also
a tiny file, and a text in Chinese and Russian ("wide") so that nothing gets tuned to ASCII.

## Results

Before → after. Instructions are in millions. "Whole program" is the default config with `-f parsable`, fixed mode,
medians of 40 runs. The Mac had a load of about 33 at the time, so trust the instructions most. Wall times moved by up to
10 ms between two such series.

| In-process, one round | Instructions, fixed | Instructions, compat | CPU ms, fixed | Allocations, fixed |
|---|---|---|---|---|
| community.general, default | 861 → 358 | 827 → 340 | 55.9 → 21.3 | 149,196 → 55,833 |
| community.general, quiet | 826 → 339 | 791 → 321 | 55.3 → 20.2 | 136,851 → 41,573 |
| kube-prometheus, default | 897 → 332 | 836 → 312 | 53.3 → 19.0 | 102,402 → 6,333 |
| kube-prometheus, quiet | 773 → 275 | 713 → 254 | 45.9 → 13.7 | 76,288 → 4,524 |

| Whole program | Instructions | CPU ms | Wall ms | Peak memory, MB |
|---|---|---|---|---|
| community.general, `-j1` | 1,722 → 1,141 | 140 → 99 | 150 → 113 | 5.6 → 5.9 |
| community.general, `-j6` | 1,728 → 1,148 | 182 → 139 | 69 → 56 | 6.8 → 7.1 |
| community.general, `-j18` | 1,728 → 1,161 | 208 → 158 | 66 → 57 | 8.1 → 7.5 |
| kube-prometheus, `-j1` | 983 → 412 | 69 → 32 | 73 → 38 | 12.6 → 11.1 |
| kube-prometheus, `-j6` | 995 → 420 | 83 → 37 | 28 → 15 | 25.3 → 21.9 |
| kube-prometheus, `-j18` | 997 → 422 | 85 → 39 | 24 → 13 | 27.6 → 23.3 |
| One tiny file | 17.6 → 17.6 | too short | too short | 2.6 → 2.5 |

Without overflow checks, the whole program needs 2% to 4% fewer instructions for community.general and 3% to 10% fewer
for kube-prometheus. The binary went from 1,644,128 to 1,677,232 bytes.

## Kept

Percentages are fewer instructions in-process, fixed mode, against the step before. *comm* is community.general, *kube*
is kube-prometheus.

| Idea | comm quiet | kube quiet | wide |
|---|---|---|---|
| 1. Scan the whole text first, and the six other changes listed below | −37% | −31% | −26% |
| 2. Test 16 bytes at once when searching | −12% | −25% | −3% |
| 3. Rules by kind of token, and a list instead of a hash table for keys | −17% | −16% | −12% |
| 4. One buffer for problem texts, own number output | +1% (default config: 0%) | +1% (default config: −12%) | +1% |
| 5. Look for `#` first, no table for the default tags | −2% | −4% | 0% |
| 6. Token list with room from the start, insert two tokens at once | −3% | 0% | −1% |
| 7. Parser changes its event in place | −2% | −1% | −1% |
| 8. Parser takes the state after a node as an argument | −2% | −2% | −2% |
| 9. Fewer calls for `document-start`, `truthy` compares by `match` | −3% | −2% | −4% |
| 10. Skip spaces 8 at a time | 0% (compat: +2%) | −11% (compat: −3%) | +1% |

Two more only show in the whole program:

| Idea | Effect |
|---|---|
| 11. Look for a fixed part of an ignore pattern before running it | comm: about −6% instructions. kube: −3%. |
| 12. Lint while still looking for files | comm: wall time −33% at `-j2`, −9% at `-j6`, none at `-j18`. kube: −8%, −4%, none. |

### 1. Scan first
These were measured together, so there is no number for each.
- The scanner fills a list of tokens, and the parser and the linter go through it. Before, both asked for token *i*, which
  checked each time whether it was final and moved it.
- Each rule says which kinds of tokens it wants.
- Plain and quoted text ends at a byte from a 256-entry table. Single spaces inside plain text, and all spaces inside
  quotes, don't end the loop.
- The column is `position - base of the line`, instead of a counter.
- Errors are boxed, so that a `Result` without one is small.
- A token has 32 bytes instead of 36. The flag for "not indented" follows from the indentation.
- The possible keys are a plain list with a count of dropped ones, instead of a ring buffer.

### 2. Sixteen bytes at once
`text::find_byte` goes through groups of 16 bytes and combines the test of all of them with `|`. The test must not branch
(`|` and `&`, not `||` and `&&`), and then LLVM turns it into vector code by itself. It is used for forbidden characters,
line ends, comments and block scalars. In a group with other characters, go through it byte by byte, and don't test the
group again after each one: that made *wide* 19% slower at first.

It isn't used for plain and quoted text, which is too short.

### 3. Rules by kind, and keys
- For each kind of token, a bit set says which rules want it. The loop takes the lowest bit until none is left.
- `key-duplicates` keeps the keys of all open mappings in one list, as views of the text. It compares one by one up to 16
  keys. A mapping with more gets a hash table, so large ones don't take quadratic time.

### 4. Problem texts
Texts with values are written into one buffer for the file, and a problem holds a range of it. Static texts stay static.
The output writes numbers itself. It pays off with many problems: allocations for kube fell from about 102,000 to 7,000,
together with idea 3.

### 5. Gaps between tokens
Most gaps have no `#`, so a search for one comes before splitting the gap into lines. The scanner looks at the first byte
before comparing with `---`. The tags `!` and `!!` are answered in code instead of being put in a table for each document.

### 6. Token list
It starts with room for one token per 8 bytes. That is more memory asked for, but unused pages cost nothing.
A key in a new mapping needs two tokens in front of it, which now move the others once.

### 7 and 8. Parser
The syntax check doesn't look at events, so copying them out was wasted. The state after a node was pushed on the stack
and popped again right away for every scalar. Now only collections push it.

### 10. Spaces
`text::count_spaces` compares 8 bytes with 8 spaces. Fixed mode also tested for a document marker at each space, and now
does so once. Worth it for deep indentation. In compat mode, files with little indentation got 1.5% slower.

### 11. Ignore patterns
`yaml-files` is matched against every file in a folder, and each pattern tried every position. Now each has its longest
text without wildcards, such as `.yaml`, and a path without that can't match. This only skips the matcher when it
would find nothing.

### 12. Threads
See Threads in the design. With `-j N`, N threads lint and the main thread looks for files, so for that time one more is
busy than before. **This changes the threading model, so both ports should have it, or neither.**

## Dropped

| Idea | Effect | Why |
|---|---|---|
| 64-bit instead of 128-bit numbers in `indentation` | under −1% | Would change messages for huge numbers in a config |
| Read a file without asking for its size (8 KB or 64 KB first) | comm −0.8%, kube −0.3% | Too little |
| Go through set bits only when setting up the rules | 0% (tiny file: −1%) | LLVM had already vectorized the loop |
| Another loop in `count_spaces`, or one space on its own | mixed, within 1.5% | No clear gain |

## Not tried
- **Rules without boxes.** Setting up the rules takes about 11,000 instructions a file, 4% for comm.
- **Two compiled scanners,** one for each mode.
- **Large files first with `-j`.** It needs the size of every file before starting.
- **Recording line starts in the scanner,** so that the linter needn't search for them.

## Where the time goes now
- community.general: about two thirds of the instructions are in the system, for opening and reading 1,304 files
  and listing 1,056 folders. No change to the linter can speed that up.
- In-process, the scanner is about a third, then the walk through tokens and lines, and `indentation`.
- A tiny file takes about as long as starting an empty Rust program.
- Above about 6 threads, community.general doesn't get faster, while its CPU time goes up.

## Unsafe code
None in the program. The in-process benchmark has some, to count allocations and to ask the system for instruction counts.
