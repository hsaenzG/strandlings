# Awakening sequence

The first time a Strandling is activated its badge plays a 21-second hatching animation. It never plays again unless an authorized presenter resets the demo device.

## Timeline

| Time | Stage | On the 128×64 OLED | LED |
|---|---|---|---|
| 0.0-2.0 s | Egg | Speckled egg, slow wobble | gold |
| 2.0-4.2 s | Movement | Fast wobble, jitter ±1 px | gold |
| 4.2-7.2 s | Cracking | Three crack stages, jitter ±2 px, `CRACK...` | gold |
| 7.2-9.0 s | Emergence | White flash, shell stays on the floor, creature rises 28 px | gold |
| 9.0-11.0 s | First expression | Personality expression + sparkle (Byte `curious`, Kernel `wink`, Null `thinking`, Nova `excited`) | gold |
| 11.0-15.0 s | Greeting | Creature on the left, typewriter text on the right | gold |
| 15.0-17.5 s | Serial number | `GEN-0001` at 2× scale, `GENESIS 2026`, `RE:INVENT` | gold |
| 17.5-21.0 s | Accessory reveal | The starter accessory appears with a sparkle, `NEW <item name>` | gold |

The timeline lives in three places that must agree: `firmware/core/fw_core.c` (`fw_awakening_stage`, tested), `web/lib/anim.js` (simulator and dashboard) and this table.

## The greeting

1. The server sees `needs_awakening` is true and asks the brain for a greeting.
2. **Strands path:** the creature's harness agent is asked, with no tools, for one greeting of at most 80 characters in the event language, wrapped in `<greeting>` tags. The text is cleaned (thinking blocks, quotes, control characters) and capped at 84 characters.
3. **Fallback path:** if the model times out, errors, is over budget, is disabled by the presenter, or returns nothing usable, the predefined greeting from the personality profile is used (`en`, `ja`, `es`).
4. The engine stores the greeting, the source (`strands` or `offline`) and the serial in the first memory.

Measured against Amazon Nova Lite on Bedrock: *"Hello world! I'm Byte, ready for adventure!"* (Byte) and *"Hello, I'm Null. Nice to meet you."* (Null), both labelled `strands (live inference)`. In Japanese: *こんにちは、世界！私はバイト、冒険の準備ができています！*

## What the engine does at activation (one atomic call)

- sets `awakened_at`;
- picks the starter accessory from `{Cloud Developer Hoodie, Las Vegas Sunglasses, Neon Headphones}` with SHA-256 of the serial (deterministic) and grants it through the ledger key `<agent>:starter`;
- equips it;
- writes the **first memory** (`kind: awakening`, never evicted from the 200-memory cap);
- evaluates achievements (`First Awakening`);
- queues one `PLAY_AWAKENING` command (greeting, serial, starter item, species, first expression).

## Not repeating

| Layer | Guard |
|---|---|
| Engine | `activate` on an awakened creature returns `first_time: false` and changes nothing (test `awakening_happens_once_and_persists_first_memory`: exactly one `PLAY_AWAKENING` ever queued) |
| Firmware | `fw_should_play_awakening(nvs_flag, backend_requests)`: plays only when the NVS flag is clear and the backend asks (test `test_awakening`) |
| Demo reset | `reset_device` needs a presenter, demo mode on, and is audited; it clears the creature and rotates its public id, keeps the identity and serial |

## Offline

No credentials, no network, or the presenter's offline switch: the predefined greeting plays, labelled `offline`. The animation itself needs no network at all, it is local sprites.
