# Contributing

1. `make test` must pass (Rust workspace and the C firmware core).
2. A rule belongs in `strandlings-core`, not in a prompt or a handler. Add a test next to it.
3. Changing a sprite or layer order: `UPDATE_GOLDEN=1 cargo test -p strandlings-core`, then `make -C firmware test`.
4. New tool: typed doc comments, engine-side authorization, a test, a row in `docs/agent-tools.md`.
5. Update the docs and `docs/roadmap.md`. Mark anything not run on hardware or live as such.
