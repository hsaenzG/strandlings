# Firmware

- Target: Electronic Cats HackGDL 2025 badge (ESP32-S3, SSD1306 128x64 mono OLED). Read `docs/hardware.md` before touching pins; GPIOs there are HYPOTHESIS until confirmed on the board. Do not invent pin mappings.
- Keep `firmware/core` free of ESP-IDF headers so it compiles and tests on the host (`make -C firmware test`, with ASan and UBSan).
- The renderer must match `render.rs` byte for byte: after any sprite or layer-order change run `UPDATE_GOLDEN=1 cargo test -p strandlings-core` then `make -C firmware test`.
- Rendering never waits for the network. The awakening plays only when the NVS flag is clear and the backend asks.
- Commands: validate, skip unknown ones, always ack. Never embed credentials or AWS keys in an image; provision via NVS.
- Ask for approval before connecting to or flashing a device. Back up the original firmware first. Mark physical tests pending until performed.
