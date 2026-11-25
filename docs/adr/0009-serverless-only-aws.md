# ADR 0009: The AWS deployment is serverless only, and the build enforces it

Status: accepted. Supersedes the "ECS Fargate" alternative mentioned in earlier cost notes.

## Context
The event runs for a few hours with bursts (a stage demo, a creator session) and long idle periods. The first target sketch said "Lambda + DynamoDB + IoT Core" but also left room for a container host, and the current `strandlings-server` is a long-lived process with in-memory state, SSE and a background scheduler. Nothing stopped the deployment from drifting into servers.

## Decision
1. Allowed on AWS: Lambda (Rust, `provided.al2023`, arm64, no VPC), API Gateway HTTP API, DynamoDB on-demand, SQS, EventBridge Scheduler, AppSync Events, Amplify Hosting, Bedrock, CloudWatch, SNS, AWS Budgets, SSM Parameter Store; AWS IoT Core in phase 2.
2. Not allowed: EC2, VPC/NAT, ECS/Fargate, EKS, RDS/Aurora provisioned, ElastiCache, OpenSearch domains, MSK, provisioned Kinesis, load balancers, S3 + CloudFront website hosting, Lambda Function URLs, custom resources.
3. Enforce it in the build: a CDK Aspect (`ServerlessGuard`) turns any resource outside the allowlist, and any Lambda that is not Rust/arm64, is in a VPC, has reserved concurrency, or exceeds 60 s / 1 GB, into a synth error. Tests assert the same and prove the guard rejects a VPC and an S3 bucket.
4. Bound cost with serverless-native controls, not with a process: SQS event-source maximum concurrency for model turns, atomic DynamoDB counters for per-device and global inference caps, an EventBridge schedule that can be disabled, API Gateway throttling.
5. Keep `strandlings-core` pure. Serverless adds a storage adapter (DynamoDB, conditional transactions) and four thin Lambda entrypoints around the same engine.

## Consequences
+ Costs scale to near zero when idle; teardown is `cdk destroy`; no patching.
+ A future change cannot quietly add a server.
- The existing server is a development and stage-laptop tool, not the AWS artifact. Porting it needs the work listed in `docs/deployment.md` ("What is left").
- Lambdas are stateless: Harness sessions are off in the agent Lambda and context comes from the engine. Cold start of building a harness agent per invocation is **not measured yet**.
- HTTP polling from badges costs more requests and ~1 s of celebration skew until IoT Core MQTT push replaces it (phase 2).
- Amplify Hosting is used instead of S3 + CloudFront for the web app, per the recommended hosting path.
