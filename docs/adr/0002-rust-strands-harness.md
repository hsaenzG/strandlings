# ADR 0002: Rust with the Strands SDK and Strands Harness

Status: accepted (requested for this project).

## Context
The master prompt assumed Python. The session subject is the Strands Harness SDK, and a deterministic engine benefits from Rust's types, no GC pauses and a single static binary on a stage laptop.

## Decision
Use `strands` (Rust SDK) for typed tools (`#[tool]`, `#[tools]`) and `strands-harness` (`create_harness`) for each creature's agent, locked down: no shell, files or web tools, no skills, no background tasks, caching off, sessions on per creature.

## Consequences
+ The same `Agent` type the audience sees in the talk. `MockModel` makes the agent testable offline.
- Both crates are 0.x developer previews and are consumed by path from a local checkout (`../harness-sdk-rust`); pin them before shipping.
- The harness default system prompt and tool schemas cost about 15 K input tokens per turn (see cost-estimation.md).
