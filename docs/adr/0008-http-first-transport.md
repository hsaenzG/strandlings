# ADR 0008: HTTP first, MQTT-shaped contracts

Status: accepted for the local build.

## Decision
Commands and events use the `strandlings/v1/devices/{id}/...` channel model and versioned envelopes, carried over HTTP polling now. IoT Core MQTT/TLS with per-device certificates is the documented target (deployment.md) and is not provisioned: it needs your approval and a budget.

## Consequences
+ Runs anywhere, testable at the router level. - Polling adds up to ~1 s of skew to synchronized animations until MQTT push replaces it.
