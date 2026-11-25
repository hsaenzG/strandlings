# Design: The First Encounter quest, rewards and achievements

Quest state machine and templates in `docs/game-mechanics.md`; multi-agent flow in `docs/architecture.md`. `complete_quest` takes ledger key `quest-complete:<id>` first. `after_change` loops achievements and `settle_rewards` until stable.

Decisions: see `docs/adr/`. Priorities: P0 reliability before P1/P2.
