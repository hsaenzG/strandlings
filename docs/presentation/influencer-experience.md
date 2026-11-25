# Influencer experience (Japanese creator session)

A hands-on 15-20 minute session for a group of Japanese technology creators. The goal: every creator leaves with a creature they hatched, a card they approved and a story they can tell, without handing over any personal data.

## Principles

- **Fictional by default.** Creatures have names like Byte or Nova. No real name, handle, photo or email is collected or stored.
- **Consent for everything public.** Nothing is public until the creator turns on the passport; the card is previewed and approved by them; nothing is posted for them.
- **Honest labeling.** The dashboard shows whether a decision came from Strands or from rules. Tell them.

## Language

Set `STRANDLINGS_LOCALE=ja` before the session. Then greetings, the quest story and compliments are generated or fall back in Japanese:

| Creature | Predefined (offline) Japanese greeting |
|---|---|
| Byte (curious frog) | やあ！ぼくはByte。ここはどこ？探検しよう！ |
| Kernel (sarcastic cat) | ふーん、起きたよ。ぼくはKernel。まあ、よろしく。 |
| Null (shy ghost) | …こ、こんにちは？ぼくはNull。そばにいてもいい？ |
| Nova (energetic fox) | ぼくはNova！起きたよ、準備オッケー、なにかやろう！ |

With live inference the same prompt produces, for example, *こんにちは、世界！私はバイト、冒険の準備ができています！* (a real Nova Lite output).

**Please have a native speaker review the Japanese strings in `content/personalities.json` before the session.** They were written without a native review.

### What cannot be Japanese yet

| Surface | Japanese? | Why |
|---|---|---|
| Dashboard, passport page, owner app (browser) | Yes: Unicode works | browser fonts |
| The badge OLED | **No** | The firmware font is 5×7 ASCII. Adding an 8×8 kana bitmap font (about 8 KB) is the straightforward fix; kanji needs a larger font. The badge shows English or romaji |
| Creature names | ASCII only | They are rendered on the badge and the card with the pixel font |
| Share card text | ASCII only | Same font. The card is still fully understandable: art, name, serial |

Suggested workaround for the session: creators choose an ASCII creature name (romaji is fine), and the big dashboard shows the Japanese greeting and quest story.

## Flow (one creator per badge, pairs for the quest)

| Min | Step | Creator action | What happens |
|---|---|---|---|
| 0-2 | Hand over | Receive a pre-registered badge (serial on a sticker) | Egg on the OLED |
| 2-4 | Hatch | Press MIDDLE | 21 s hatching; greeting in Japanese on the big screen, English on the badge |
| 4-6 | Dress | LEFT / RIGHT to try the starter accessory; presenter hands out a Genesis item | Outfit appears on the dashboard |
| 6-8 | Watch | Put the badge down | It walks, naps with a nightcap, dances with headphones; the dashboard names the activity and its source |
| 8-10 | Meet | Stand next to another creator | Discovery, mutual introduction, friendship edge on the graph |
| 10-14 | The First Encounter | Both read their half of the 4-step relay and press the buttons in turn | Unlock, celebration at the same instant on both badges |
| 14-17 | Share | Open the owner app: consent → preview → approve → download | 1080×1080 and 1080×1920 PNG, QR to the public passport |
| 17-20 | Under the hood | Presenter shows the architecture view | Tool calls, decisions by Strands vs rules, caps |

## Setup for a group

- Pre-register one badge per creator with sequential serials, hand over the **owner token** as a QR or card (the token controls consent and the wardrobe; the device token stays in the badge).
- Keep `cloud_decision_interval_s` at 240 and `max_inferences_per_device_per_hour` at 12 so twenty creatures cost cents (see `docs/cost-estimation.md`; trim the system prompt first for large groups).
- Keep the presenter drawer closed on the stage screen; use quiet mode if you want silence while you talk.
- Rehearse with offline mode on to confirm the experience does not depend on the venue network.

## Content ideas for the creators (their choice, their account)

The card is built to be posted by a human: square for feeds, vertical for stories. Suggest a caption like "My Strandling GEN-0007 hatched at re:Invent 2026. The agent chose its own outfit; the game decided what it earned." The tool never posts for them and never reads their accounts.

## Safety notes

- Do not put real names in creature names.
- Revoking consent in the owner app invalidates the QR immediately.
- Do not show the presenter token or any owner token on the stage screen.
