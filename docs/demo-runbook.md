# Demo runbook

Two equivalent scenarios run the same 15 steps through the same API: **simulator** (software badges, works anywhere) and **physical** (two HackGDL badges, **not yet validated on hardware**).

## T-60 min checklist

- [ ] `make test` is green (Rust and C).
- [ ] `aws sts get-caller-identity` works with the profile you will use; Nova access is enabled in the region. (Sessions expire. Re-login now.)
- [ ] `STRANDLINGS_PRESENTER_TOKEN` set and stored somewhere you can read on stage.
- [ ] `STRANDLINGS_BASE_URL` set to the hostname the audience's phones can reach (for the QR).
- [ ] `make demo` passes (rules) and `make demo-live` passes (Strands). Read the step-15 JSON: it shows tool calls and decision sources.
- [ ] Dashboard open on the stage screen, fullscreen (F). Presenter drawer works (P).
- [ ] Phone hotspot ready as a Wi-Fi fallback.
- [ ] Browser tab `/sim.html` open with two software badges as the backup.
- [ ] Physical only: both badges charged or on USB, provisioned (Wi-Fi, URL, tokens), outfits cleared, `docs/hardware.md` physical tests done.

## Reset between runs

Presenter drawer → select creature → **Reset A** (audited, needs demo mode). Or run **Run the 15-step Genesis demo**, which resets and re-registers `byte-001` and `null-001` itself. Reset removes memories, friends and items, keeps serial and identity, rotates the public id.

## The 15 steps

| # | Step | Simulator | Physical (when validated) | Expected result | Source label |
|---|---|---|---|---|---|
| 1 | Activate two badges | Drawer → register two (or run the demo) | Presenter registers both; badges show `PRESS MIDDLE` and an egg | Two unique serials (`GEN-0001`, `GEN-0002`) | rules |
| 2 | Awakening animations | Press MIDDLE on each sim badge, or "Awaken A" | Press MIDDLE on each badge | 21 s hatching on both | rules |
| 3 | Personalities | Greetings appear in the feed | Same | Byte: curious. Null: shy | `strands` (live) or `offline` |
| 4 | Different accessories | LEFT/RIGHT cycle owned items | Same buttons | Each wears something different; outfit locked from the agent for 10 min | device |
| 5 | Autonomous ambient | Wait; or drawer → "Ask A for an activity" | Put the badges down | Walk, sleep with nightcap, dance with headphones... | `strands` or `device` |
| 6 | Bring together | Sim page "Bump first two badges" or drawer "Simulate proximity" | Bring badges close (proximity is presenter-confirmed until BLE is validated) | `discovered` in the feed | device |
| 7 | Introductions | Automatic after proximity | Same | Both introduce themselves, friendship appears on the graph | `strands` or `offline` |
| 8 | The First Encounter | Drawer → "First Encounter A+B" | Same | Quest card with Strands-written title; two independent decisions with reasons | `strands` / `offline` |
| 9 | Challenge | Humans press the shown symbols on their sim badges (or autoplay) | Humans press the shown buttons | 4 steps alternate; wrong symbol restarts | rules |
| 10 | Unlock Genesis items | Automatic | Same | Commemorative Badge, Space Explorer Helmet, Genesis Crown; achievements toast | rules |
| 11 | Equip them | LEFT/RIGHT or owner app | Same | New outfits on the dashboard cards | human |
| 12 | Synchronized celebration | Automatic, 1.5 s after completion | Same | Both badges dance at the same instant, dashboard overlay + confetti | rules |
| 13 | Friendship on the dashboard | Look at the graph and counters | Same | 2 activated, 1 friendship, 1 quest | rules |
| 14 | Share card | `/owner.html` → consent → preview → approve → download | Same | 1080×1080 and 1080×1920 PNG; QR to the public passport | rules |
| 15 | Reveal the architecture | Press **A** on the dashboard | Same | The five boxes light as events flow; point at the tool-invocation panel | |

## If something fails

| Symptom | Action |
|---|---|
| Greeting says `offline` during a live run | The model timed out or the budget is spent. Say so: that *is* the fallback working. Continue |
| `inference_denied` in the feed | Cap reached. Drawer → Autonomy → raise the cap, or switch to rules |
| Quest declined by a creature | Real behavior: a quest ends if either creature declines. Re-run "First Encounter" (the pairings used on stage are pinned by a test to accept) |
| Badge frozen | Simulator tab; the dashboard does not care which one it is |
| Dashboard says disconnected | Reload; state is restored from the server |
| Server restarted | State restored from `data/world.json` |

## After the demo

Presenter drawer → Audit log → refresh, to show every action taken. Stop the server. `data/` holds the cards and the audit trail; delete it to clear.

## Honest claims

Say "simulated" for software badges. Say "live inference" only when the event source is `strands`. Never describe a result as measured on hardware until the physical tests in `docs/hardware.md` are done.
