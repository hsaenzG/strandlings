# Event collectibles

Eight original pixel-art cosmetics, all 32×32, 1-bit with a mask, drawn by `tools/gen-sprites.mjs`. No third-party logos or artwork. Items are defined in `content/items.json`.

| Item | Slot | Rarity | How it unlocks | Tradeable |
|---|---|---|---|---|
| Genesis Crown | head | legendary | Achievement **Genesis Builder** (or presenter grant) | No (bound) |
| Space Explorer Helmet | head | epic | Quest **The First Encounter** | No (bound) |
| Cloud Developer Hoodie | torso | common | Starter pool | Yes |
| Las Vegas Sunglasses | face | rare | Starter pool | Yes |
| Neon Headphones | ears | rare | Starter pool | Yes |
| Agent Builder Backpack | back | uncommon | Achievement **Hello, World!** | Yes |
| Golden Bow Tie | neck | rare | Achievement **First Friend** | Yes |
| Genesis Commemorative Badge | chest | legendary | Quest **The First Encounter** | No (bound) |

Also drawn but not collectible: the sleeping **nightcap** (a temporary head prop shown during `sleep`).

## Display compatibility

- 32×32, pixel values `.` transparent, `0` opaque-off, `1` lit. This is what a monochrome SSD1306 can show; the test `every_catalog_item_and_species_has_hardware_compatible_sprites` checks every item.
- Seven slots; one item per slot. The two head items replace each other.
- Anchors per species move head and face items so a crown sits correctly on a frog, a cat or a fox.
- Color is applied only by the dashboard, simulator, passport and card (each item has a `tint`). The badge shows pure white on black.
- Flash cost: 256 bytes per sprite, 75 sprites in total.

## Unlock rules

Granting always goes through one function (`grant_item`) and an **idempotency ledger**. A key such as `byte-001:reward:quest:first-encounter:genesis-commemorative-badge` is written once; a replay, a retry, a double submission or an agent re-request grants nothing new. Items are also unique per creature.

| Source | Mechanism | Who can trigger it |
|---|---|---|
| Starter | At activation, seeded by the serial | Engine |
| Achievement reward | After each state change, `after_change` settles every reward whose achievement is unlocked | Engine |
| Quest reward | At quest completion | Engine |
| Presenter grant | `POST /api/admin/devices/{id}/grant`, items marked `presenter_grantable`, audited | Presenter |
| Exchange | Both owners approve | Humans |

**An agent cannot grant anything.** It has `request_collectible_reward`, which re-derives eligibility from persisted state and answers `granted`, `already_granted` or `denied`. There is no grant tool at all (tested).

## Wardrobe and human control

- A human equip (owner app or badge button) locks the outfit against the agent for 10 minutes (configurable `outfit_lock_s`). The agent's `equip` and `suggest_event_outfit apply=true` are denied while it lasts. Humans can release the lock (`clear_outfit_lock`).
- Item transfers are exchanges: an agent may *propose* one, nothing moves until **both** owners approve (agents and presenters cannot). Bound items cannot be proposed. Ownership is re-checked at approval time and the swap is atomic and recorded in the ledger.

## Fashion preferences

Each creature has deterministic tastes: personality tag weights (Byte likes `adventure`, Kernel `dark`, Null `subtle`, Nova `creative`) plus a stable per-creature jitter derived from the serial. From them come the favorite collectible, the outfit for an occasion (`stage`, `adventure`, `party`, `formal`), compliments, and matching recommendations for friends (items a friend owns that share the recommender's current theme). Strands can choose to act on these; the numbers themselves are rules, so tests and replays are stable.

## Adding an item

1. Add a drawing function to `tools/gen-sprites.mjs` and an entry in `content/items.json`.
2. `make assets` (regenerates `assets/sprites.json` and the firmware tables).
3. Add the item to `ITEM_SLOTS` in `firmware/core/fw_core.c`.
4. `make test`. The content validator rejects dangling references at startup, so a typo fails before a demo.
