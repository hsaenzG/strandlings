# Architecture

## Principles

1. **The model selects, rules enforce.** Strands decides which tool to call. The engine authorizes, validates and applies it. Rewards, achievements, serial numbers and quest completion exist only inside the engine.
2. **The body is local.** Sprites, animation timing, blinking, button handling and the ambient schedule run on the badge. Inference happens for meaningful decisions only, never per frame.
3. **Every path has a fallback.** Model failure, a missing credential, an exhausted budget or the presenter's kill switch route the same decision to deterministic rules, and the event says so.
4. **One set of contracts.** The Rust types generate the JSON Schemas in `contracts/`. The sprite file `assets/sprites.json` feeds the Rust renderer, the browser and the C firmware. Golden frames prove the three renderers agree.

## Components

```mermaid
flowchart TB
  subgraph Body["Body"]
    Badge["HackGDL badge (ESP32-S3)<br/>firmware/core: sprites, schedule, awakening<br/>REFERENCE ONLY, not flashed"]
    Sim["Browser simulator<br/>same contracts, same layers"]
  end
  subgraph Server["strandlings-server (Rust, axum)"]
    API["Device / owner / presenter API<br/>token auth, audit log, security headers"]
    Sched["Scheduler<br/>cloud cadence, local cadence, inference caps"]
    Pump["SSE pump + atomic snapshot"]
  end
  subgraph Core["strandlings-core (pure, no I/O)"]
    Engine["Game engine<br/>identity, serials, quests, ledger, wardrobe"]
    Content["content/*.json<br/>items, achievements, quests, personalities"]
    Render["render.rs<br/>layers, cards, QR"]
  end
  subgraph Agent["strandlings-agent"]
    Brain["StrandsBrain<br/>harness agent per creature"]
    Tools["17 typed tools"]
    Off["OfflineBrain<br/>deterministic fallback"]
  end
  Bedrock["Amazon Bedrock<br/>Nova Lite"]
  Dash["Dashboard / passport / owner app"]
  Badge <--> API
  Sim <--> API
  API --> Engine
  Sched --> Brain
  Brain --> Tools --> Engine
  Brain --> Bedrock
  Sched --> Off --> Engine
  Engine --> Content
  Engine --> Render
  Pump --> Dash
  Engine --> Pump
```

Crates depend one way: `server → agent → core`. `core` has no clock, no network and no randomness: callers pass `now`, and every "random" choice is a SHA-256 of stable inputs (starter item, quest symbols, tastes, offline activity pick).

## Decision loop (agent)

```mermaid
sequenceDiagram
  participant S as Scheduler
  participant E as Engine
  participant B as StrandsBrain
  participant M as Bedrock (Nova)
  participant T as GenesisTools
  S->>E: acquire_inference(agent)
  alt denied (cap, offline, kill switch)
    E-->>S: reason
    S->>E: OfflineBrain turn (rules)
  else granted
    S->>B: ambient_turn(agent)
    B->>M: prompt + compact context
    M-->>B: tool call start_ambient_activity
    B->>T: validate typed input
    T->>E: start_activity as Actor::Agent
    E-->>T: ok / denied
    T-->>M: result
    M-->>B: one short sentence
    B->>E: verify the activity really changed
    Note over B,E: if the model only narrated, rules perform the turn
  end
  E-->>S: events + queued device command
```

Per turn limits: each mutating tool once, read tools twice, six calls in total, a 25 s timeout, and one reserved inference from the per-device hourly cap.

## Device protocol

The logical channels follow `strandlings/v1/devices/{id}/{events|commands|status|acks}`. The local build serves them over HTTP; an AWS IoT Core transport is the documented target (`docs/deployment.md`).

```mermaid
sequenceDiagram
  participant D as Badge
  participant A as Device API
  participant E as Engine
  D->>A: POST /events {BUTTON_PRESSED, event_id}
  A->>A: duplicate event_id? ignore
  A->>E: interact(Device)
  E->>E: after_change: achievements, rewards
  E-->>A: command queued (EQUIP_ITEM, expiry 120 s)
  D->>A: GET /commands?after=seq
  A-->>D: validated commands + policy + server_time
  D->>D: execute locally, draw from layers
  D->>A: POST /ack {seq}
  A->>E: ack -> command_acked event (latency)
```

Commands carry `schema_version`, `command_id`, `correlation_id`, `device_id`, `seq`, `issued_at`, `expires_at` and 1 to 8 actions. The engine validates every action before queueing (known expression, item fits the slot, bounded durations, text ≤ 84 chars with no control characters). Unsupported or expired commands are skipped, never fatal.

## Multi-agent flow: The First Encounter

```mermaid
sequenceDiagram
  participant H as Humans
  participant A as Byte (agent)
  participant B as Null (agent)
  participant E as Engine
  H->>E: bring badges together (proximity)
  E->>E: discovered (both memories)
  A->>E: introduce_self(Null)
  B->>E: introduce_self(Byte)
  E->>E: friendship established
  A->>E: propose_collaborative_quest(first-encounter, story by Strands)
  par independent decisions
    A->>E: decide_quest_invitation
  and
    B->>E: decide_quest_invitation
  end
  E->>E: both accepted: Active, sequence derived from quest id
  loop 4 steps, alternating
    H->>E: press symbol on own badge
  end
  E->>E: complete once (ledger), rewards, memories, achievements
  E-->>A: Celebrate(start_at = T+1.5 s)
  E-->>B: Celebrate(start_at = T+1.5 s)
```

No recursive calls: tools never invoke the model, and a model turn only ever calls tools.

## Memory

```mermaid
flowchart LR
  Events["Engine events"] --> Mem["Strandling.event_memories<br/>cap 200, first memory pinned"]
  Mem -->|"get_event_memories (own only)"| Agent
  Mem -->|owner selects| Public["Public passport memories"]
  Agent -->|"remember_event_encounter (idempotent key)"| Mem
  Session["Harness session<br/>data/agents/&lt;id&gt;"] --- Agent
```

The engine is the single store of record for memories (deterministic, capped, consent-aware). Harness long-term memory is turned off on purpose: its background extraction would add inference outside the per-device budget (ADR 0003). Harness *sessions* stay on, so each creature keeps its conversation context between turns.

## Offline fallback

```mermaid
flowchart TD
  Need["Decision needed"] --> Switch{"Presenter kill switch<br/>or offline mode?"}
  Switch -->|yes| Rules
  Switch -->|no| Budget{"Inference budget left?"}
  Budget -->|no| Rules
  Budget -->|yes| Call["Strands turn (25 s timeout)"]
  Call --> OK{"Tool really called,<br/>state changed?"}
  OK -->|yes| Label["event source = strands"]
  OK -->|"timeout, error, narrated only"| Rules["OfflineBrain: predefined greetings,<br/>weighted activity, seeded decisions"]
  Rules --> Label2["event source = offline / rules"]
  Dev["Badge with no network"] --> Local["firmware local schedule<br/>source = device"]
```

## State machine of a creature on the badge

```mermaid
stateDiagram-v2
  [*] --> Unhatched
  Unhatched --> Awakening: MIDDLE + backend PLAY_AWAKENING (NVS flag clear)
  Awakening --> Ambient: sequence ends (21 s)
  Ambient --> Ambient: local activity every 15-45 s
  Ambient --> UserInteraction: button
  UserInteraction --> Ambient: 2 s
  Ambient --> Social: discovered nearby
  Social --> Quest: invitation accepted by both
  Quest --> Celebrating: engine completes quest
  Celebrating --> Ambient: 12 s
  Ambient --> Dim: idle 60 s
  Dim --> ScreenOff: idle 180 s
  ScreenOff --> Ambient: any button or command
  Ambient --> Offline: no network (keeps animating)
```

## Layered sprite composition

```mermaid
flowchart LR
  Back["back item<br/>(backpack)"] --> Body["body/species/frame"] --> Torso["torso (hoodie)"] --> Neck["neck (bow tie)"] --> Chest["chest (badge)"] --> Face["face/species/expression"] --> Eye["face item (sunglasses)"] --> Ears["ears (headphones)"] --> Head["head (crown, helmet, nightcap)"] --> Fx["effect (zzz, note, heart, sparkle)"]
```

Each layer is a 32×32 sprite with 1 bit of ink and 1 bit of mask. Species anchors move head and face items so accessories follow the silhouette, and the frame offset (0 or +1 row) is added to every layer so accessories follow the body motion. The same `compose` is implemented in `render.rs`, `web/lib/sprites.js` and `firmware/core/fw_core.c`, and four golden frames (including an all-items cat) are compared byte for byte in CI.

## AWS target: serverless only

The stage laptop runs one process (above). On AWS the same engine runs inside four short-lived Lambdas with state in DynamoDB, a minute tick from EventBridge Scheduler feeding an SQS queue that bounds model concurrency, DynamoDB Streams and AppSync Events for the live dashboard, and Amplify Hosting for the web app. No servers, containers or VPCs, enforced by a CDK Aspect and tests. Full diagram, data model and the remaining porting work: [deployment.md](deployment.md) and [ADR 0009](adr/0009-serverless-only-aws.md).

## Where each requirement lives

| Concern | Code | Test |
|---|---|---|
| Identity and serials | `engine.rs` `register_device`, `util.rs` | `serial_numbers_are_unique_and_validated`, `many_registrations_never_collide` |
| Awakening once | `engine.rs` `activate` | `awakening_happens_once_and_persists_first_memory` |
| Rewards through a ledger | `engine.rs` `grant_item`, `settle_rewards` | `rewards_are_idempotent_under_replay_and_agent_requests` |
| Human wins outfit control | `engine.rs` `equip` | `agent_cannot_override_a_human_outfit_choice` |
| Model cannot grant | `tools.rs` has no grant tool | `memory_and_message_text_cannot_become_instructions_or_leak_credentials` |
| Cost caps | `engine.rs` `acquire_inference` | `inference_budget_and_presenter_kill_switch` |
| Fallbacks | `brain.rs` | `a_model_that_only_narrates_an_action_falls_back_to_rules` |
| Public data only | `passport.rs` | `public_profile_needs_consent_hides_private_data_and_revocation_rotates_the_id` |
| Renderer parity | `render.rs`, `fw_core.c` | `golden_frames_for_the_firmware_compositor`, `make -C firmware test` |
