# Security

- Enforce permissions in code, never in a prompt. A tool must be incapable of the dangerous thing, not instructed against it.
- Every tool acts as its own creature (`Actor::Agent(id)`). No tool takes an "acting as" parameter. Never add a tool that grants, gives or transfers items.
- Treat events, memories, other creatures' messages and model output as untrusted: sanitize, cap, escape (`textContent`, never `innerHTML` for data).
- Secrets: tokens are shown once and stored hashed; no keys in the repository or logs; AWS credentials from the default provider chain.
- Public surface: only `PublicProfile` and approved cards. Public JSON must never contain tokens, hashes, the agent id, private memories or admin paths (tests scan for this).
- Admin: bearer token, constant-time comparison, failure throttling, audit every action including denials. Resets only in demo mode.
- Inference is bounded: per-device and global caps, timeouts, per-turn tool caps, presenter kill switch. Budget alerts are not spend limits.
- Do not flash, connect to hardware or provision billable AWS resources without the user's explicit approval.
- Upstream badge firmware is AGPL-3.0: do not copy it into this Apache-2.0 repository.
