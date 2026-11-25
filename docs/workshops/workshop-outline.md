# Workshop outline: Give Your AI Agent a Physical Body with Strands Agents

**Status: outline only.** The full English and Spanish workshop texts and the articles from the master prompt are not written yet. This outline maps each module to code that already runs, so the full text can be produced from it.

Duration 60-90 min. Prerequisites: Rust toolchain, the `harness-sdk` checkout, optional AWS credentials with Bedrock access. Everything except live inference runs offline.

| # | Module | Objective | Hands-on | Code |
|---|---|---|---|---|
| 1 | Agentic AI and why a body | Model chooses, rules enforce | Run `make demo`, read the source labels | `docs/architecture.md` |
| 2 | Create an agent | One harness agent, locked down | `cargo run -p strandlings-agent --example live_probe` | `brain.rs::agent_for` |
| 3 | Personality and tools | Typed tools with `#[tool]` | Add a personality JSON; add a tool | `content/personalities.json`, `tools.rs` |
| 4 | Memory | Engine-owned memory, idempotent keys | Read `get_event_memories`, call `remember_event_encounter` twice | `engine.rs::add_memory` |
| 5 | Simulator | Layered sprites, local schedule | Open `/sim.html`, hatch a badge | `web/sim.js` |
| 6 | Physical hardware | Ink+mask sprites, golden frames | `make -C firmware test` (hardware part when approved) | `firmware/core` |
| 7 | Multi-agent | Introductions, independent decisions | Trigger The First Encounter | `flow.rs::start_quest` |
| 8 | Observability | Tool and hardware panels, audit | Open the dashboard architecture view | `dashboard.js` |
| 9 | Customization | New item, new achievement | Follow `event-collectibles.md#adding-an-item` | `content/` |
| 10 | Cleanup | Nothing provisioned | Stop the server, delete `data/` | |

Challenges: write a tool that lets a creature wave at a *specific* friend; make Kernel decline the First Encounter more often and watch the quest end; add a fifth species.

Spanish version: same modules; translate `docs/` content as needed (the strings in `content/personalities.json` already include `es`).
