# Design: Genesis identity and first awakening

See `docs/architecture.md` (components, state machine) and `docs/awakening-sequence.md`. The engine function `activate` is atomic; the greeting is produced before it by `Brain::greeting` and passed in. Serial assignment takes the lowest free number or validates a supplied one against the serial map.

Decisions: see `docs/adr/`. Priorities: P0 reliability before P1/P2.
