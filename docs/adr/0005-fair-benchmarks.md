# 0005. Compare the languages fairly

**Status:** accepted, 2026-12-30

## Context

Default settings favour one side. Blood keeps integer overflow checks in release builds and Rust drops them.

## Decision

Same algorithm, no explicit SIMD, matching optimization settings, and overflow checks on in both. Rust defaults are reported separately. Details are in the [benchmark spec](../specs/benchmarks.md).

## Consequences

The compiler backends still differ: Rust uses its own LLVM and Blood uses the system Clang. We can only report that.
