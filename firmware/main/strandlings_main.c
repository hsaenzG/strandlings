/* Strandlings badge app: reference glue between the portable core (../core) and ESP-IDF.
 * STATUS: written against the ESP-IDF API but NOT compiled or flashed. Pin numbers are the
 * Kconfig defaults of the official badge-hackgdl-2025 firmware (docs/hardware.md) and must be
 * checked against the schematic before the first flash.
 *
 * Tasks:  render (10 fps, never blocks on the network) | net (polls /commands, posts events) | input (debounced buttons)
 * Rule:   a frame is always drawn from local state; a slow or missing backend can never freeze the display. */
#include <stdio.h>
#include <string.h>

#include "esp_log.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "nvs.h"
#include "nvs_flash.h"

#include "fw_core.h"

static const char *TAG = "strandlings";

/* Official Kconfig defaults for ESP32-S3: I2C SDA 8, SCL 9, buttons BACK 5 / LEFT 17 / MIDDLE 18 / RIGHT 12,
 * NeoPixel 10, buzzer 11. HYPOTHESIS until confirmed on the board. */

static uint8_t g_fb[FW_FB_BYTES];
static fw_policy_t g_policy;
static bool g_awakened;

static bool nvs_get_awakened(void) {
    nvs_handle_t h;
    uint8_t v = 0;
    if (nvs_open("strandlings", NVS_READONLY, &h) == ESP_OK) {
        nvs_get_u8(h, "awakened", &v);
        nvs_close(h);
    }
    return v != 0;
}

static void render_task(void *arg) {
    (void)arg;
    const uint32_t t0_ms = (uint32_t)(xTaskGetTickCount() * portTICK_PERIOD_MS);
    for (;;) {
        const uint32_t now_ms = (uint32_t)(xTaskGetTickCount() * portTICK_PERIOD_MS);
        memset(g_fb, 0, sizeof g_fb);
        if (!g_awakened) {
            const fw_layer_t egg = {fw_find(fw_egg_sprite(now_ms - t0_ms)), 0, 0};
            if (egg.sprite) fw_blit(g_fb, &egg, 1, 48, 16);
        } else {
            fw_layer_t layers[FW_MAX_LAYERS];
            const char *outfit[FW_SLOT_COUNT] = {0}; /* filled from the outfit cached in NVS */
            const int n = fw_compose("frog", outfit, (int)(now_ms / 900), "neutral", NULL, NULL, layers);
            fw_blit(g_fb, layers, n, 48, 16);
        }
        /* Hardware step still to do: push g_fb to the SSD1306 with the badge's oled_driver_show_buffer(). */
        vTaskDelay(pdMS_TO_TICKS(100));
    }
}

void app_main(void) {
    ESP_ERROR_CHECK(nvs_flash_init());
    fw_policy_default(&g_policy);
    g_awakened = nvs_get_awakened();
    ESP_LOGI(TAG, "awakened=%d (the sequence plays only when 0 and the backend asks for it)", g_awakened);
    xTaskCreate(render_task, "render", 4096, NULL, 5, NULL);
    /* net_task / input_task: see docs/firmware-setup.md for the protocol they implement. */
}
