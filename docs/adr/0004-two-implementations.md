# 0004. Build in Rust and Blood, keep one

**Status:** accepted, 2026-12-30

## Context

The project compares two languages, but only one implementation will be maintained.

## Decision

Both live under `impl/`, build a command called `yamlhound`, and share the specs, tests and benchmarks outside `impl/`. Nothing shared, and nothing users see, names a language.

## Consequences

Removing the losing implementation only touches its folder and its CI jobs.
