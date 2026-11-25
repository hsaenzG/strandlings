#include "fw_core.h"

#include <stdio.h>
#include <string.h>

const fw_sprite_t *fw_find(const char *name) {
    for (int i = 0; i < FW_SPRITE_COUNT; i++)
        if (strcmp(FW_SPRITES[i].name, name) == 0) return &FW_SPRITES[i];
    return NULL;
}


/* Item id -> slot, from the sprite table prefix. The catalog on the backend is the authority; the badge
 * only needs to know where to anchor a sprite it was told to draw. */
static const struct { const char *id; int slot; } ITEM_SLOTS[] = {
    {"genesis-crown", FW_SLOT_HEAD}, {"space-explorer-helmet", FW_SLOT_HEAD}, {"cloud-developer-hoodie", FW_SLOT_TORSO},
    {"las-vegas-sunglasses", FW_SLOT_FACE}, {"neon-headphones", FW_SLOT_EARS}, {"agent-builder-backpack", FW_SLOT_BACK},
    {"golden-bow-tie", FW_SLOT_NECK}, {"genesis-commemorative-badge", FW_SLOT_CHEST},
};

int fw_slot_of_item(const char *item_id) {
    for (size_t i = 0; i < sizeof ITEM_SLOTS / sizeof ITEM_SLOTS[0]; i++)
        if (strcmp(ITEM_SLOTS[i].id, item_id) == 0) return ITEM_SLOTS[i].slot;
    return -1;
}

static const fw_species_t *species_of(const char *name) {
    for (int i = 0; i < FW_SPECIES_COUNT; i++)
        if (strcmp(FW_SPECIES[i].name, name) == 0) return &FW_SPECIES[i];
    return NULL;
}

static int push(fw_layer_t *out, int n, const char *name, int dx, int dy) {
    const fw_sprite_t *s = fw_find(name);
    if (!s || n >= FW_MAX_LAYERS) return n; /* unknown asset ids are ignored, never a crash */
    out[n].sprite = s;
    out[n].dx = dx;
    out[n].dy = dy;
    return n + 1;
}

int fw_compose(const char *species, const char *const outfit[FW_SLOT_COUNT], int frame, const char *expression,
               const char *prop, const char *fx, fw_layer_t out[FW_MAX_LAYERS]) {
    const fw_species_t *sp = species_of(species);
    if (!sp) return 0;
    const int f = (frame & 1);
    const int fx0 = FW_FRAME_OFFSET[f][0], fy0 = FW_FRAME_OFFSET[f][1];
    char name[96];
    int n = 0;
#define ITEM(slot)                                                                                              \
    do {                                                                                                         \
        if (outfit && outfit[slot]) {                                                                            \
            snprintf(name, sizeof name, "item/%s", outfit[slot]);                                                \
            n = push(out, n, name, fx0 + sp->anchor[slot][0], fy0 + sp->anchor[slot][1]);                        \
        }                                                                                                        \
    } while (0)
    ITEM(FW_SLOT_BACK);
    snprintf(name, sizeof name, "body/%s/%c", species, f ? 'b' : 'a');
    n = push(out, n, name, fx0, fy0);
    ITEM(FW_SLOT_TORSO);
    ITEM(FW_SLOT_NECK);
    ITEM(FW_SLOT_CHEST);
    snprintf(name, sizeof name, "face/%s/%s", species, expression);
    n = push(out, n, name, fx0, fy0);
    ITEM(FW_SLOT_FACE);
    ITEM(FW_SLOT_EARS);
    if (prop) {
        snprintf(name, sizeof name, "item/%s", prop);
        n = push(out, n, name, fx0 + sp->anchor[FW_SLOT_HEAD][0], fy0 + sp->anchor[FW_SLOT_HEAD][1]);
    } else {
        ITEM(FW_SLOT_HEAD);
    }
    if (fx) {
        snprintf(name, sizeof name, "fx/%s", fx);
        n = push(out, n, name, 24 + fx0, 2 + fy0);
    }
#undef ITEM
    return n;
}

void fw_blit(uint8_t *fb, const fw_layer_t *layers, int n, int x, int y) {
    for (int k = 0; k < n; k++) {
        const fw_sprite_t *s = layers[k].sprite;
        for (int j = 0; j < FW_SPRITE_SIZE; j++) {
            const int py = y + layers[k].dy + j;
            if (py < 0 || py >= FW_OLED_H) continue;
            for (int i = 0; i < FW_SPRITE_SIZE; i++) {
                const int px = x + layers[k].dx + i;
                if (px < 0 || px >= FW_OLED_W) continue;
                const int byte = j * 4 + (i >> 3), bit = 7 - (i & 7);
                if (!((s->mask[byte] >> bit) & 1)) continue;
                uint8_t *dst = &fb[(py >> 3) * FW_OLED_W + px];
                const uint8_t m = (uint8_t)(1u << (py & 7));
                if ((s->ink[byte] >> bit) & 1) *dst |= m; else *dst &= (uint8_t)~m;
            }
        }
    }
}

/* ---- autonomy ---- */

void fw_policy_default(fw_policy_t *p) {
    p->local_min_s = 15; p->local_max_s = 45; p->jitter_pct = 20; p->frequency = 1;
    p->dim_after_s = 60; p->sleep_after_s = 180; p->low_battery_pct = 20;
}

uint32_t fw_local_delay_s(const fw_policy_t *p, uint64_t seed) {
    const uint64_t span = (p->local_max_s > p->local_min_s ? p->local_max_s - p->local_min_s : 0) + 1;
    uint64_t base = p->local_min_s + (seed % span);
    if (p->frequency == 0) base *= 2; else if (p->frequency == 2) base /= 2;
    const int64_t j = p->jitter_pct;
    const int64_t delta = (int64_t)((seed >> 17) % (uint64_t)(2 * j + 1)) - j;
    int64_t v = (int64_t)base * (100 + delta) / 100;
    return v < 3 ? 3u : (uint32_t)v;
}

fw_power_t fw_power_state(const fw_policy_t *p, uint32_t idle_s, int battery_pct) {
    const bool low = battery_pct >= 0 && battery_pct <= p->low_battery_pct;
    const uint32_t dim = low ? p->dim_after_s / 2 : p->dim_after_s;
    const uint32_t off = low ? p->sleep_after_s / 2 : p->sleep_after_s;
    if (idle_s >= off) return FW_POWER_OFF;
    if (idle_s >= dim) return FW_POWER_DIM;
    return FW_POWER_ACTIVE;
}

int fw_pick_weighted(const uint8_t *weights, const bool *eligible, int n, uint64_t seed) {
    uint32_t total = 0;
    for (int i = 0; i < n; i++) if (eligible[i]) total += weights[i] ? weights[i] : 1;
    if (!total) return -1;
    uint32_t roll = (uint32_t)(seed % total);
    for (int i = 0; i < n; i++) {
        if (!eligible[i]) continue;
        const uint32_t w = weights[i] ? weights[i] : 1;
        if (roll < w) return i;
        roll -= w;
    }
    return -1;
}

/* ---- awakening ---- */

fw_aw_stage_t fw_awakening_stage(uint32_t ms) {
    static const uint32_t END[] = {2000, 4200, 7200, 9000, 11000, 15000, 17500, 21000};
    for (int i = 0; i < 8; i++) if (ms < END[i]) return (fw_aw_stage_t)i;
    return FW_AW_DONE;
}

const char *fw_egg_sprite(uint32_t ms) {
    if (ms < 2000) return ms % 1000 < 500 ? "egg/egg-0" : "egg/egg-wobble-l";
    if (ms < 4200) return (ms / 140) % 2 ? "egg/egg-wobble-l" : "egg/egg-wobble-r";
    if (ms < 5200) return "egg/egg-crack-1";
    if (ms < 6200) return "egg/egg-crack-2";
    return "egg/egg-crack-3";
}

bool fw_should_play_awakening(bool awakened_flag_in_nvs, bool backend_requests_awakening) {
    /* NVS is the local source of truth: once set, only an authorized demo reset (which clears it) replays the sequence. */
    return !awakened_flag_in_nvs && backend_requests_awakening;
}
