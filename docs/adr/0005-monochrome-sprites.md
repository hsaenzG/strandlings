# ADR 0005: 1-bit sprites with masks; color is a presentation layer

Status: accepted.

## Context
The HackGDL OLED is SSD1306 128x64 monochrome (hardware.md). The dashboard and cards benefit from color.

## Decision
Author art once as 32x32 ink+mask. Compose layers live (no pre-rendered combinations). Color builds tint the same art. Rust, JS and C implement the same `compose`; golden frames enforce byte parity.

## Consequences
+ 256 bytes per sprite; 75 sprites = 19 KB flash; 1 KB frame buffer.
- No grayscale. Japanese text needs a bitmap font.
