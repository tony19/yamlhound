# 0008. Pin every version

**Status:** accepted, 2026-12-30

## Context

Blood releases several times a week, and results must be repeatable.

## Decision

yamllint 1.38.0, PyYAML 6.0.5, pathspec 1.1.1, Python 3.15.2, Rust 1.101.0, Blood 0.0.28, regex 1.13.2 and hyperfine 2.0.0. None of these change until the comparison is finished.

## Consequences

Dependabot pull requests for pinned packages wait until then. Blood updates are manual.
