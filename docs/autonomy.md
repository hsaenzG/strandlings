# Autonomous behavior, scheduling and power

Creatures stay alive when nobody touches them. **Strands picks a meaningful high-level activity; the firmware animates it.** No model call happens per frame, and none happens at all when the budget is spent, the presenter disabled the cloud, or the network is gone.

## Activities

`content/activities.json`. Each has an expression, an optional effect, a duration range, whether it can be interrupted, whether the model may select it, an item hint and a motion style.

| Activity | Motion | Notes |
|---|---|---|
| `idle` | breathing | engine/firmware only |
| `walk` | walks across, flips at the edges | |
| `sleep` | still, `zzz`, **nightcap** replaces the head item | |
| `dance` | bounce, music note | hint: Neon Headphones. Blocked in quiet mode |
| `explore` | walks, curious face | hint: Agent Builder Backpack |
| `try_on_accessory` | bounce, wink, sparkle | needs two owned items |
| `admire_collectible` | still, sparkle | needs a Genesis item |
| `wave_at_nearby` | bounce, wave | needs someone nearby |
| `remember_encounter` | thinking | needs an encounter memory |
| `wait_for_friend` | curious, `!` | needs a friend |
| `celebrate` | bounce, hearts | engine only, **cannot be interrupted** |

The hints are *preferences shown when the item is worn*; they are never requirements. Items equipped follow the creature through every activity because layers are composed live.

## Who decides, and when

```mermaid
flowchart TD
  Tick["Server scheduler (1 s tick)"] --> Cloud{"cloud decision due?<br/>every 240 s ± 20 %"}
  Cloud -->|yes| Plan{"plan_source:<br/>enabled, not offline,<br/>cloud allowed?"}
  Plan -->|Cloud| Bud{"acquire_inference:<br/>device/h and global/min caps"}
  Bud -->|ok| Strands["Strands turn: start_ambient_activity"]
  Bud -->|denied| Rules
  Plan -->|Local| Rules["deterministic weighted pick<br/>(personality weights, honest eligibility)"]
  Tick --> Local{"local change due?<br/>15-45 s ± 20 %"}
  Local --> FW["badge or software badge picks locally<br/>source = device"]
```

- **Cloud cadence** 3-5 minutes (240 s default), jittered, plus immediate turns for meaningful events (awakening, introductions, quest decisions).
- **Local cadence** 15-45 s with ±20 % jitter, scaled by the presenter's frequency setting (low ×2, high ÷2). A real badge runs this itself (`fw_local_delay_s`, `fw_pick_weighted`); the server only runs it for software badges that are flagged `virtual`.
- A directive from Strands or the presenter blocks the local scheduler until it ends. A quest, a celebration or a message takes priority over ambient activity.
- **Quiet mode** stops autonomous changes and blocks `dance`.

## Presenter controls (all audited)

`enabled`, `cloud_enabled`, `offline_mode`, `quiet_mode`, `frequency`, `local_activity_min_s`, `local_activity_max_s`, `cloud_decision_interval_s`, `max_inferences_per_device_per_hour`, `max_inferences_global_per_minute`, `outfit_lock_s`. Values are clamped, pushed to every badge as a `SET_POLICY` command, and `/api/device/{id}/commands` returns the policy with every poll.

## Offline behavior

| Situation | Behavior |
|---|---|
| Server up, cloud disabled/offline mode/over budget/timeout | Rules choose; event `source = rules` or `offline` |
| Badge cannot reach the server | The badge keeps animating from cached sprites, outfit and policy, and its local schedule keeps changing activities. It reconciles when the connection returns |
| Model reply without the tool call | Treated as a failure; rules perform the turn |

## Power saving (simulated in the simulator, designed for the badge)

| Idle time | State | Frame rate |
|---|---|---|
| < 60 s | Active | 10 fps |
| 60-180 s | Dim (the simulator lowers opacity; on the OLED lower contrast) | 3 fps |
| > 180 s | Screen off, one blinking pixel | 1 fps |
| Battery ≤ 20 % | thresholds halve | |

Any button, command, message or celebration wakes the screen. `fw_power_state` implements it and is tested. The battery percentage input is **UNKNOWN on this hardware** (no fuel gauge found), so the battery rule is inactive until a measurement path exists. These frame rates are design targets, not benchmarks.
