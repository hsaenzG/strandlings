# Beyond the Chat: Giving AI Agents a Physical Body

A 10-minute live demo. Closing line: **"We usually build interfaces to talk to AI agents. What if we built bodies for them instead?"**

Distinguish out loud, every time: *what the agent chose* versus *what the rules enforced*. The dashboard labels every event (`strands`, `rules`, `offline`, `device`) so you can point at it.

## 60-second pitch

Most agents live in a chat box. A Strandling is an agent with a body: a badge with a face, an outfit, friends and a memory. Strands, running on Amazon Bedrock through the Strands Harness SDK for Rust, decides what the creature does: how it greets the world, what it does when nobody is watching, whether it joins a quest. A deterministic Rust engine decides what is allowed: only the engine can grant a collectible. The model never draws a frame; the badge does that locally. Today I'll hatch two creatures, let them meet, and watch them unlock something together.

## Timeline

| Time | What you do | What you say | On screen |
|---|---|---|---|
| 0:00 | Dashboard fullscreen, empty | Hook: "this badge is an agent" | Counters at 0 |
| 0:30 | Step 1-2: register and awaken both | "Egg, wobble, crack, emerge. The greeting is written by Strands on Bedrock, in the creature's own voice. If the model is slow or off, a predefined greeting plays and the label says `offline`" | Two hatching animations, two greetings with source chips |
| 2:00 | Step 3-4: personalities and outfits | "Byte is curious, Null is shy. I dress them differently, and now they can't change it for ten minutes: humans win" | Cards with different outfits, lock |
| 3:00 | Step 5: ambient | "Nobody touches them. Strands picks `explore` or `sleep` and the badge animates it locally. There are 5-12 model calls per hour per badge, not per frame" | Activity chips, tool-invocation panel |
| 4:00 | Step 6-7: bring together, introductions | "Proximity is just discovery. They each decide to say hello" | Friendship edge appears |
| 5:00 | Step 8: The First Encounter | "A fixed template defines the rules. Strands writes the story. Both creatures decide on their own whether to join" | Quest card, reasons in their own words |
| 6:00 | Step 9: challenge | Two volunteers press buttons | Progress bar to 4/4 |
| 7:00 | Step 10-12: unlock, equip, celebration | "Only the engine can grant these. The agent can only ask" | Toasts, synchronized celebration, confetti |
| 8:30 | Step 14: card and QR | "Owner consents, previews, approves. Nothing is posted automatically" | Card PNG, QR |
| 9:15 | Step 15: architecture (A) | Walk the five boxes lighting up | Architecture overlay |
| 9:50 | Close | The closing line | |

## 30-second social video script

> (Close-up of a badge, an egg wobbles.) "This badge just hatched." (Cut: two creatures meet, hearts.) "Two AI agents. Two bodies. One shared quest." (Cut: celebration, same moment on both screens.) "Built with Strands Harness in Rust on Amazon Bedrock." (Card with the serial.) "GEN-0001. We usually build interfaces to talk to AI agents. What if we built bodies for them instead?"

## Speaker notes: the five facts to land

1. The model chooses tools. The engine owns the rules (show the missing "grant" tool).
2. Three levels of fallback: Strands → rules → the badge's own schedule.
3. The cost control is code: per-device and global caps, plus a kill switch you can use live.
4. Same contracts everywhere: Rust types → JSON Schemas → the browser and the C firmware draw identical pixels (golden frames).
5. Everything on stage is labelled simulation or live. Mock is never presented as inference.

## GitHub description

> Strandlings: autonomous AI agents with a physical body. A Strands Harness (Rust) agent per creature on an ESP32-S3 badge, a deterministic engine for identity, quests and idempotent rewards, a 1-bit layered sprite engine shared by Rust, JavaScript and C, and an event dashboard. Genesis Edition 2026.

## Commands

```bash
make demo-live          # rehearsal with live inference; read the step-15 report
make serve              # stage
```
Presenter drawer (P) → "Run the 15-step Genesis demo" runs the whole thing automatically at 2.5 s per step if you prefer a hands-off run.

## Backup plan

Offline mode (drawer) completes the same demo with rules, labelled `offline`. Simulator tab replaces a failing badge. A recorded run is the third fallback (`make demo` output plus `data/demo/*.png`).
