# Genesis Edition 2026

The re:Invent event experience: every badge hatches into a unique digital collectible with an identity, a personality, memories, friends and a wardrobe, and two creatures can complete a shared quest, *The First Encounter*.

## Creature identity

```json
{
  "agent_id": "byte-001",
  "name": "Byte",
  "edition": "genesis-2026",
  "serial_number": "GEN-0001",
  "event": "AWS re:Invent 2026",
  "species": "frog",
  "personality": "curious",
  "created_at": 1795000000000,
  "awakened_at": null,
  "achievements": [],
  "event_memories": [],
  "inventory": [],
  "equipped": {},
  "friends": [],
  "friendship_timeline": []
}
```

(`created_at` is set when the presenter registers the badge, `awakened_at` at first activation. The real schema is `contracts/events/strandling.schema.json`; token hashes are persisted for authentication but stripped from every API view.)

| Field | Rule | Enforced by |
|---|---|---|
| `agent_id` | 3-24 chars of `[a-z0-9-]`, unique | `register_device` |
| `serial_number` | `GEN-0001` to `GEN-9999`, **unique**, either assigned (lowest free number) or supplied and validated | `register_device`, tests `serial_numbers_are_unique_and_validated`, `many_registrations_never_collide` (200 devices) |
| `name` | 1-16 chars of `A-Z a-z 0-9 space _ -` (fits the badge font and the card) | `valid_name` |
| `species` | `frog`, `cat`, `ghost`, `fox` (default from the personality, overridable) | `Species` enum |
| `personality` | A key into the personality registry: `curious` (Byte), `sarcastic` (Kernel), `shy` (Null), `energetic` (Nova). More profiles load from `data/personalities/*.json` without code changes | `Content::extend_personalities` |
| `created_at` | Set once at registration | engine |
| `edition`, `event` | Constants | engine |

Uniqueness is *deterministic backend validation*: the engine keeps a serial → agent map and rejects any registration that would break the bijection. Nothing on the device or in the model can mint a serial.

## What a presenter does

1. Register a device (`POST /api/admin/devices`). The serial is assigned; the device and owner tokens are shown **once**.
2. Awaken it (or let the human press MIDDLE on the badge). First time only.
3. Optionally grant approved collectibles, simulate proximity, trigger a quest, flip the autonomy switches, reset a demo device.

Every presenter action is authenticated (bearer token, constant-time compare, 10 failures per minute lockout), authorized (the engine requires a presenter actor) and written to the audit log, including denied attempts.

## The pieces

| Topic | Document |
|---|---|
| Hatching animation and greeting | [awakening-sequence.md](awakening-sequence.md) |
| The eight cosmetics, slots, sources, trading | [event-collectibles.md](event-collectibles.md) |
| Nine achievements and their conditions | [event-achievements.md](event-achievements.md) |
| Passport, QR, consent | [event-passport.md](event-passport.md) |
| Share cards | [social-sharing.md](social-sharing.md) |
| Quests, rewards, wardrobe rules | [game-mechanics.md](game-mechanics.md) |
| Ambient life, schedules, power | [autonomy.md](autonomy.md) |
| 17 Strands tools | [agent-tools.md](agent-tools.md) |
| Stage script | [presentation/genesis-demo.md](presentation/genesis-demo.md) |
| Influencer session | [presentation/influencer-experience.md](presentation/influencer-experience.md) |

## Priorities

| Priority | Item | State |
|---|---|---|
| P0 | Identity, awakening, 8 accessories (5 required), persistent outfits, ambient activities, two-agent quest, exclusive collectible, synchronized celebration, event dashboard, offline fallback | Built and tested in simulation and with live Bedrock. **Not run on a physical badge** |
| P1 | Passport, QR profile, share cards, all nine achievements, fashion preferences, friendship timeline | Built and tested |
| P2 | Seasonal collections, cross-event passports, community accessories, more species, global network, collectible packs | Not started. The content files and the personality registry are the extension points |

## Assumptions and limits

- Software badges are labelled as such everywhere. A mock result is never presented as live inference: each event carries `source` = `strands`, `rules`, `offline`, `device` or `presenter`.
- The event name "AWS re:Invent 2026" appears as plain text. No logos or third-party artwork are used; all pixel art is original (`tools/gen-sprites.mjs`).
- Dependencies on developer-preview software: the Strands Rust SDK and `strands-harness` are 0.x and "may change in any 0.x release". They are consumed here from a local checkout (`../harness-sdk-rust`) by path.
