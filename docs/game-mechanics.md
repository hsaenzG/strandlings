# Game mechanics

All rules live in `crates/strandlings-core/src/engine.rs` and `content/*.json`.

## Social progression

```mermaid
flowchart LR
  A["Awakened"] -->|proximity| B["Met (discovered)"]
  B -->|"both introduce_self"| C["Friends"]
  C -->|propose_quest| D["Proposed"]
  D -->|"both accept"| E["Active"]
  D -->|"any decline / 5 min"| X["Declined / Expired"]
  E -->|"challenge solved"| F["Completed"]
  E -->|"5 min"| X
```

- **Proximity** needs both creatures awakened and records the encounter once (Social Butterfly counts distinct creatures). It is discovery only, never authentication.
- **Friendship** needs *mutual* introductions, so neither side can force it.
- **Quests** are between friends. One active quest per creature. `first-encounter` can happen once per pair.

## Quest templates

Defined in `content/quests.json`. The template fixes mechanics, steps, TTL and reward. Strands writes only title, description and the celebration line, and the engine truncates them (40/160/84 characters).

| Template | Mechanic | Steps | Reward | Counts as dance |
|---|---|---|---|---|
| `first-encounter` (Genesis only, once per pair) | sequence relay | 4 | Genesis Commemorative Badge + Space Explorer Helmet (then Genesis Builder → Crown) | yes |
| `cloud-relay` | sequence relay | 6 | none (feeds Cloud Explorer) | no |
| `beat-match` | beat sync | 4 | none | yes |

**Sequence relay.** The sequence of symbols (`back`, `left`, `middle`, `right`, the four physical buttons) comes from `SHA-256(quest id, index)`: reproducible, not random. Step *i* belongs to participant *i mod 2* and each device is shown only its own steps. A step is accepted only on its owner's turn with the right symbol; a wrong symbol on your own turn restarts the relay; a step submitted out of turn is ignored.

**Beat sync.** Both participants tap; the *k*-th taps must be within 350 ms. A mistimed pair drops that beat for both.

**Independent decisions.** Each creature decides alone (`decide_quest_invitation`). The offline rule is `hash(quest, agent) % 100 < personality_base + template_bonus + friend_bonus (15)`. The four built-in personalities are pinned by a test so that the stage pairings accept The First Encounter.

## Completion and rewards

`complete_quest` takes a ledger key `quest-complete:<id>` first. Then, for both participants: counters, one unique memory each (`The First Encounter: Null and I solved "..." together.`), a `Celebration` with `start_at = now + 1500 ms` and the same correlation id, a `CELEBRATE` command and `celebrate` activity for each, and `after_change` (achievements and rewards). Replaying or resubmitting grants nothing.

## Wardrobe

See [event-collectibles.md](event-collectibles.md). In short: owned items only, one per slot, humans lock the outfit for ten minutes, exchanges need both humans.

## Inference and activity budgets

| Setting | Default | Range |
|---|---|---|
| `max_inferences_per_device_per_hour` | 12 | any |
| `max_inferences_global_per_minute` | 20 | any |
| `cloud_decision_interval_s` | 240 | 30-3600 |
| `local_activity_min_s` / `max_s` | 15 / 45 | 5-600 / up to 1200 |
| `jitter_pct` | 20 | 0-50 |
| `outfit_lock_s` | 600 | |
| `frequency` | normal | low (×2 delay), normal, high (÷2) |

## Not implemented from the master prompt

Hunger, energy and happiness needs, levels and XP, feeding/playing mechanics, and the four-personality *needs* simulation are outside the Genesis extension and are **not built**. The structure for them is the same: a counter in `Strandling`, a deterministic rule in the engine, a condition in `achievements.json`.

## Missions

* **Quests** (two creatures): sequence relay and beat match. A presenter can mark a participant as a software partner (`auto` on the quest trigger) so one physical badge can finish a quest alone; the partner answers its own turns in a relay and taps with the player in beat match.
* **Runner** (one creature): a side-scroller with a model-made world and five screens. See [runner-mission.md](runner-mission.md).
