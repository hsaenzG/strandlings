# Requirements: Genesis Event Mode dashboard and presenter controls

Live stage view of creatures, interactions, graph, quests, tools and hardware commands; authenticated, audited presenter actions; reproducible demo.

EARS notation. Each requirement has measurable acceptance criteria and a traceable test.

| ID | Requirement | Acceptance criteria | Verified by |
|---|---|---|---|
| EDP-1 | The dashboard shall display all activated creatures with animated characters wearing their current outfit, current activity and its source. | Cards animate from the same layers as the badge; source chips strands/rules/offline/device/presenter. | browser check (screenshot) |
| EDP-2 | The dashboard shall display live interactions, the friendship graph, collaborative quests, collectible unlocks, achievement notifications, agent tool invocations, hardware command execution and the counters of activated devices, friendships and completed quests. | SSE feed within ~150 ms; panels for each; counters match `/api/state`. | full_genesis_flow_over_http_...; browser check |
| EDP-3 | The dashboard shall provide a fullscreen presentation mode. | Key F toggles fullscreen and larger type. | manual |
| EDP-4 | When a Genesis quest completes, the dashboard and the badges shall celebrate at the same absolute start time. | Overlay starts at `start_at`; commands carry the same time. | genesis_quest_completes_...; screenshot |
| EDP-5 | The system shall require presenter authentication for every administrative action, lock out after 10 failures per minute, and log every action including denials. | 401 without token; 429 after 12 failures; audit holds register, configure, activate, grant, reset, demo-mode. | admin_endpoints_require_...; presenter_controls_are_authorized_audited_and_effective |
| EDP-6 | The dashboard shall expose no credentials, token hashes or private memories. | Tokens and hashes absent from `/api/state`. | full_genesis_flow_over_http_and_dashboard_shows_it_without_private_data |
| EDP-7 | The system shall run a reproducible 15-step demo scenario against software badges and report pass/fail checks. | 15 checks pass; exit code non-zero otherwise; works with rules and with live inference. | `make demo`, `make demo-live` |
| EDP-8 | The system shall restore state after a restart and write snapshots atomically. | Creatures, tokens (hashes), quests, ledger restored. | state_survives_a_restart |
