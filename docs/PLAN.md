# Plan

The work in order. Decisions are in [adr/](adr/README.md), and requirements are in [specs/](specs/README.md).

**Status:** approved 2026-12-30.

## Phases

Reviews use fresh subagents that get the code and this plan, not the author's conclusions. Each finding needs a
failing input or a file and line. Two agents never edit the same files at once.

**Phase 0: install and prove it's possible**
1. Install the pinned tools. Time the original on both corpora.
2. Blood trial program covering the risky parts: unsorted folder listing, regex, exit code 255, terminal detection,
   stdin, environment variables, a large state machine, parallel work with ordered output, an LTO build, and
   address and thread sanitizer runs.
   **Gate:** all work, or have a workaround we can live with. Otherwise stop and report.

**Phase 1: references and tests**
1. Build the test runner and extract inputs. Reproduce every fix and crash in the [behaviour spec](specs/behaviour.md).
2. Write the patched reference.
3. **Review:** one agent attacks the patched reference against the spec and policy. Another plants bugs to see
   whether the tests catch them.
   **Gate:** T3 and T4 pass for the patched reference.

**Phase 2: Rust**
1. Round 1, correct: scanner and parser, then linter and CLI, then rules and config. Review and fix.
2. Round 2, fast: profile, optimize, add `-j`. Review correctness and concurrency, and fix.
   **Gate:** T1, T2 and T4 pass, plus a longer fuzz run, with nothing outside the allowlist.

**Phase 3: Blood**
Same rounds, plus T5. Compiler bugs go in `BLOOD_NOTES.md` with a small reproduction.
**Gate:** T1, T2, T4, T5 and the longer fuzz run pass, and sanitizer runs are clean.
**Stop and ask** if a compiler bug has no workaround, or if round 1 still fails after three review rounds.

**Phase 4: measure**
1. One last swap of optimization ideas, then rerun every tier on the exact binaries to be timed (matched by hash).
2. Benchmark and write `RESULTS.md`, including where each port loses.
3. **Review:** a fresh agent reruns the benchmarks from the written instructions.

**Phase 5: pick one**
1. Apply [ADR 0006](adr/0006-choosing-the-winner.md) and record the result in a new ADR.
2. Tag the losing implementation, then remove it and its CI jobs.

## Risks

| Risk | Response |
|---|---|
| Blood is pre-alpha, and its own docs say its safety checker accepts some unsafe programs | Pinned version, sanitizer runs, stop rules |
| Fixed mode hides errors that matter to PyYAML users | `--compat`, explained in the README and `--help` |
| Matching Python exactly takes longer than the YAML work | Checklist in section 2, tested early |
| Results reflect the porter's skill more than the language | Equal rounds, shared ideas, profiles published |
