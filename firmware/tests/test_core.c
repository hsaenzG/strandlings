/* Host tests for the firmware core. Build and run: `make -C firmware test` (no ESP-IDF needed). */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../core/fw_core.h"
#include "../core/fw_runner.h"
#include "../core/fw_text.h"
#include "../core/kana_font.h"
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


/* Replays the Rust solver's input traces through the C physics: both must clear every screen, and doing nothing must die. */
static void test_runner_golden(void) {
    FILE *f = fopen("tests/runner_golden.txt", "r");
    CHECK(f != NULL, "missing tests/runner_golden.txt (run `cargo test -p strandlings-core --test runner` first)");
    if (!f) return;
    static fwr_level_t lv;
    static int presses[400];
    int screens = 0;
    char word[16];
    while (fscanf(f, "%15s", word) == 1) {
        int frames = 0, np = 0, nobs = 0;
        CHECK(strcmp(word, "level") == 0, "expected `level`, got %s", word);
        CHECK(fscanf(f, "%d %d %d", &lv.speed8, &lv.length_px, &nobs) == 3, "level header");
        CHECK(nobs <= FWR_MAX_OBS, "obstacle count %d exceeds the firmware limit %d", nobs, FWR_MAX_OBS);
        lv.n = nobs;
        CHECK(fscanf(f, "%15s", word) == 1 && strcmp(word, "obs") == 0, "expected obs");
        for (int i = 0; i < nobs; i++) {
            int x, k;
            CHECK(fscanf(f, "%d,%d", &x, &k) == 2, "obstacle %d", i);
            lv.obs[i].x = (int16_t)x;
            lv.obs[i].kind = (uint8_t)k;
        }
        CHECK(fscanf(f, "%15s", word) == 1 && strcmp(word, "presses") == 0, "expected presses");
        /* the presses line ends at a newline; read numbers until the next keyword */
        long pos;
        for (;;) {
            pos = ftell(f);
            int v;
            if (fscanf(f, "%d", &v) == 1) { if (np < 400) presses[np++] = v; } else break;
        }
        fseek(f, pos, SEEK_SET);
        CHECK(fscanf(f, "%15s", word) == 1 && strcmp(word, "frames") == 0, "expected frames");
        CHECK(fscanf(f, "%d", &frames) == 1, "frames value");
        CHECK(frames == fwr_frames(&lv), "frame count: rust %d, c %d", frames, fwr_frames(&lv));

        fwr_sim_t s;
        fwr_reset(&s);
        int pi = 0;
        fwr_outcome_t out = FWR_RUNNING;
        while (out == FWR_RUNNING && s.frame < frames + 400) {
            const bool jump = pi < np && presses[pi] == s.frame;
            if (jump) pi++;
            out = fwr_step(&s, jump, &lv);
        }
        CHECK(out == FWR_CLEARED, "screen %d: replay of the Rust trace ended %d at frame %d (want cleared)", screens + 1, (int)out, s.frame);
        CHECK(s.frame == frames, "screen %d cleared at frame %d, rust says %d", screens + 1, s.frame, frames);

        fwr_reset(&s);
        out = FWR_RUNNING;
        while (out == FWR_RUNNING && s.frame < frames + 400) out = fwr_step(&s, false, &lv);
        CHECK(out == FWR_DEAD, "screen %d: doing nothing must die", screens + 1);
        screens++;
    }
    fclose(f);
    CHECK(screens == FWR_LEVELS, "golden file has %d screens, want %d", screens, FWR_LEVELS);
    printf("runner: %d screens replayed from the Rust solver traces\n", screens);
}

static void test_text(void) {
    const char *s = "ab";
    CHECK(fwt_next(&s) == 'a' && fwt_next(&s) == 'b' && fwt_next(&s) == 0, "ascii decode");
    const char *jp = "\xE3\x81\x82"; /* あ */
    CHECK(fwt_next(&jp) == 0x3042 && *jp == 0, "3-byte decode");
    const char *bad = "\xE3\x81"; /* truncated */
    CHECK(fwt_next(&bad) == 0xFFFD, "truncated sequence is replaced, not read past the end");
    CHECK(fwt_kana(0x3042) != NULL && fwt_kana(0x30AB) != NULL && fwt_kana(0x30FC) != NULL, "あ カ ー exist");
    CHECK(fwt_kana(0x6F22) == NULL && fwt_kana('A') == NULL, "kanji and ASCII are not in the kana table");
    for (int i = 1; i < KANA_COUNT; i++) CHECK(KANA_CP[i - 1] < KANA_CP[i], "kana table must be sorted for the binary search (index %d)", i);
    CHECK(fwt_advance('A') == 6 && fwt_advance(0x3042) == 8 && fwt_advance(0x6F22) == 6, "advances");
    CHECK(fwt_width("\xE3\x81\xBC\xE3\x81\x8F\xE3\x81\xAF" "Byte") == 3 * 8 + 4 * 6, "width of ぼくはByte"); /* ぼ く は */
    CHECK(fwt_width("") == 0, "empty width");
    CHECK(fwt_fit("abc def", 5 * 6) == 3, "break at the space");
    CHECK(fwt_fit("abc", 100) == 3, "fits entirely");
    CHECK(fwt_fit("abcdefgh", 6 * 6) == 6, "no space: break inside the word");
    CHECK(fwt_fit("abc", 3) == 1, "always makes progress");
    const char *kana10 = "\xE3\x81\x82\xE3\x81\x82\xE3\x81\x82\xE3\x81\x82\xE3\x81\x82\xE3\x81\x82\xE3\x81\x82\xE3\x81\x82\xE3\x81\x82\xE3\x81\x82";
    CHECK(fwt_fit(kana10, 64) == 8 * 3, "eight kana fit in 64 px, cut on a character boundary");
    printf("text: utf-8, widths and line breaking checked\n");
}

int main(void) {
    test_golden_frames();
    test_runner_golden();
    test_text();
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
