# ADR 0007: Licensing

Status: accepted, needs a decision before the hardware phase.

## Context
Upstream badge firmware is AGPL-3.0, hardware CERN-OHL-1.2. This project's code is original.

## Decision
Apache-2.0 for this repository. No upstream firmware source is copied. Write an SSD1306 driver instead of reusing the upstream `oled_driver`, so a combined firmware binary is not forced under AGPL. If you do reuse upstream code, the firmware image must be released under AGPL-3.0 with source.
