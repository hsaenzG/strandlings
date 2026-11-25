# Event achievements

Nine achievements, defined in `content/achievements.json` as deterministic conditions over persisted state. They are re-evaluated after every state change in a loop that settles achievements and rewards together until nothing changes, so an unlock can trigger a reward that triggers another unlock (Genesis Builder → Genesis Crown) in the same transaction.

| Achievement | Condition (`condition`) | Counter that drives it | Reward | Test |
|---|---|---|---|---|
| First Awakening | `awakened` | `awakened_at` set | none | `achievements_unlock_from_deterministic_conditions` |
| Hello, World! | `interactions>=1` | first button interaction after awakening | Agent Builder Backpack | same |
| First Friend | `friends>=1` | mutual introduction | Golden Bow Tie | same |
| Agent Fashionista | `equipped_distinct>=3` | distinct items ever equipped (`equipped_ever`, so swapping counts once each) | none | `fashionista_needs_three_distinct_accessories` |
| Better Together | `quests_completed>=1` | any completed collaborative quest | none | `genesis_quest_completes_grants_rewards_...` |
| Dance Party | `sync_dances>=1` | completion of a quest template flagged `sync_dance` (The First Encounter and Beat Match) | none | `beat_sync_requires_taps_within_tolerance` |
| Cloud Explorer | `quests_completed>=3` | three completed quests | none | `cloud_explorer_after_three_quests` |
| Social Butterfly | `met>=5` | five distinct creatures discovered | none | `social_butterfly_after_five_distinct_encounters` |
| Genesis Builder | `quest:first-encounter` | completed template counter | Genesis Crown | `genesis_quest_completes_...` |

## Properties

- **Persistent.** Stored in `achievements: [{id, unlocked_at}]` in the snapshot; restored across restarts.
- **Monotonic and idempotent.** An achievement unlocks once; re-evaluation never duplicates it or its memory (`ach:<id>` key).
- **Explainable.** `get_achievements` returns each condition so an agent can say what is missing.
- **Celebrated by the agent, not granted by it.** `celebrate_achievement` verifies the achievement is really held, shows a short line and a sound on the badge, once per achievement.
- **Extensible.** A condition is `key>=N`, `awakened` or `quest:<template>`; adding a new counter means one match arm in `condition_met`.

## Dance Party, precisely

The brief says "participate in a synchronized dance". Two mechanics qualify: the **Genesis celebration** (both badges get the same absolute `start_at`) after The First Encounter, and the **Beat Match** quest, where both humans must tap within 350 ms of each other four times in a row. A mistimed pair drops that beat for both so they can retry it.
