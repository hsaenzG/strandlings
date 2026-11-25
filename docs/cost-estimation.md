# Cost estimation

## What was measured

One complete run of the 15-step demo with **live Strands inference** (Amazon Nova Lite on Bedrock, `us-east-2`, through `strands-harness` for Rust), measured from the engine's own `model_turn` events:

| Metric | Value |
|---|---|
| Model turns | 9 (2 greetings, 2 activities, 2 introductions, 1 quest story, 2 quest decisions) |
| Input tokens | 135,000-137,000 (≈ 15,000 per turn; two runs) |
| Output tokens | 1,500-1,700 |
| Tool calls | 6-7 across runs (`start_ambient_activity` ×2, `introduce_self` ×2, `decide_quest_invitation` ×2, sometimes `suggest_event_outfit`) |
| Latency per turn | 0.8 s (greeting) to ~5 s (tool turns) |

**Finding:** ~15 K input tokens per turn is dominated by the Strands Harness default system prompt and the 17 tool schemas, not by the game context. That is acceptable for a demo, but it is the first thing to trim (a short system prompt, only the tools that fit the turn) before running dozens of badges.

## Estimates (assumptions, verify current prices)

Using on-demand Nova Lite list prices I recall of about $0.06 per million input tokens and $0.24 per million output tokens (**not re-checked in this session; confirm on the Amazon Bedrock pricing page**):

| Scenario | Model turns | Estimated model cost |
|---|---|---|
| One stage demo (two badges) | ~9 | ≈ $0.009 |
| 50 badges, 4 hours, 12 inferences/device/hour (the default cap) | ≤ 2,400 | ≈ $2.2 at 15 K tokens/turn, ≈ $0.3 after trimming the prompt to ~2 K |
| Hard ceiling by configuration | `max_inferences_per_device_per_hour × devices × hours` | Set it before the event; budget alerts are *not* a spend limit |

The caps are enforced in code (`acquire_inference`), per device and globally, and the presenter can turn cloud calls off instantly.

## Infrastructure: serverless only (target, not provisioned)

Every component is pay-per-use, so an idle deployment costs almost nothing and `cdk destroy` ends the bill. The shape is in `docs/deployment.md`; the template is `infrastructure/`.

| Component | Billed by | Event-scale driver (50 badges, 4 hours) |
|---|---|---|
| API Gateway HTTP API | requests | 1 poll/s per badge ≈ 720 K requests (halve it with a 2 s poll) |
| Lambda (Rust, arm64) | requests × duration × memory | a few ms per poll; agent turns ≤ 60 s but only a few thousand |
| DynamoDB on-demand | read and write request units | roughly one read per poll, tens of thousands of writes |
| SQS, EventBridge Scheduler | requests | 240 scheduler invocations, one message per due creature |
| AppSync Events | operations and connection minutes | event batches of 5, dashboards connected for 4 hours |
| Amplify Hosting | build minutes, data served | static files |
| CloudWatch, SNS, Budgets | logs ingested, alarms, notifications | 14-day retention keeps it small |
| Bedrock | tokens | see above: the dominant line |

I did not re-check current list prices in this session, so there is no dollar total here. From memory the request-based services are cents at this scale and Bedrock is the only line that matters; confirm on the pricing pages and use AWS Pricing Calculator before the event. **No AWS resource was created for this project. Approval is required before provisioning anything billable.**

## Cost levers

1. Shorter system prompt and fewer tool schemas per turn (largest lever).
2. Lower `max_inferences_per_device_per_hour`, longer `cloud_decision_interval_s`.
3. `offline_mode` for rehearsals and for the audience Q&A.
4. Pick Nova Micro for greetings and activities, a larger model only for quest stories.
