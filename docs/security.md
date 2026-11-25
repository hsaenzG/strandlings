# Security and privacy

Default posture: fictional creatures, no influencer personal data collected, least privilege, deny by default. Everything below is implemented unless marked *target*.

## Trust model

| Actor | Credential | Can |
|---|---|---|
| Presenter | `Authorization: Bearer <STRANDLINGS_PRESENTER_TOKEN>` | Register, awaken, grant approved collectibles, simulate proximity, trigger quests, configure autonomy, reset (demo mode only). Cannot approve item exchanges or give consent for an owner |
| Device (badge) | `X-Device-Token`, per device | Activate itself, read its own commands, ack, post events, play its own half of a quest, equip |
| Owner | `X-Owner-Token`, per creature | Wardrobe, consent, memory selection, card preview and approval, exchange approval |
| Agent | none: lives inside the server, acts only through its bound tools | The ten event tools and seven helpers |
| Public | none | Dashboard state, catalog, and **consented** public profiles and **approved** cards |

Tokens are 24 random bytes (192 bits), shown once at registration, and only their SHA-256 is stored. Comparisons are constant time. The snapshot file contains the hashes, never the tokens, and every API view strips them.

## Threat model

| Threat | Mitigation | Evidence |
|---|---|---|
| Unauthorized registration | Presenter token; 10 failed attempts per minute lock the admin API; failures audited | `admin_endpoints_require_the_presenter_token_and_failures_are_audited` |
| Impersonating another device | Token bound to one device id; envelope `device_id` must match | `device_tokens_are_per_device_and_awakening_runs_once` |
| Cross-device access | Clues are returned per participant; submissions require participation | `devices_play_their_own_half_...` |
| Replay / duplicate events | `event_id` dedup (2,048 recent), idempotent ledger, quest completion key, command expiry (120 s) | `duplicate_device_events_are_ignored_...` |
| Prompt injection via other creatures, memories, quest text | Text is sanitized and capped, returned as data, the system prompt marks it untrusted, **and no tool can grant, transfer or act as someone else**, so a fully obeyed injection has nothing dangerous to call | `memory_and_message_text_cannot_become_instructions_...` |
| Model hallucinating an action | Every turn is verified against engine state; narration without the tool call triggers the rules fallback | `a_model_that_only_narrates_an_action_falls_back_to_rules` |
| Runaway inference / cost | Per-device hourly and global per-minute caps, 25 s timeout, per-turn tool caps, presenter kill switch | `inference_caps_and_the_presenter_kill_switch_...` |
| Denial of service | 64 KB body limit; bounded event, memory (200), audit and dedup buffers. **No rate limiter per IP**: put the API behind API Gateway or a reverse proxy for a public event (*target*) | `duplicate_device_events_...` (oversized body) |
| Credential leakage | No keys in code or the repo; AWS credentials come from the default provider chain; public JSON is scanned in tests | public profile tests |
| Public profile abuse | Consent by the owner only, unguessable HMAC id, rotation on revoke, anonymized non-consenting friends, owner-selected memories only | `public_profile_needs_consent_...` |
| Auto-posting | Does not exist; card approval is bound to the previewed bytes | `public_passport_requires_consent_and_cards_...` |
| XSS | Static pages write data with `textContent`; CSP `default-src 'self'; script-src 'self'`; `X-Content-Type-Options`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer` | `responses_carry_security_headers_...` |
| Sensitive logs | Structured logs carry ids and outcomes; results of memory tools are not logged or put in the event feed | `tools.rs::call` |
| Dashboard authorization | The read-only dashboard is open on the local network by design (it shows no private data). Controls need the presenter token. Bind to `127.0.0.1` (default) or put it behind your network's access control | |
| Unsafe hardware commands | Only enumerated expressions, tones, LED patterns, known items, bounded durations and text; the model cannot send commands | `device_commands_are_validated_and_expire` |

## Known gaps

- Transport is plain HTTP on localhost. On AWS, API Gateway terminates TLS and throttles (50 rps, burst 100 in the template), which also covers the missing per-IP rate limit. Not deployed yet.
- Device tokens are shared secrets, not X.509 certificates. *Target (phase 2):* AWS IoT Core with a certificate and a policy per device (`docs/deployment.md`).
- The presenter token is one shared secret. Presenter names are free text for the audit trail, not identities. *Target:* Cognito or IAM Identity Center.
- Audit entries are appended to `data/audit.jsonl` and kept in memory, not signed.
- The snapshot file is not encrypted at rest.
- Proximity is unauthenticated by nature; it only starts a discovery that both agents must still complete.

## Privacy

No influencer data is collected. Names are fictional creature names. The passport shows nothing about the owner. Owners can revoke publication at any moment, and a demo reset removes the creature's memories and friends.
