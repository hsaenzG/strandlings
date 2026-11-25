# Deployment

Two deployments exist, and they are different on purpose:

| | Local / single host | AWS (serverless only) |
|---|---|---|
| Purpose | Rehearsal, stage laptop, development | The shared event deployment |
| Process model | One long-lived Rust server with in-memory state | Four short-lived Rust Lambdas, state in DynamoDB |
| Status | **Built and tested** | **Infrastructure as code built and tested (synth + 24 tests). Not deployed. The Rust code is not yet ported to it** (see "What is left") |

## AWS: serverless only (ADR 0009)

Rule: no server, container host, cluster, VPC or always-on endpoint. Every resource is managed, scales to zero cost when idle, and is deleted with one command. The rule is **enforced in code**: `infrastructure/lib/serverless-guard.ts` is a CDK Aspect that fails `cdk synth` for any resource type outside an allowlist, for custom resources, and for Lambdas that are not Rust on arm64, are VPC-attached, use reserved concurrency, or run longer than 60 s or with more than 1 GB. 24 tests (`infrastructure/test/serverless.test.ts`) assert it, including that adding a VPC or an S3 bucket breaks the build.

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

## What is left before this can be deployed (honest list)

| # | Work | Why it is needed |
|---|---|---|
| 1 | A `Store` port in `strandlings-server` with a DynamoDB adapter (load scope, commit with conditions, atomic inference counters) | Today the engine lives in one process's memory; Lambdas are stateless |
| 2 | `strandlings-lambda` crates (`api`, `agent`, `tick`, `stream`) using `lambda_http`/`lambda_runtime`, built with `cargo lambda build --release --arm64` | The CDK expects `target/lambda/<function>/bootstrap`; `cdk deploy` refuses placeholders |
| 3 | Agent Lambda: build the harness agent per invocation with `session(false)` (the filesystem is ephemeral; context comes from the engine) and measure cold start | Harness sessions default to `./.agent` |
| 4 | Replace the in-process SSE pump with the DynamoDB stream → AppSync Events path; the dashboard subscribes over WebSocket | No long-lived connections in Lambda |
| 5 | Replace snapshot persistence and in-memory dedup and counters with the table items above | |
| 6 | Integration tests against DynamoDB (DynamoDB Local or a throwaway stack) and a live smoke test | The template is validated; behavior is not yet |
| 7 | Phase 2: IoT Core MQTT/TLS with per-device certificates for push commands (removes polling and the ~1 s celebration skew) | Optional; HTTP polling is serverless too |

None of this exists yet. The infrastructure does not make the current server serverless: it fixes the target and makes it impossible to drift into a server-based design.

## Verify the infrastructure (no AWS calls, no cost)

```bash
cd infrastructure
npm install
npm test                    # 24 tests: allowlist, Rust/arm64/no-VPC Lambdas, IAM, throttling, teardown...
npm run synth               # cdk synth with placeholder Lambdas -> cdk.out/Strandlings-demo.template.json
```

`aws cloudformation validate-template` accepted the synthesized template (structure only; it creates nothing).

## Deploy (needs your approval; creates billable resources)

```bash
# 1. build the Rust Lambdas (after the port above)
cargo lambda build --release --arm64 --output-dir target/lambda
# 2. the presenter token hash, created by you, never committed
aws ssm put-parameter --name /strandlings/demo/presenter-token-sha256 --type SecureString \
  --value "$(printf %s "$STRANDLINGS_PRESENTER_TOKEN" | shasum -a 256 | cut -d' ' -f1)"
# 3. deploy (stage dev|demo|prod; alerts and budget are optional)
cd infrastructure && npx cdk deploy -c stage=demo -c cloudDecisions=true -c alertEmail=you@example.com -c monthlyBudgetUsd=25
# 4. publish the web app to Amplify Hosting (manual deployment)
aws amplify create-deployment --app-id <WebAppId> --branch-name main     # then PUT the zip and start-deployment
```

Region and account come from your AWS CLI configuration. The demo account in use has these constraints, already respected: Lambda concurrency limit 10 (so no reserved concurrency), public Function URLs blocked (so HTTP API), `us-east-2` with Nova inference profiles.

**Teardown:** `npx cdk destroy -c stage=demo` removes everything outside `prod` (tables and queues are `DESTROY`; `prod` retains the table). Amplify is deleted by the stack; delete the SSM parameter you created yourself (`aws ssm delete-parameter`).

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
