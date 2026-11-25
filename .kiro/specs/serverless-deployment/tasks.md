# Tasks: Serverless AWS deployment

- [x] Serverless architecture, service choices and ADR 0009
- [x] CDK app: table, queues, four Lambdas, HTTP API, AppSync Events, scheduler, Amplify, alarms, budget
- [x] ServerlessGuard aspect and 24 tests
- [x] Synthesize and validate the template (no deployment)
- [x] Store port + DynamoDB adapter (conditional transactions, counters)
- [x] Lambda entrypoints: api, agent, tick, stream (cargo lambda, arm64)
- [x] Stream to AppSync Events publisher and dashboard WebSocket client
- [x] Cross-instance behavior tests on an in-memory DynamoDB twin
- [ ] Real DynamoDB / API Gateway / AppSync run and cold-start measurement
- [x] Deploy script, remote demo script, destroy script
- [ ] Deploy to the demo stage (approved; waiting for a valid AWS session)
- [ ] IoT Core MQTT transport with per-device certificates (phase 2)
