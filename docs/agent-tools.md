# Agent tool reference

Seventeen typed Strands tools in `crates/strandlings-agent/src/tools.rs`, written with the `#[tool]`/`#[tools]` macros of the Strands Rust SDK. The macros turn each method signature and doc comment into the JSON Schema the model sees, and validate the input *before* the method runs (unknown keys are ignored, a missing or mistyped field becomes an error result).

## Rules that apply to every tool

| Rule | How |
|---|---|
| **Bound identity.** A tool set belongs to one creature. Every call acts as `Actor::Agent(<that id>)`. No tool has an "acting as" parameter | `GenesisTools::actor()`; test `tools_always_act_as_their_own_creature` |
| **Request, not grant.** There is no tool that grants, gives or transfers an item | test `memory_and_message_text_cannot_become_instructions_...` |
| **Authorization in the engine, not the prompt.** The engine re-checks ownership, friendship, slot, lock, state and caps on every call | `engine.rs` |
| **Validation.** Typed schema first, then engine validation; text is sanitized (control characters stripped, whitespace collapsed, length-capped) | `util::sanitize_text` |
| **Budget per turn.** Mutating tools once per turn, read tools twice, six calls in total; beyond that the tool answers "stop calling tools and answer". This stopped a real loop where Nova Lite called `start_ambient_activity` 45 times | `over_budget` |
| **Structured logging.** `tracing` event `strandlings::tool` with `tool`, `agent`, `ok`, `latency_ms`; plus a `tool_invoked` event in the engine for the dashboard | `GenesisTools::call` |
| **No private results in public feeds.** Results of `get_event_memories`, `get_friendship_history` and `remember_event_encounter` are replaced by "result not shown" in the event feed | `call` |
| **Untrusted text.** Other creatures' messages and memory text are returned as data. The system prompt says so; and nothing in the toolset could act on an injected instruction anyway | tests |

## The ten event tools

| Tool | Inputs | Returns | Engine call |
|---|---|---|---|
| `get_event_profile` | none | name, serial, species, personality, outfit, lock state, favorite, friends, nearby creatures, current activity, stats | read |
| `get_genesis_collection` | none | all items with `owned`, `equipped`, unlock source, tradeable, this creature's affinity | read |
| `get_achievements` | none | each achievement with description, `unlocked`, `unlocked_at` | read |
| `get_event_memories` | `limit?` (1-20), `with?` | own memories, newest first | read |
| `suggest_event_outfit` | `occasion?` (`stage`, `adventure`, `party`, `formal`), `apply?` | the suggested outfit; with `apply` it equips through the normal wardrobe rules (denied while a human has locked the outfit) | `suggest_outfit`, `apply_outfit` |
| `propose_collaborative_quest` | `partner_id`, `template_id`, `title`, `description`, `celebration` | quest id, state, expiry | `propose_quest` (friends only; one active quest each; `first-encounter` once per pair) |
| `celebrate_achievement` | `achievement_id`, `message` | whether it was newly celebrated | `celebrate_achievement` (must be held; once) |
| `remember_event_encounter` | `other_id`, `text`, `key` | whether it was saved | `remember_encounter` (must have met; idempotent by key) |
| `request_collectible_reward` | `reward_id` | `granted` / `already_granted` / `denied` + reason | `request_reward` (idempotent ledger) |
| `get_friendship_history` | none | friends, met, timeline | read |

## Seven supporting tools

| Tool | Purpose |
|---|---|
| `decide_quest_invitation` | Accept or decline a quest for yourself, with a reason. The two creatures decide independently; one decline ends the quest |
| `introduce_self` | Introduce yourself to a creature you discovered. Mutual introductions create a friendship |
| `compliment_outfit` | Compliment an item another creature is wearing. Once per item. Shown on the other badge |
| `recommend_matching_outfit` | Items a friend owns that fit your current outfit theme |
| `propose_item_exchange` | Propose a swap. Waits for both humans. Bound items refused |
| `start_ambient_activity` | Choose the next high-level activity (`walk`, `sleep`, `dance`, `explore`, `try_on_accessory`, `admire_collectible`, `wave_at_nearby`, `remember_encounter`, `wait_for_friend`). `idle` and `celebrate` are engine-only |
| `get_available_activities` | Activities that are honest for the current state (no waving with nobody near, no admiring a collectible it does not own) |

These cover the master prompt's overlapping `choose_ambient_activity`/`start_activity`/`schedule_next_activity` (merged into one call, because the schedule is the engine's job) and the social and cosmetics tools. Hardware tools such as `show_expression` are not exposed to the model: expressions and messages are a *consequence* of engine events, validated in `contract::validate_command`, so a model cannot drive the display or LEDs directly (ADR 0004).

## Errors the model sees

`denied: outfit is locked by a human override`, `invalid: unknown activity moonwalk`, `unauthorized: ...`, `conflict: ...`, `not_found: ...`. The leading word is `GameError::code()`.

## Testing

`crates/strandlings-agent/tests/agent.rs` (16 tests): registration and schemas, input validation before engine access, request-not-grant, identity binding, observable logging, injection resistance, a scripted `MockModel` choosing an activity through a tool call, narration-only fallback, engine-only activity denial, inference caps and the kill switch, model errors, tag-based greeting, quest flavor parsing and capping, independent and differing quest decisions, introductions with fallback, and a full offline session. `cargo run -p strandlings-agent --example live_probe` calls real Bedrock.
