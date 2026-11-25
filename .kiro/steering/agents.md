# Agents

- One harness agent per creature, built lazily in `StrandsBrain::agent_for`, locked down (see tech.md).
- The model selects *high-level* behavior only: activity, outfit, introductions, quest text, quest decision. It is never called per frame.
- After every model turn, verify the state change happened (`activity.source == Strands`, `decisions[agent] != Pending`, `introduced_to` contains the other). If not, run the deterministic fallback and record `fallback_reason`.
- Reserve an inference (`acquire_inference`) before every model call; on denial record `inference_denied` and use rules.
- Prompts: short, in the creature's voice (`content/personalities.json`), reply language from `STRANDLINGS_LOCALE`. Greeting prompts forbid tools and use `<greeting>` tags because Nova otherwise tries to call tools and returns only reasoning.
- Small models loop on tools: keep the per-turn caps in `GenesisTools::over_budget`.
- Add a personality by adding a JSON profile, not code. Keep an offline greeting in `en` at least.
- Each new tool: typed doc comments (they become the schema), engine-side authorization, a test in `tests/agent.rs`, a row in `docs/agent-tools.md`.
