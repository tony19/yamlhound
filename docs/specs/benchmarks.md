# Benchmarks

How the original, the Rust version and the Blood version are compared.

**Same in both ports**
- Algorithm, data layout where possible, and threading model.
- Handwritten hot path, config loader and ignore matching. The regex engine is the only library.
- Plain file reads (no mmap), one buffered write per file.
- No explicit SIMD in our code. SIMD inside a language's standard library is allowed, because every program in that
  language gets it. Blood's library uses it to search bytes and to check UTF-8. In Rust the compiler vectorizes our
  own search loop. The report says so, and also gives a Rust build that searches with `memchr`, which `regex` already
  brings in. That build shows how much this matters, and isn't the headline.
- Close to zero allocations per token. Allocation counts are reported, because Blood keeps small freed blocks per
  thread and Rust uses the system allocator.
- Effort: the same number of optimization rounds, and ideas from one port are offered to the other.

**Builds**

| | Rust | Blood |
|---|---|---|
| Optimization | `opt-level=3`, fat LTO, 1 codegen unit, `panic=abort` | `--opt 3 --lto full` |
| Overflow checks | On for the headline. A default build is also reported. | Always on |
| CPU | `apple-m1` | `apple-m1` |
| Compiler backend | Rust's own LLVM | Apple clang 21. **A limit we can only report.** |

**Headline results**
1. Original vs both ports, compat mode, one thread.
2. Rust vs Blood, fixed mode, one thread.

The number for the second one, which [ADR 0006](../adr/0006-choosing-the-winner.md) uses: the whole program's wall time
for each corpus with each of the two configs, Blood divided by Rust, and the geometric mean of those four ratios. The
in-process results are reported next to it, and the report says so if they disagree.

`bench/build.sh` builds what is timed, and `bench/measure.py` runs all of this.

Both ports run every workload in both modes.

| Workload | Shows |
|---|---|
| In-process: files preloaded in memory, linted repeatedly | The language comparison, without file I/O |
| kube-prometheus, repeated: 124 files, 5.9 MB, largest 1.1 MB | End to end, few large files |
| community.general, repeated: 1,304 files, 2.9 MB | End to end, many small files |
| One tiny file | Startup only |
| The two corpora at `-j6` and `-j18` | Scaling. This Mac has 6 faster and 12 slower cores. |

- Repeat folders on the command line until each port runs for at least a second.
- Fixed config file, `-f parsable`, clean environment. A second config with few findings, so printing doesn't dominate.
- Alternate the order of tools between rounds. 3 to 5 runs for the original, 30 or more for the ports.
- Report wall and CPU time, confidence intervals, memory, binary size, clean build time and lines of code. A gap
  under 3% is a tie.
- The original scans each file twice. If a port scans once, the report says that part of the gain is the algorithm.
