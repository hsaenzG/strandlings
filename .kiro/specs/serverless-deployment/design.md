# Design: Serverless AWS deployment

See `docs/deployment.md` for the diagram, service choices, bounds, data model and the port plan, and `docs/adr/0009-serverless-only-aws.md`. The guard lives in `infrastructure/lib/serverless-guard.ts`, the stack in `infrastructure/lib/strandlings-stack.ts`.

Porting approach: keep `strandlings-core` pure; add a `Store` port with a DynamoDB adapter that loads the creatures a request touches, runs the engine in memory and commits with `TransactWriteItems` conditions (retry 3 times on conflict).
