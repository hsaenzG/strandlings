# ADR 0004: The model does not drive the display

Status: accepted.

## Decision
Expressions, messages, LEDs and sounds are consequences of validated engine events (`contract::validate_command`). The model sees no `show_expression` or `set_led` tool. It chooses activities, outfits, introductions and quest decisions; the badge animates locally.

## Consequences
+ Hardware-safe by construction; no per-frame or per-reaction inference; cost and latency bounded.
- Less theatrical "the model controls the face" demo. The tool-invocation panel still shows real tool selection.
