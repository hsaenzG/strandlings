# Hardware: Electronic Cats HackGDL badge

Target page: <https://electroniccats.com/store/badge-hackgdl/>. That page sells the **Badge HackGDL 2025** (ESP32-S3). The repository `ElectronicCats/badge_hackgdl_2026` is a different board (Rockchip RV1106, Linux, camera) and is **not** a target of this project.

Confidence labels: `VERIFIED` = read in a primary source in this session. `HYPOTHESIS` = reasonable inference, not used in shipped code until confirmed on the board. `UNKNOWN` = no evidence yet.

## Sources

| Source | Used for |
|---|---|
| <https://electroniccats.com/store/badge-hackgdl/> (fetched) | Feature list, licenses |
| <https://github.com/ElectronicCats/badge-hackgdl-2025> (cloned at commit `40aeb06`, 2025-05-20) | README, `firmware/main/Kconfig.projbuild`, `firmware/sdkconfig.defaults`, `firmware/partitions.csv`, `main/drivers/oled_driver`, KiCad schematic values |
| <https://github.com/ElectronicCats/badge_hackgdl_2026> (README only) | Ruled out as a target |

## Findings

| Item | Value | Label | Evidence |
|---|---|---|---|
| MCU | ESP32-S3 | VERIFIED | Store page, README |
| Wi-Fi, BLE | Yes | VERIFIED | Store page |
| Display | Integrated OLED, **SSD1306**, **128×64**, I²C, monochrome | VERIFIED for the driver and resolution defaults (Kconfig: `default SSD1306 if IDF_TARGET_ESP32S3`, `RESOLUTION_128X64`); physical panel not inspected | `Kconfig.projbuild` |
| I²C pins | SDA = GPIO 8, SCL = GPIO 9 | VERIFIED on the board (I²C scan found one device at 0x3C; OLED init ok) | `Kconfig.projbuild` |
| Buttons | 4: BACK 5, LEFT 17, MIDDLE 18, RIGHT 12 | VERIFIED on the board (each press read as level 0, idle 1) | `Kconfig.projbuild` |
| NeoPixel | 3 LEDs, data on GPIO 10 | VERIFIED (user saw the LEDs light on `led 255 0 0`) | Kconfig, store page |
| Buzzer | 1, GPIO 11 | VERIFIED (user heard it) | Kconfig |
| Power | USB-C or 3×AAA holder; **no battery fuel gauge found**, so battery percentage is UNKNOWN | UNKNOWN | Store page |
| Module variant (RAM, PSRAM, flash) | ESP32-S3 rev v0.2, 4 MB quad flash, **no PSRAM** (esptool, MAC c0:4e:30:1a:52:28). Partition table identical to upstream HackGDL 2025; our app lives in the 2 MB `factory` slot at 0x1a0000 | VERIFIED on the board | KiCad schematic |
| Framework | ESP-IDF (built on the Minino platform), FreeRTOS, `espressif/button`, `espressif/led_strip` | VERIFIED | `idf_component.yml`, README |
| Partitions | `nvs` 0x6000, `internal` spiffs 1.5 MB, `factory` app 2 MB | VERIFIED | `partitions.csv` |
| Existing apps | BLE and Wi-Fi tools, a Digital Tamagotchi (TamaLib port) | VERIFIED | README |
| Radios for proximity | BLE scan and ESP-NOW components exist in the upstream firmware | VERIFIED that the components exist; proximity quality unmeasured | `components/ble_scann`, `espnow_conn` |
| Licenses | Hardware CERN-OHL-1.2; **firmware AGPL-3.0** | VERIFIED | Store page, `LICENSE_HARDWARE.md` |

## Consequences for the design

- **Monochrome art.** Every sprite is 32×32, 1 bit ink plus 1 bit mask. Color is a dashboard, simulator and share-card effect only. Eight Genesis items plus four species, eleven expressions, six egg frames and seven effects take 75 sprites, 19.2 KB of data (`tools/gen-sprites.mjs`).
- **RAM budget.** One frame buffer is 1,024 bytes. Layers are composed straight into it, so no combination of accessories is pre-rendered.
- **Text.** The badge font is 5×7 ASCII. Japanese text cannot be drawn on the badge without adding a bitmap font (for example an 8×8 kana font, roughly 8 KB). The dashboard, passport and cards handle Unicode in the browser; the badge defaults to English. Names are restricted to `A-Z a-z 0-9 space _ -` for this reason.
- **Four buttons double as the quest symbols** (`back`, `left`, `middle`, `right`).
- **Proximity** is *discovery only*. The first implementation is presenter-simulated or a simulated device event. BLE/ESP-NOW beacons are a P1 hardware task.
- **Licensing.** The firmware here is original code under Apache-2.0. It does not copy AGPL firmware. Reusing the upstream `oled_driver` would pull the AGPL obligations into the combined binary; decide that before the hardware phase.

## Physical tests

| Test | Status |
|---|---|
| Back up the original firmware | Done: full 4 MB read, verified by a second identical read, sha256 `2be28d7d...0c1`. Restore: `esptool write_flash 0x0 <backup>` |
| Flash a badge | Done, `factory` partition only (bootloader, partition table and NVS untouched). App 918 KB of 2 MB |
| Display controller | SSD1306 at 0x3C answers and draws; orientation upright with `flip=false` (user confirmed) |
| Button, NeoPixel, buzzer GPIOs | Done (see table above) |
| Text rendering and panel geometry | Done: a straight-on photo of the grid test shows straight, parallel lines. The apparent tilt in earlier photos was camera perspective, not a panel or driver problem |
| Awakening sequence | Done on the real badge, triggered by the deployed backend (`/api/admin/devices/{id}/activate`): egg, hatch, greeting, serial number, starter item all appeared in order on screen (LEDs and sound during the real awakening were not separately confirmed; they were confirmed earlier with the local `demo`). The `awakened` flag persisted in NVS |
| Activities from the backend | Done: `START_ACTIVITY` (model-chosen explore, walk) changes expression and motion on the badge. The badge keeps a local table of expression, effect and motion per activity (the command carries only the activity id) |
| Effects (`fx/*`) on a 1-bit panel | Found and fixed on hardware: the 5x5 glyphs are drawn over the white body by the compositor and are invisible. The firmware now draws them 2x beside the creature. The web renderer is unchanged. Confirmed visible by the user |
| Wi-Fi, HTTPS polling, reconnect | Done against the deployed API Gateway through an iPhone hotspot (2.4 GHz, "Maximize compatibility" on): connect, TLS validated with the cert bundle, state sync, command poll, ack. Reconnect after the hotspot was switched off and on worked. Each poll opens a new TLS connection, about 2.2 s per cycle (not optimized) |
| Runner game on the badge | Played by the user on the real badge after the cloud deploy: connects, loads the model-made world and runs. The user reached screen 3 of 5 in the first session. Not yet measured: sustained frame rate, input latency; screens 4 and 5 not yet played. Without Wi-Fi the user confirmed that the game still opens and plays (after a world was loaded in the same boot) and that the main screen keeps animating. Difficulty feedback: screen 3 was doable, screen 4 was hard |
| Take off an outfit from the badge | Confirmed by the user |
| Dance across the whole screen | Confirmed by the user |
| Frame rate and refresh benchmark | Pending (10 fps is a design target, not a measurement) |
| Synchronized celebration across two badges | Not tested on hardware (one physical badge). Only the server side was tested with a virtual second badge |
| BLE proximity | Pending |
