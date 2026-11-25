# ESP-IDF component for the Strandlings app. NOT BUILT OR FLASHED YET: no ESP-IDF toolchain was used
# and no physical badge was connected. See docs/firmware-setup.md for the verification checklist.
idf_component_register(
    SRCS "strandlings_main.c" "../core/fw_core.c" "../core/assets_gen.c"
    INCLUDE_DIRS "../core"
    REQUIRES nvs_flash esp_http_client esp_wifi esp_event driver
)
