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
| I²C pins | SDA = GPIO 8, SCL = GPIO 9 | HYPOTHESIS (Kconfig defaults, not checked against the schematic net names) | `Kconfig.projbuild` |
| Buttons | 4: BACK 5, LEFT 17, MIDDLE 18, RIGHT 12 | HYPOTHESIS (Kconfig defaults) | `Kconfig.projbuild` |
| NeoPixel | 3 LEDs, data on GPIO 10 | HYPOTHESIS for the pin, VERIFIED for the count | Kconfig, store page |
| Buzzer | 1, GPIO 11 | HYPOTHESIS for the pin | Kconfig |
| Power | USB-C or 3×AAA holder; **no battery fuel gauge found**, so battery percentage is UNKNOWN | UNKNOWN | Store page |
| Module variant (RAM, PSRAM, flash) | Schematic shows both `ESP32-S3-WROOM-1U-N16` and `ESP32-S3-WROOM-1-N4` as values. PSRAM: none listed | UNKNOWN: do not assume PSRAM | KiCad schematic |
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
| Flash a badge | **Pending, needs your approval before connecting or flashing a device** |
| Confirm display controller and offsets | Pending |
| Confirm button, NeoPixel, buzzer GPIOs | Pending |
| Frame rate and refresh benchmark | Pending (the simulator's 10 fps is a design target, not a measurement) |
| Wi-Fi provisioning and reconnect | Pending |
| BLE proximity | Pending |
