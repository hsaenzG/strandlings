# Deployment

## What exists today: local and single-host

```bash
make test
STRANDLINGS_PRESENTER_TOKEN=<secret> STRANDLINGS_BASE_URL=https://<host> make serve
```

| Variable | Default | Meaning |
|---|---|---|
| `STRANDLINGS_ADDR` | `127.0.0.1:8787` | Bind address. Do not bind publicly without TLS in front |
| `STRANDLINGS_PRESENTER_TOKEN` | generated and printed | Presenter bearer token |
| `STRANDLINGS_BASE_URL` | `http://<addr>` | Used in passport links and QR codes |
| `STRANDLINGS_DATA` | `./data` | `world.json` (atomic snapshot), `audit.jsonl`, `secret.key`, `agents/` (harness sessions), `demo/` outputs, `personalities/` extensions |
| `STRANDLINGS_BRAIN` | `offline` | `offline` or `strands` |
| `STRANDLINGS_MODEL` | `bedrock/us.amazon.nova-lite-v1:0` | Any `provider/model` string `strands-harness` accepts |
| `STRANDLINGS_LOCALE` | `en` | Greeting and quest language: `en`, `ja`, `es` |
| `STRANDLINGS_DEMO_MODE` | `1` | Allows demo resets |
| `STRANDLINGS_PACE_MS` | `2500` | Pause between demo steps |

AWS credentials come from the default provider chain (`AWS_PROFILE`, SSO, instance role). Model access for Nova must be enabled in the region.

State is a JSON snapshot written atomically every time the engine changes (temp file plus rename), so a crash never leaves a half-written file, and a restart restores creatures, tokens (hashes), quests and the ledger. Corrupt snapshots are ignored with an error log rather than crashing.

**Teardown:** stop the process and delete `data/`. No cloud resources exist.

## Contingency for the stage

| Failure | Plan |
|---|---|
| Venue Wi-Fi unusable | Phone hotspot for the badges; the laptop runs the server and the simulator. Badges animate locally regardless |
| Bedrock unreachable or slow | Presenter panel → turn off "cloud (Strands) decisions" or enable "offline demo mode". The demo still completes with rules and labels it honestly |
| Badge misbehaves | Simulator tab with the same API (`/sim.html`); software badges can replace physical ones mid-demo |
| Server crash | Restart: state is restored from the snapshot |

## Target architecture (not built)

```mermaid
flowchart LR
  Badge["Badge<br/>X.509 cert in NVS"] -- "MQTT/TLS<br/>strandlings/v1/devices/{id}/events" --> IoT["AWS IoT Core"]
  IoT -- "IoT rule" --> L["Lambda (Rust)<br/>engine + StrandsBrain"]
  L --> DDB[("DynamoDB<br/>world, ledger, events, audit")]
  L -- "InvokeModel" --> BR["Amazon Bedrock"]
  L -- "publish commands" --> IoT -- "strandlings/v1/devices/{id}/commands" --> Badge
  L --> EB["EventBridge (schedules)"] --> L
  L --> AS["AppSync Events / API Gateway WebSocket"] --> Dash["Dashboard"]
  L --> CW["CloudWatch logs, metrics, alarms"]
```

To get there, in order:

1. Replace the JSON snapshot with a DynamoDB store (one table: `pk = creature#id | quest#id | ledger#key | event#seq`, conditional writes for the ledger and serial uniqueness; the engine already funnels every mutation through a few functions).
2. Replace HTTP polling with an IoT Core MQTT transport. Topics, payloads and validation already follow `strandlings/v1/devices/{id}/{events,commands,status,acks}`.
3. Per-device certificates and a restrictive IoT policy (`iot:Publish` and `iot:Subscribe` only on the device's own topics).
4. CDK stacks (TypeScript): IoT, compute, persistence, EventBridge schedule for the cloud cadence, real-time updates, hosting, CloudWatch dashboard and alarms, a budget notification. Separate dev/demo environments, tags, `cdk destroy` documented.
5. Evaluate AgentCore Runtime and Memory as alternatives to Lambda and the engine's memory.

**Nothing in this section was provisioned. It requires your approval, an AWS account and a budget before any `cdk deploy`.**
