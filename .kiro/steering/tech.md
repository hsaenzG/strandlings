# Stack

- Rust 2024 workspace: `strandlings-core` (pure engine, no I/O, no clock, no randomness), `strandlings-agent` (Strands tools and brains), `strandlings-server` (axum).
- Agents: **Strands Rust SDK** (`strands`: `#[tool]`, `#[tools]`, `MockModel`) and **`strands-harness`** (`create_harness`), consumed by path from `../harness-sdk-rust`. Both are 0.x previews; do not assume API stability.
- Model: Amazon Bedrock Nova Lite by default (`STRANDLINGS_MODEL`). Harness settings: no built-in tools, no memory, no skills, no caching, printer off, per-creature session.
- Web: plain ES modules in `web/`, no build step, strict CSP (no inline scripts).
- Firmware: portable C11 core in `firmware/core` (host-tested) and an ESP-IDF skeleton in `firmware/main` (not built).
- Art: `tools/gen-sprites.mjs` generates 1-bit 32x32 sprites with masks. `assets/sprites.json` is the single source for Rust, JS and C.
- AWS target (not provisioned): IoT Core, Lambda, DynamoDB, EventBridge, CloudWatch, CDK in TypeScript. Ask before creating anything billable.
- Verify APIs against the sources before use: <https://strandsagents.com>, the `harness-sdk` repo, AWS docs. Do not guess crate APIs.
