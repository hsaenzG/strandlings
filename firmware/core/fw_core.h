/* Strandlings firmware core: portable C, no ESP-IDF dependency, runs on the host for tests.
 * Mirrors crates/strandlings-core (render.rs, sched.rs) and web/lib/{sprites,anim}.js.
 * Target panel (docs/hardware.md): SSD1306 128x64 monochrome, page-addressed frame buffer. */
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "assets_gen.h"

#define FW_OLED_W 128
#define FW_OLED_H 64
#define FW_FB_BYTES (FW_OLED_W * FW_OLED_H / 8) /* 1024 */
#define FW_MAX_LAYERS 12

typedef struct {
    const fw_sprite_t *sprite;
    int dx, dy;
} fw_layer_t;

/* ---- sprite compositor ---- */
const fw_sprite_t *fw_find(const char *name);
int fw_slot_of_item(const char *item_id); /* -1 if unknown */

/* outfit[slot] = item id or NULL. prop/fx may be NULL. Layer order matches Rust `compose`. */
int fw_compose(const char *species, const char *const outfit[FW_SLOT_COUNT], int frame, const char *expression,
               const char *prop, const char *fx, fw_layer_t out[FW_MAX_LAYERS]);

/* Draws layers into an SSD1306 page buffer (fb must hold FW_FB_BYTES). ink sets, opaque-off clears. */
void fw_blit(uint8_t *fb, const fw_layer_t *layers, int n, int x, int y);

/* ---- local autonomy (works with no network and no model) ---- */
typedef struct {
    uint32_t local_min_s, local_max_s;
    uint8_t jitter_pct;     /* 0..50 */
    uint8_t frequency;      /* 0 low, 1 normal, 2 high */
    uint32_t dim_after_s, sleep_after_s;
    uint8_t low_battery_pct;
} fw_policy_t;

void fw_policy_default(fw_policy_t *p);
uint32_t fw_local_delay_s(const fw_policy_t *p, uint64_t seed);

typedef enum { FW_POWER_ACTIVE, FW_POWER_DIM, FW_POWER_OFF } fw_power_t;
fw_power_t fw_power_state(const fw_policy_t *p, uint32_t idle_s, int battery_pct /* -1 unknown */);

/* Weighted pick over activity ids. weights[i] is the personality weight, eligible[i] gates it. */
int fw_pick_weighted(const uint8_t *weights, const bool *eligible, int n, uint64_t seed);

/* ---- awakening sequence (egg, movement, cracking, emergence, expression, greeting, serial, accessory) ---- */
typedef enum { FW_AW_EGG, FW_AW_MOVEMENT, FW_AW_CRACKING, FW_AW_EMERGENCE, FW_AW_EXPRESSION, FW_AW_GREETING, FW_AW_SERIAL, FW_AW_ACCESSORY, FW_AW_DONE } fw_aw_stage_t;
#define FW_AWAKENING_MS 21000
fw_aw_stage_t fw_awakening_stage(uint32_t ms);
const char *fw_egg_sprite(uint32_t ms);

/* The awakening must run exactly once per creature; this is the persisted flag logic. */
bool fw_should_play_awakening(bool awakened_flag_in_nvs, bool backend_requests_awakening);
