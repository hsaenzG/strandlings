# Deployment

Two deployments exist, and they are different on purpose:

| | Local / single host | AWS (serverless only) |
|---|---|---|
| Purpose | Rehearsal, stage laptop, development | The shared event deployment |
| Process model | One long-lived Rust server with in-memory state | Four short-lived Rust Lambdas, state in DynamoDB |
| Status | **Built and tested** | **Built and tested locally** (CDK: 29 tests; Rust Lambdas: 22 tests against an in-memory DynamoDB twin; 4 arm64 binaries compiled). **Not deployed yet**: it needs a valid AWS session. Nothing has run on real DynamoDB, API Gateway or AppSync |

## AWS: serverless only (ADR 0009)

Rule: no server, container host, cluster, VPC or always-on endpoint. Every resource is managed, scales to zero cost when idle, and is deleted with one command. The rule is **enforced in code**: `infrastructure/lib/serverless-guard.ts` is a CDK Aspect that fails `cdk synth` for any resource type outside an allowlist, for custom resources, and for Lambdas that are not Rust on arm64, are VPC-attached, use reserved concurrency, or run longer than 60 s or with more than 1 GB. 29 tests (`infrastructure/test/serverless.test.ts`) assert it, including that adding a VPC or an S3 bucket breaks the build.

```mermaid
flowchart LR
  Badge["Badge (HTTPS, later MQTT)"] --> APIGW["API Gateway HTTP API<br/>throttled, access logs"]
  Owner["Owner app / passport"] --> APIGW
  Pres["Presenter dashboard"] --> APIGW
  APIGW --> ApiFn["Lambda strandlings-api<br/>Rust, arm64, 512 MB, 15 s"]
  ApiFn <--> DDB[("DynamoDB on-demand<br/>one table, PITR, TTL, stream")]
  Sched["EventBridge Scheduler<br/>rate(1 minute), can be DISABLED"] --> Tick["Lambda strandlings-tick<br/>finds due creatures"]
  Tick -->|"1 message per due creature"| SQS["SQS agent-turns<br/>+ DLQ, 1 h retention"]
  ApiFn -->|"immediate turns"| SQS
  SQS -->|"maxConcurrency 5"| AgentFn["Lambda strandlings-agent<br/>Strands Harness, 1 GB, 60 s"]
  AgentFn <--> DDB
  AgentFn -->|InvokeModel| Bedrock["Amazon Bedrock<br/>Nova Lite"]
  DDB -->|"Streams, EVENT# items"| StreamFn["Lambda strandlings-stream"]
  StreamFn -->|"IAM publish, 5 per call"| Events["AppSync Events<br/>channel /dashboard/events"]
  Events -->|"WebSocket, API key subscribe"| Dash["Read-only dashboard"]
  Amplify["Amplify Hosting<br/>static web app"] --- Dash
  CW["CloudWatch logs, alarms, dashboard"] -.-> SNS["SNS alarms"]
```

### Service choices and what is excluded

| Need | Used | Not used, and why |
|---|---|---|
| API | **API Gateway HTTP API** + Lambda | Lambda Function URLs (blocked by the org policy in the demo account, and no throttling); ALB (hourly cost) |
| Compute | **Lambda**, Rust on `provided.al2023`, arm64 | EC2, ECS/Fargate, EKS (always-on or servers) |
| State | **DynamoDB** on-demand | RDS/Aurora provisioned, ElastiCache, OpenSearch domains |
| Cadence of cloud decisions | **EventBridge Scheduler** → tick Lambda → **SQS** | A `setInterval` in a process, cron on an instance |
| Realtime dashboard | **AppSync Events** (managed WebSocket pub/sub) | A WebSocket/SSE server process, provisioned Kinesis |
| Web app | **Amplify Hosting** | S3 + CloudFront (not the recommended hosting path) |
| Model | **Amazon Bedrock** (on-demand) | Self-hosted inference |
| Alerts | CloudWatch alarms, SNS, AWS Budgets | |
| Device transport (phase 2) | AWS IoT Core (managed MQTT) | MSK, an MQTT broker on a server |

### Resources created (counted from the synthesized template)

4 Lambda functions, 1 DynamoDB table (+1 GSI), 3 SQS queues (agent turns, two DLQs), 1 HTTP API (+stage, 2 routes), 1 AppSync Events API (+ namespace + subscribe-only API key), 1 EventBridge schedule, 1 Amplify app + branch, 5 log groups, 7 alarms, 1 dashboard, 1 SNS topic, optional 1 budget, and IAM roles/policies. **Zero** EC2, VPC, ECS, RDS, S3, CloudFront or custom resources.

### Bounds that protect cost and the account

| Bound | Where | Value |
|---|---|---|
| Concurrent model turns | SQS event source `maximumConcurrency` (not reserved concurrency, which fails in low-quota accounts) | 5 (min 2) |
| Model calls per creature per hour / globally per minute | Atomic DynamoDB counters with a condition, TTL 2 h (serverless-safe replacement for the in-memory counters) | 12 / 20 |
| Cloud cadence | EventBridge schedule `State` (`DISABLED` in `dev` by default) and the presenter's runtime switch | |
| Request rate | API Gateway stage throttle | 50 rps, burst 100 |
| Stale work | SQS retention 1 h, DLQ after 2 receives | |
| Function size and time | Guard aspect | ≤ 1 GB, ≤ 60 s |
| Logs | 14-day retention | |
| Spend notice | AWS Budgets at 80 % and 100 % of the actual cost. **A notification, not a limit** | |

### Security in the template

Least-privilege IAM per function: only the agent function can call Bedrock, and only on the configured Nova inference profile and its foundation model; only the stream function can publish to AppSync; the tick function can read the table and send to the queue; wildcard resources appear only for X-Ray and `dynamodb:ListStreams`, which AWS does not let you scope. AppSync Events: **publish = IAM only, subscribe = API key**, and the published events are public-safe by construction. SQS and DynamoDB are encrypted, queues require TLS. The presenter token hash lives in an SSM SecureString created by you, never in the template.

### Data model (single table, `pk`/`sk`, TTL attribute `ttl`, GSI `gsi1`)

| Item | pk | sk | Notes |
|---|---|---|---|
| Creature | `CREATURE#<id>` | `META` | the `Strandling` record (memories capped at 200); `version` for optimistic concurrency; `gsi1pk=DUE`, `gsi1sk=<next decision time>` for the tick |
| Serial | `SERIAL#GEN-0001` | `META` | `attribute_not_exists(pk)` in the same transaction as the creature: **uniqueness enforced by the database** |
| Ledger | `LEDGER#<agent>` | `<key>` | written with the grant in one `TransactWriteItems` with `attribute_not_exists`: **idempotent rewards** |
| Quest, exchange | `QUEST#<id>`, `EXCHANGE#<id>` | `META` | versioned |
| Public id | `PUBLIC#<pid>` | `META` | created at consent, deleted at revoke |
| Config | `CONFIG` | `META` | autonomy switches, demo mode |
| Outbox | `OUTBOX#<agent>` | `<seq>` | TTL = command expiry; ack deletes |
| Dedup | `DEDUP#<agent>#<event_id>` | `META` | TTL 1 h |
| Events | `EVENT#<yyyymmddhh>` | `<ulid>` | TTL 24 h; the DynamoDB stream source for the dashboard |
| Audit | `AUDIT#<yyyymmdd>` | `<ts>#<ulid>` | TTL 90 days |
| Inference counters | `INFER#<agent>#<hour>`, `INFERG#<minute>` | `META` | `ADD n 1` with `n < cap` |

A request loads the creatures it touches, runs the **same pure engine** in memory, and commits the changes in one `TransactWriteItems` (a quest completion is about 16 items; the limit is 100) with version conditions. On a conflict it reloads and reruns (3 attempts). This keeps `strandlings-core` unchanged: it has no I/O, so serverless only adds a storage adapter.

## What was built for the port, and what is still unproven

| # | Work | State |
|---|---|---|
| 1 | `Store` over a small `Kv` port: loads only the entities a request touches, commits the differences in one conditional transaction (versions, `attribute_not_exists` for serials and the reward ledger), atomic sequence blocks and inference counters | **Built.** Tested against `MemKv`, an in-memory twin with the same condition semantics |
| 2 | `strandlings-lambda`: `api` (the unchanged axum router per request), `agent` (SQS turns), `tick` (EventBridge), `stream` (DynamoDB Streams to AppSync with SigV4) | **Built and compiled for arm64** (`cargo lambda build --release --arm64`) |
| 3 | The agent builds its harness agent per turn with sessions off | Built; **cold start not measured** |
| 4 | Dashboard over AppSync Events WebSocket, with polling as a fallback | Built; **never connected to the real service** |
| 5 | Cross-instance behavior: concurrent registrations get distinct serials, replays grant nothing twice, stale writers are rejected and retried, events and audit numbers never collide, duplicate device events are detected, the tick queues each creature once and obeys the kill switch, public links die with consent | **Tested in simulation** (22 tests) |
| 6 | `tools/remote-demo.py`: the whole Genesis scenario over HTTP only, with two badges playing their own halves | Built; **passes 39 checks against the local server**, not yet against AWS |
| 7 | `tools/deploy-aws.sh` and `tools/destroy-aws.sh` | Written; **not yet run** |
| 8 | A real DynamoDB, API Gateway, AppSync and Amplify run, plus a live smoke test | **Pending: needs an `aws login` session** |
| 9 | IoT Core MQTT with per-device certificates (removes polling and the ~1 s celebration skew) | Phase 2 |

Known differences on AWS, by design: the in-process demo runner and SSE do not exist (use `tools/remote-demo.py` and AppSync); software "virtual" badges are not driven by the server (use the browser simulator or the remote demo); the inference cap is a per-hour fixed window shared through DynamoDB counters and can overshoot by at most the concurrent turns (5); quest and exchange lists are loaded whole per request (fine at event scale).

## Verify the infrastructure (no AWS calls, no cost)

```bash
cd infrastructure
npm install
npm test                    # 29 tests: allowlist, Rust/arm64/no-VPC Lambdas, IAM, throttling, teardown...
npm run synth               # cdk synth with placeholder Lambdas -> cdk.out/Strandlings-demo.template.json
```

`aws cloudformation validate-template` accepted the synthesized template (structure only; it creates nothing).

## Deploy (approved; creates billable, pay-per-use resources)

```bash
aws login --profile free-tier-Strands          # the session must be valid
AWS_PROFILE=free-tier-Strands tools/deploy-aws.sh
python3 tools/remote-demo.py --api <ApiUrl> --token "$(cat ~/.strandlings/demo.token)"
```

`tools/deploy-aws.sh` checks the credentials, keeps the presenter token in `~/.strandlings/<stage>.token` (outside the repo), creates the two SSM SecureStrings once, builds the Rust Lambdas for arm64, bootstraps CDK if the account needs it (creates the shared `CDKToolkit` stack: an asset bucket and roles), runs `cdk deploy`, writes the web `config.js` from the stack outputs and publishes the web app to Amplify Hosting with the manual-deployment API. Optional: `ALERT_EMAIL`, `MONTHLY_BUDGET_USD`, `STAGE=dev|demo|prod`, `LOCALE=en|ja|es`.

Region and account come from your AWS CLI configuration (`us-east-2` if none). The account constraints already respected: Lambda concurrency limit 10 (no reserved concurrency), public Function URLs blocked (HTTP API instead), Nova inference profiles in `us-east-2`.

**Teardown:** `tools/destroy-aws.sh` (runs `cdk destroy` and deletes the two SSM parameters). Everything outside `prod` is `DESTROY`; `prod` retains the table. The shared `CDKToolkit` bootstrap stack is left in place.

## Local / single host (today)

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

AWS credentials come from the default provider chain. State is a JSON snapshot written atomically (temp file plus rename); a restart restores creatures, token hashes, quests and the ledger; a corrupt snapshot is ignored with an error log. **Teardown:** stop the process and delete `data/`.

### Contingency for the stage

| Failure | Plan |
|---|---|
| Venue Wi-Fi unusable | Phone hotspot for the badges; the laptop runs the server and the simulator. Badges animate locally regardless |
| Bedrock unreachable or slow | Presenter panel: turn off "cloud (Strands) decisions" or enable "offline demo mode". The demo completes with rules and labels it honestly |
| Badge misbehaves | Simulator tab with the same API (`/sim.html`) |
| Server crash | Restart: state restored from the snapshot |
