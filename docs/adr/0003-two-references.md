# 0003. Test against two running references

**Status:** accepted, 2026-12-30

## Context

Compat can be compared with the original. Fixed mode has nothing to compare with, and two ports agreeing could mean they share a mistake.

## Decision

The original yamllint is the reference for compat. A patched copy of PyYAML and yamllint is the reference for fixed mode. The patched copy is reviewed before either port relies on it.

## Consequences

- Every expected result comes from running code.
- The patched copy is one more thing to write and review.
