# 0006. How the winner is chosen

**Status:** accepted, 2026-12-30

## Context

Rules set after seeing results are easy to bend, so these are set first.

## Decision

1. An implementation must pass every test to be considered.
2. The faster one on the Rust vs Blood headline benchmark is recommended.
3. A gap under 3% is a tie, and Rust wins ties, because Blood is pre-alpha with no backward compatibility before 1.0.
4. The owner makes the final call.

## Consequences

If Blood wins, upkeep includes following its breaking changes.
