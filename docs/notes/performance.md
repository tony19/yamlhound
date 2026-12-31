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

# Speed round of the Blood port

The same for `impl/blood`. It started with the ideas above and kept most of them.

## How to measure

```sh
cd impl/blood
blood build --opt 3 --lto full -o yamlhound
blood build yamlhound.inprocess.main --opt 3 --lto full -o inprocess
./inprocess 5 -c CONFIG --no-compat FOLDER
```

`src/inprocess/main.blood` does the same work as Rust's example, with the same options, and prints the same columns. The
output has the same length. Two columns are measured in another way:

- **Allocations** come from Blood's runtime (`std.perf.heap_allocs`), and Rust's from a counting allocator. Both count
  every request for memory, and growing a block as one. Blood's include blocks that its runtime hands out again without
  asking the system.
- **CPU time** comes from `std.sys.telemetry_sample_host`, and Rust's from `getrusage`.

Instructions come from the same counter of macOS in both.

## Results

Before → after, with Rust after its round next to it. Everything was measured in turns on the same evening, with a load
of 7 to 10. That is less than in Rust's round, so don't compare times with the tables above.

| In-process, one round, fixed mode | Instructions (M) | Rust | CPU ms | Rust | Allocations | Rust |
|---|---|---|---|---|---|---|
| community.general, default | 893 → 299 | 358 | 45.1 → 14.5 | 18.6 | 167,777 → 26,471 | 55,833 |
| community.general, quiet | 860 → 291 | 339 | 43.2 → 14.1 | 17.4 | 149,918 → 18,949 | 41,573 |
| kube-prometheus, default | 869 → 262 | 333 | 40.9 → 12.8 | 17.0 | 174,019 → 4,804 | 6,333 |
| kube-prometheus, quiet | 784 → 227 | 275 | 37.1 → 11.1 | 13.8 | 98,510 → 3,818 | 4,524 |
| wide | 449 → 162 | 251 | 20.3 → 7.1 | 10.9 | 38,700 → 1,200 | 3,100 |
| tiny file, 1,000 times | 23.2 → 12.7 | 25.2 | 1.2 → 0.6 | 1.0 | 23,000 → 13,000 | 34,000 |

| In-process, one round, compat mode | Instructions (M) | Rust | CPU ms | Rust |
|---|---|---|---|---|
| community.general, default | 849 → 289 | 340 | 43.4 → 14.2 | 17.8 |
| community.general, quiet | 816 → 281 | 321 | 41.8 → 13.8 | 16.7 |
| kube-prometheus, default | 791 → 254 | 312 | 37.6 → 12.4 | 16.3 |
| kube-prometheus, quiet | 706 → 218 | 254 | 33.6 → 10.7 | 13.1 |

Whole program, default config, `-f parsable`, fixed mode, medians of 40 runs:

| Whole program | Instructions (M) | Rust | CPU ms | Rust | Wall ms | Rust | Peak memory, MB | Rust |
|---|---|---|---|---|---|---|---|---|
| community.general, `-j1` | 1,437 → 783 | 879 | 87.1 → 49.6 | 56.8 | 87.8 → 50.2 | 57.4 | 4.5 → 4.2 | 5.6 |
| community.general, `-j2` | 1,444 → 794 | 883 | 94.2 → 72.3 | 80.6 | 58.5 → 26.8 | 29.3 | 5.1 → 5.8 | 6.3 |
| community.general, `-j6` | 1,450 → 835 | 909 | 105.0 → 96.9 | 106.0 | 36.8 → 29.0 | 30.1 | 6.8 → 6.8 | 7.2 |
| community.general, `-j18` | 1,460 → 852 | 919 | 175.0 → 112.1 | 122.1 | 34.6 → 30.1 | 30.8 | 10.6 → 8.8 | 8.1 |
| kube-prometheus, `-j1` | 922 → 312 | 390 | 47.5 → 17.3 | 22.4 | 48.2 → 17.9 | 23.0 | 9.7 → 6.1 | 10.0 |
| kube-prometheus, `-j2` | 936 → 318 | 394 | 48.9 → 19.0 | 24.5 | 27.5 → 10.6 | 13.5 | 15.8 → 10.3 | 13.4 |
| kube-prometheus, `-j6` | 942 → 321 | 398 | 45.6 → 20.3 | 25.9 | 13.4 → 6.2 | 7.5 | 25.2 → 17.9 | 21.5 |
| kube-prometheus, `-j18` | 948 → 326 | 402 | 54.2 → 25.8 | 31.7 | 11.4 → 6.1 | 7.0 | 31.3 → 22.0 | 24.9 |
| One tiny file | 15.0 → 14.7 | 15.7 | 1.2 → 1.2 | 1.2 | 1.6 → 1.6 | 1.6 | 2.8 → 2.8 | 2.5 |

The binary went from 1,410,497 to 1,476,672 bytes. Rust's has 1,677,232.

**Where Blood isn't better:** peak memory for a tiny file, and for community.general with 18 threads. Wall time for
a tiny file is a tie. For community.general with 18 threads, Blood was 2% ahead in the table, and 4% in another series.

**What the comparison doesn't show:** part of the lead comes from ideas of this round that Rust doesn't have yet, listed
under "For Rust". Another part comes from vector code inside Blood's library, which the rules allow. Rust's standard
library has little of it for this, and Rust's port may not use a library for it.

## Kept

Fewer instructions in-process, fixed mode, against the step before. *New* means that Rust doesn't have it.

| Idea | comm quiet | kube quiet | wide |
|---|---|---|---|
| Scan the whole text first (1) | −14% | −8% | −11% |
| Rules by kind of token (3) | −21% | −15% | −20% |
| Rules get the list of tokens and a number, not copies of four tokens | −3% | −2% | −2% |
| Forbidden characters and lengths by the library's search (2) | −9% | −17% | −16% |
| *New:* plain and quoted text ends by the library's search, single spaces don't end it (1, 2) | −12% | −25% | +4% |
| That search only for ASCII, 8 bytes at once when counting characters | +1% | 0% | −16% |
| One list of possible keys, insert two tokens at once, room from the start (1, 6) | −7% | −4% | −7% |
| One buffer for problem texts (4) | −1% (default config: −2%) | −1% (default config: −8%) | −1% |
| One list for the keys of `key-duplicates` (3) | −8% | −7% | −5% |
| *New:* `indentation` is called directly, not through the choice of rule | −3% | −2% | −2% |
| Parser changes its event in place, state as an argument (7, 8). *New:* events only hold numbers of tokens | −9% | −7% | −8% |
| A token has 32 bytes (1) | −2% | −1% | −1% |
| Look for `#` first (5). *New:* and test in place whether a line has ended, without a call | −5% | −4% | −4% |
| Skip spaces 8 at a time (10). *New:* `truthy` looks at the first letter | −5% | −17% | −3% |
| *New:* `line-length` and `trailing-spaces` are the only rules for ordinary lines | −1% | −2% | −1% |
| *New:* test in place whether a block ends, without a call | −1% | −1% | −1% |
| *New:* `truthy` compares the text in the file and doesn't decode it | −1% | −1% | −1% |

Only visible in the whole program:

| Idea | Effect |
|---|---|
| Lint while still looking for files (12) | Wall time for community.general: −24% at `-j2`, between −13% and +2% at `-j6`, **+4% to +13% at `-j18`**. kube: −5%, −6%, −5%. Up to 5% more instructions. |
| Look for a fixed part of an ignore pattern first (11) | community.general: −6% instructions. kube: −2%. |
| *New:* stop reading when a regular file has as many bytes as the system said | −1% instructions. Peak memory for kube `-j1`: 8.7 → 6.1 MB. |

**Idea 12 makes community.general slower with many threads.** Rust showed no difference there. The
cause isn't known. It was kept because both ports must have the same model, and because it helps at `-j2` and for kube.
The size of the effect varies between series. A later one of 40 runs, against the same source with the search done
first, gave these wall times in ms (search first → idea 12):

| | `-j2` | `-j6` | `-j12` | `-j18` |
|---|---|---|---|---|
| community.general | 39.8 → 28.3 | 28.8 → 30.5 | 30.1 → 31.5 | 29.4 → 31.8 |
| kube-prometheus | 12.6 → 12.0 | 7.8 → 7.5 | 7.6 → 7.4 | 7.7 → 7.5 |

**Threads.** The model is Rust's: the main thread looks for files and sends them to a channel, and up to N jobs start one
by one with the first files. They are `fork`s of `std.tasks`, which runs at most two more at once than there are CPUs.
So a `-j` above that adds nothing in Blood, while Rust starts up to 256 threads.

## Dropped

| Idea | Effect | Why |
|---|---|---|
| Shortcuts in `indentation` for numbers that fit in 64 bits | +0.2% to +0.5% | Slower |
| Boxed errors (1) | 0% | No difference |
| Forbid inlining of the rules | −0.1% to −0.2% | Too little for 15 annotations |
| Views instead of copies of the stack in `indentation` | −0.3% to −0.4% | Too little for less clear code |
| A scanner for each mode | at most −0.5% | Measured with the mode as a constant |

Rules without boxes doesn't apply: in Blood they never had any. Two of Rust's ideas weren't tried either: large files
first, and line starts from the scanner.

## For Rust

In the order in which they are worth trying:
1. Parser events that only hold numbers of tokens.
2. Test for the end of a line in place before calling the function that checks lines.
3. `indentation` outside the choice of rule, because every token goes through it.
4. Only `line-length` and `trailing-spaces` for lines that aren't empty, first or last.
5. `truthy`: compare the text in the file, after a test of its length and first letter. A plain text over several lines
   always has a space or line break, so it is never one of the words.
6. Stop reading at the size that the system said. Rust's `read_to_end` needs one more call for each file.
