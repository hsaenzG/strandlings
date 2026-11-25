# ADR 0006: Consolidate overlapping documents and specifications

Status: accepted.

## Decision
The master prompt lists about 40 documents with heavy overlap (ambient life, activity state machine, autonomy scheduling, power management). They are consolidated into `autonomy.md`, `game-mechanics.md`, `firmware-setup.md` (protocol included) and `architecture.md` (all diagrams). Kiro specs are grouped by subsystem with shared requirements referenced, not repeated.

## Consequences
+ One place per fact. - Some requested file names do not exist; the docs index maps them.
