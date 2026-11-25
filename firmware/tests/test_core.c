/* Host tests for the firmware core. Build and run: `make -C firmware test` (no ESP-IDF needed). */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../core/fw_core.h"
#include "golden_cases.h"

static int failures = 0;
#define CHECK(cond, ...)                                  \
    do {                                                  \
        if (!(cond)) {                                    \
            failures++;                                   \
            printf("FAIL %s:%d ", __FILE__, __LINE__);    \
            printf(__VA_ARGS__);                          \
            printf("\n");                                 \
        }                                                 \
    } while (0)

static void test_golden_frames(void) {
    for (size_t i = 0; i < GOLDEN_COUNT; i++) {
        const golden_case_t *g = &GOLDEN_CASES[i];
        fw_layer_t layers[FW_MAX_LAYERS];
        const char *outfit[FW_SLOT_COUNT];
        for (int s = 0; s < FW_SLOT_COUNT; s++) outfit[s] = g->outfit[s];
        const int n = fw_compose(g->species, outfit, g->frame, g->expr, g->prop, g->fx, layers);
        uint8_t fb[FW_FB_BYTES] = {0};
        fw_blit(fb, layers, n, g->x, g->y);

        char path[256];
        snprintf(path, sizeof path, "tests/%s", g->file);
        FILE *f = fopen(path, "rb");
        CHECK(f != NULL, "missing golden file %s (run `cargo test -p strandlings-core` first)", path);
        if (!f) continue;
        uint8_t want[FW_FB_BYTES];
        const size_t got = fread(want, 1, sizeof want, f);
        fclose(f);
        CHECK(got == FW_FB_BYTES, "%s is %zu bytes", g->file, got);
        CHECK(memcmp(fb, want, FW_FB_BYTES) == 0, "golden frame %zu (%s) differs from the Rust compositor", i, g->species);
    }
    printf("golden frames: %zu compared byte for byte with the Rust compositor\n", (size_t)GOLDEN_COUNT);
}

static void test_unknown_assets_never_crash(void) {
    fw_layer_t layers[FW_MAX_LAYERS];
    const char *outfit[FW_SLOT_COUNT] = {"does-not-exist", NULL, NULL, NULL, NULL, NULL, NULL};
    CHECK(fw_compose("dragon", outfit, 0, "happy", NULL, NULL, layers) == 0, "unknown species yields no layers");
    int n = fw_compose("frog", outfit, 0, "not-an-expression", NULL, NULL, layers);
    CHECK(n == 1, "unknown item and expression are skipped (got %d layers)", n);
    uint8_t fb[FW_FB_BYTES] = {0};
    fw_blit(fb, layers, n, -100, -100); /* fully off screen */
    fw_blit(fb, layers, n, 500, 500);
    for (int i = 0; i < FW_FB_BYTES; i++) CHECK(fb[i] == 0, "off-screen blit must not touch the buffer");
}

static void test_delay_and_power(void) {
    fw_policy_t p;
    fw_policy_default(&p);
    p.jitter_pct = 0;
    for (uint64_t seed = 0; seed < 500; seed++) {
        const uint32_t d = fw_local_delay_s(&p, seed * 2654435761ULL);
        CHECK(d >= 15 && d <= 45, "delay %u out of range", d);
    }
    p.frequency = 2;
    CHECK(fw_local_delay_s(&p, 7) <= 23, "high frequency halves the delay");
    p.frequency = 0;
    CHECK(fw_local_delay_s(&p, 7) >= 30, "low frequency doubles the delay");
    p.frequency = 1;
    p.jitter_pct = 20;
    for (uint64_t seed = 0; seed < 500; seed++) {
        const uint32_t d = fw_local_delay_s(&p, seed * 0x9E3779B97F4A7C15ULL);
        CHECK(d >= 12 && d <= 54, "jittered delay %u out of range", d);
    }
    CHECK(fw_power_state(&p, 10, 90) == FW_POWER_ACTIVE, "active");
    CHECK(fw_power_state(&p, 61, 90) == FW_POWER_DIM, "dim after 60 s");
    CHECK(fw_power_state(&p, 181, 90) == FW_POWER_OFF, "screen off after 180 s");
    CHECK(fw_power_state(&p, 31, 10) == FW_POWER_DIM, "low battery dims sooner");
    CHECK(fw_power_state(&p, 91, 10) == FW_POWER_OFF, "low battery sleeps sooner");
    CHECK(fw_power_state(&p, 31, -1) == FW_POWER_ACTIVE, "unknown battery is treated as healthy");
}

static void test_weighted_pick(void) {
    const uint8_t w[3] = {1, 0, 8};
    const bool el[3] = {true, true, false};
    for (uint64_t s = 0; s < 100; s++) {
        const int k = fw_pick_weighted(w, el, 3, s);
        CHECK(k == 0 || k == 1, "ineligible activity %d must never be picked", k);
    }
    const bool none[3] = {false, false, false};
    CHECK(fw_pick_weighted(w, none, 3, 1) == -1, "nothing eligible");
}

static void test_awakening(void) {
    CHECK(fw_awakening_stage(0) == FW_AW_EGG, "starts with the egg");
    CHECK(fw_awakening_stage(3000) == FW_AW_MOVEMENT, "movement inside the egg");
    CHECK(fw_awakening_stage(5000) == FW_AW_CRACKING, "cracking");
    CHECK(fw_awakening_stage(8000) == FW_AW_EMERGENCE, "emergence");
    CHECK(fw_awakening_stage(10000) == FW_AW_EXPRESSION, "first expression");
    CHECK(fw_awakening_stage(12000) == FW_AW_GREETING, "greeting");
    CHECK(fw_awakening_stage(16000) == FW_AW_SERIAL, "serial number");
    CHECK(fw_awakening_stage(19000) == FW_AW_ACCESSORY, "accessory reveal");
    CHECK(fw_awakening_stage(FW_AWAKENING_MS) == FW_AW_DONE, "done");
    CHECK(fw_find(fw_egg_sprite(5500)) != NULL && fw_find(fw_egg_sprite(100)) != NULL, "egg sprites exist");
    CHECK(fw_should_play_awakening(false, true), "first activation plays");
    CHECK(!fw_should_play_awakening(true, true), "never repeats once the NVS flag is set");
    CHECK(!fw_should_play_awakening(false, false), "no backend request, no sequence");
}

static void test_assets_fit_the_budget(void) {
    CHECK(sizeof(FW_SPRITES) <= 64 * 1024, "sprite flash budget (%zu bytes)", sizeof(FW_SPRITES));
    CHECK(fw_slot_of_item("genesis-crown") == FW_SLOT_HEAD && fw_slot_of_item("golden-bow-tie") == FW_SLOT_NECK, "slot lookup");
    CHECK(fw_slot_of_item("nope") == -1, "unknown item");
    printf("sprite table: %d sprites, %zu bytes flash, framebuffer %d bytes RAM\n", FW_SPRITE_COUNT, sizeof(FW_SPRITES), FW_FB_BYTES);
}

int main(void) {
    test_golden_frames();
    test_unknown_assets_never_crash();
    test_delay_and_power();
    test_weighted_pick();
    test_awakening();
    test_assets_fit_the_budget();
    if (failures) {
        printf("%d check(s) failed\n", failures);
        return 1;
    }
    printf("firmware core: all checks passed\n");
    return 0;
}
