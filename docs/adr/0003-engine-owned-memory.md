# ADR 0003: Engine-owned memory; harness long-term memory off

Status: accepted.

## Context
Strands Harness can extract long-term memory in the background, using extra model calls. The event needs memories that are capped, deterministic, consent-aware and visible to the passport.

## Decision
Memories live in `Strandling.event_memories` (200 max, the awakening memory pinned, idempotent keys, private by default, owner-selected for public). Harness `memory(false)`. Harness *sessions* stay on (conversation context per creature).

## Consequences
+ No inference outside the per-device budget; the passport can safely select memories.
- No semantic recall. Retrieval is by recency and `with`. Revisit with AgentCore Memory (P2).
