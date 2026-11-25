# Strandlings: tiny bodies, autonomous minds

**Genesis Edition 2026** extension for AWS re:Invent. Each physical badge becomes a collectible creature with its own identity, personality, memories, friendships and wardrobe. A Strands agent decides what the creature does. A deterministic Rust engine decides what is allowed to happen.

| Layer | What it is | Status |
|---|---|---|
| `crates/strandlings-core` | Shared contracts and the deterministic game engine (identity, serials, achievements, quests, idempotent rewards, wardrobe, passport, cards, scheduler) | Built, 51 tests |
| `crates/strandlings-agent` | 17 typed Strands tools and the brain, built on the **Strands Harness SDK for Rust** (`strands-harness`), with an offline fallback | Built, 16 tests, live-tested on Bedrock (Nova Lite) |
| `crates/strandlings-server` | HTTP API, SSE stream, presenter controls, audit log, scheduler, demo runner | Built, 11 HTTP tests |
| `web/` | Genesis Event Mode dashboard, 128×64 OLED badge simulator, owner app, public passport | Built, checked in a browser |
| `firmware/core` | Portable C compositor, scheduler, awakening timeline | Built, host tests match the Rust renderer byte for byte |
| `firmware/main` | ESP-IDF glue for the HackGDL badge | **Reference only. Not compiled, not flashed** |
| `crates/strandlings-lambda` | The same engine and API as 4 Lambdas (api, agent, tick, stream) with a DynamoDB `Store` (conditional transactions) | Built, 22 tests against an in-memory DynamoDB twin, compiled for arm64 |
| `infrastructure/` | **Serverless-only** CDK app (Lambda Rust/arm64, API Gateway HTTP API, DynamoDB, SQS, EventBridge Scheduler, AppSync Events, Amplify Hosting). A guard fails synth on anything else | Built, 29 tests, synthesizes. **Deploy approved, not yet run** (needs an AWS session) |

Hardware target: the [Electronic Cats HackGDL badge](https://electroniccats.com/store/badge-hackgdl/) (ESP32-S3, 128×64 monochrome SSD1306 OLED, 4 buttons, 3 NeoPixels, buzzer, BLE, Wi-Fi). See [docs/hardware.md](docs/hardware.md) for what is verified and what is not.

## Run it in two minutes

```bash
# 1. Tests (Rust, C, everything)
make test

# 2. The 15-step Genesis demo, headless, with deterministic rules (no AWS needed)
make demo

# 3. The same demo with live Strands inference on Amazon Bedrock (Nova)
AWS_PROFILE=<profile> AWS_REGION=us-east-2 make demo-live

# 4. Live dashboard + badge simulator
STRANDLINGS_PRESENTER_TOKEN=change-me make serve     # http://127.0.0.1:8787
```

Open `/dashboard.html` (Genesis Event Mode, press **F** for fullscreen, **P** for presenter controls, **A** for the architecture view), `/sim.html` (software badges) and `/owner.html` (wardrobe, passport, share card).

## How the pieces divide the work

```mermaid
flowchart LR
  Badge["Badge or simulator<br/>local sprites, local schedule"] -->|events| API["Device API"]
  API --> Engine["Game engine (Rust)<br/>validates, grants, persists"]
  Engine -->|commands| API --> Badge
  Engine <-->|17 typed tools| Agent["Strands Harness agent<br/>one per creature"]
  Agent --> Bedrock["Amazon Bedrock (Nova)"]
  Engine --> Dash["Dashboard, passport, cards"]
```

- **Strands chooses.** Activities, outfits, introductions, quest text, whether to join a quest.
- **The engine decides.** Ownership, serial uniqueness, rewards, achievements, quest completion. A model can only *request* a reward.
- **The badge animates.** Frames come from local layered sprites. The model is never called per frame.
- **Everything has a fallback.** No network, no credentials, no budget: rules take over and the dashboard labels the source (`strands`, `rules`, `offline`, `device`).

## Documentation

Start with [docs/genesis-edition.md](docs/genesis-edition.md), then [docs/architecture.md](docs/architecture.md). Full index in [docs/README.md](docs/README.md). The Kiro specs are in `.kiro/specs/` and the steering files in `.kiro/steering/`.

## What is real and what is pending

Verified by executing it: all unit, HTTP and firmware-core tests; the 15-step demo with rules and with live Bedrock inference; the browser dashboard and simulator. **Not verified:** anything on a physical badge, the ESP-IDF build, Wi-Fi/BLE/LoRa proximity, AWS IoT Core. See [docs/roadmap.md](docs/roadmap.md).

## License

Apache-2.0 for the original code in this repository. The upstream HackGDL badge firmware is AGPL-3.0 and its hardware CERN-OHL-1.2; this project does not copy that firmware (see NOTICE).
