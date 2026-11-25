# Local development

## Prerequisites

| Tool | Used for | Version used |
|---|---|---|
| Rust | engine, agent, server | 1.99 (the Strands workspace pins 1.100 in its own checkout; this repo needs ≥ 1.96) |
| `harness-sdk` checkout at `../harness-sdk-rust` | `strands` and `strands-harness` path dependencies | local checkout, 0.x developer preview |
| Node | sprite and firmware asset generators | 26 |
| `cc` | firmware core host tests | Apple clang |
| AWS credentials with Bedrock access | live inference only | optional |

If your Strands checkout lives elsewhere, edit the two `path = ...` lines in the root `Cargo.toml`.

## Commands

```bash
make test           # cargo test --workspace and the C firmware tests
make demo           # 15-step demo, rules only, prints a JSON report, exits non-zero on a failed check
make demo-live      # same with STRANDLINGS_BRAIN=strands (needs AWS creds)
make serve          # dashboard + API on 127.0.0.1:8787
make assets         # regenerate sprites, font and firmware tables
make probe          # one live Bedrock call through the harness
```

## Layout

```
content/            game data: items, achievements, quests, activities, personalities (JSON)
assets/             sprites.json (generated), font5x7.json
contracts/          JSON Schemas generated from the Rust types (do not hand-edit)
crates/             core (engine), agent (tools + brain), server (API + demo)
web/                dashboard, simulator, owner app, passport (no build step, no framework)
firmware/core       portable C, host-tested; firmware/main ESP-IDF glue (not built)
tools/              sprite and firmware asset generators
docs/, .kiro/       documentation, steering, specs
```

## Adding things

| Add | Edit |
|---|---|
| A personality | Drop a `*.json` profile in `data/personalities/`; no code change. It registers via `personality: "<trait>"` |
| An item | See [event-collectibles.md](event-collectibles.md#adding-an-item) |
| An achievement | `content/achievements.json` (+ a counter in `condition_met` if it is a new kind) |
| A quest template | `content/quests.json` (existing mechanics) |
| An activity | `content/activities.json`, weights in the personalities, a motion in `web/lib/anim.js` |
| A tool | A `#[tool]` method in `tools.rs`, with a test in `tests/agent.rs` and a row in `agent-tools.md` |

## Browser checks

`/dashboard.html` (F fullscreen, P presenter drawer, A architecture), `/sim.html` (add badges with the presenter token; MIDDLE hatches), `/owner.html`. The simulator is a **software badge**: same HTTP contract, same layers, same local scheduler as the firmware, but it proves nothing about the physical device.

## Test inventory

| Suite | Count | Run |
|---|---|---|
| Engine and content | 38 | `cargo test -p strandlings-core --test engine` |
| Render, scheduler, content, schemas | 13 | `--test render_sched` |
| Agent tools and brain (scripted `MockModel`) | 16 | `cargo test -p strandlings-agent` |
| HTTP API (router-level) | 11 | `cargo test -p strandlings-server` |
| Firmware core (C, ASan + UBSan) | 6 groups, 4 golden frames | `make -C firmware test` |
| Serverless runtime (4 Lambdas + store, in-memory DynamoDB twin) | 22 | `cargo test -p strandlings-lambda` |
| Serverless infrastructure (CDK, no AWS calls) | 29 | `make infra-test` |
| End to end over HTTP (local server or AWS) | 39 checks | `python3 tools/remote-demo.py --api <url> --token <t>` |
| Live | the demo and `live_probe` | need AWS credentials; **not part of CI** |
