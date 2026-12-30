# 0002. Fix PyYAML quirks by default, with a compat switch

**Status:** accepted, 2026-12-30

## Context

yamllint inherits PyYAML scanning quirks that reject valid YAML 1.2, such as a tab after a colon. Fixing them means accepting files that PyYAML programs such as Ansible still reject.

## Decision

Fixes are on by default. `--compat` or `compat: true` in the config restores the original behaviour. A file that passes the syntax check today must never start failing it.

## Consequences

- People linting files for PyYAML programs should turn compat on.
- Both modes need testing.
- Compat gives a strict check against the original.
