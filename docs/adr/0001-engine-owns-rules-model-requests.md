# ADR 0001: The engine owns the rules; the model only requests

Status: accepted.

## Context
Agents hallucinate and can be prompt-injected. A collectible game needs reward integrity, unique serials and reproducible quest outcomes. Small models (Nova Lite) sometimes narrate an action instead of calling the tool.

## Decision
All state changes go through `strandlings-core::Engine`. Tools are bound to one creature and call engine methods as `Actor::Agent`. There is no grant tool. Rewards flow through an idempotency ledger. After each model turn the brain verifies that the expected state change happened, and otherwise performs the turn with rules.

## Consequences
+ A fully compromised prompt cannot mint items or act as another creature. Tests replay without a model.
+ Every decision is labelled with its source.
- Some model turns are wasted when verification fails. Accepted: the demo stays correct.
