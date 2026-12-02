/* Strandlings badge app (HackGDL 2025, ESP32-S3, SSD1306 128x64).
 * Rule: every frame is drawn from local state. A slow or missing backend can never freeze the display.
 * Pins verified on this badge: I2C SDA 8 / SCL 9 (OLED 0x3C), buttons BACK 5 / LEFT 17 / MIDDLE 18 / RIGHT 12.
 * NeoPixel (GPIO10) and buzzer (GPIO11) are upstream defaults, tested with the `led` / `beep` console commands. */
#include <ctype.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "cJSON.h"
#include "cfg.h"
#include "driver/gpio.h"
#include "driver/i2c_master.h"
#include "driver/ledc.h"
#include "driver/usb_serial_jtag.h"
#include "esp_log.h"
#include "esp_random.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "font5x7.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/semphr.h"
#include "freertos/task.h"
#include "fw_core.h"
#include "fw_runner.h"
#include "fw_text.h"
#include "led_strip.h"
#include "net.h"
#include "nvs_flash.h"
#include "oled.h"

static const char *TAG = "strandlings";
#define PIN_SDA 8
#define PIN_SCL 9
#define OLED_ADDR 0x3C
#define PIN_LED 10
#define PIN_BUZZ 11
enum { B_BACK, B_LEFT, B_MIDDLE, B_RIGHT, B_COUNT };
static const char *BNAME[B_COUNT] = {"BACK", "LEFT", "MIDDLE", "RIGHT"};
static const int BPIN[B_COUNT] = {5, 17, 18, 12};
static const char *SLOTS[FW_SLOT_COUNT] = {"head", "face", "ears", "torso", "neck", "chest", "back"};

static uint32_t now_ms(void) { return (uint32_t)(esp_timer_get_time() / 1000); }

/* ---------------- shared state (guarded by g_mx) ---------------- */
static SemaphoreHandle_t g_mx;
static char g_species[16];
static char g_outfit[FW_SLOT_COUNT][40];
static char g_expr[16] = "neutral";
static uint32_t g_expr_until;
static char g_msg[160];
static uint32_t g_msg_until;
static char g_act[24], g_prop[40];
static uint32_t g_act_start, g_act_end;
static uint32_t g_cel_end;
static uint8_t g_led_r, g_led_g, g_led_b, g_led_pat; /* override: 0 off 1 solid 2 pulse 3 rainbow */
static uint32_t g_led_until;
static uint8_t g_base_r = 40, g_base_g = 80, g_base_b = 40;
static int64_t g_off_ms; /* server_time - local millis */
static fw_policy_t g_pol;
static bool g_quiet;
static uint32_t g_last_input;
static volatile fw_power_t g_power = FW_POWER_ACTIVE;
static bool g_awakened;
static bool g_aw_active;
static uint32_t g_aw_start;
static char g_aw_greeting[200], g_aw_serial[32], g_aw_starter[40], g_aw_species[16], g_aw_expr[16];
static bool g_demo_mode;
static int g_text_test; /* 0 off, 1 text, 2 grid */
static QueueHandle_t g_btnq, g_soundq;
static led_strip_handle_t g_strip;
static uint8_t g_fb[FW_FB_BYTES];
static bool g_oled_ok;

/* ---- on-device UI state (guarded by g_mx) ---- */
typedef enum { UI_HOME, UI_MENU, UI_OUTFIT, UI_QUESTS, UI_QUEST, UI_FRIENDS, UI_ME, UI_GAME } ui_t;
typedef struct { int btn; bool lng; } btn_ev_t;
typedef enum { R_REFRESH, R_EQUIP, R_DECIDE, R_SUBMIT, R_TAP, R_RUNNER_OPEN, R_RUNNER_RESULT, R_UNEQUIP } req_kind_t;
typedef struct { req_kind_t kind; char a[56]; char b[12]; int n; int64_t t; } req_t;
typedef struct {
    char id[56], title[100], tpl[28];
    uint8_t state; /* 0 proposed, 1 active, 2 finished */
    int8_t my_dec; /* -1 none, 1 accepted, 0 declined */
    int next_step, steps, clue_n;
    uint8_t clue_step[8];
    char clue_sym[8][8];
} quest_t;
static ui_t g_ui;
static int g_sel, g_q_sel, g_taps;
static uint32_t g_ui_last, g_refresh_at;
static char g_inv[16][40]; static int g_inv_n;
static char g_friends[8][56]; static int g_fr_n;
static quest_t g_q[4]; static int g_q_n;
static char g_serial[20], g_pers[16];
static int g_prev_slot = -1; static char g_prev_item[40];
static QueueHandle_t g_evq, g_reqq;
static volatile bool g_game_active; /* set while a run is in progress: button presses become jumps */
static volatile int g_jump_req;

#define LOCK() xSemaphoreTake(g_mx, portMAX_DELAY)
#define UNLOCK() xSemaphoreGive(g_mx)

/* ---------------- text ---------------- */
static void put_px(int x, int y) {
    if (x < 0 || x >= FW_OLED_W || y < 0 || y >= FW_OLED_H) return;
    g_fb[(y >> 3) * FW_OLED_W + x] |= (uint8_t)(1u << (y & 7));
}
static void draw_char(int x, int y, char c) {
    if (c < 0x20 || c > 0x7E) c = '?';
    const unsigned char *g = FONT5X7[c - 0x20];
    for (int col = 0; col < 5; col++)
        for (int row = 0; row < 7; row++)
            if (g[col] & (1u << row)) put_px(x + col, y + row);
}
static void draw_kana(int x, int y, const uint8_t *g) {
    for (int r = 0; r < 8; r++)
        for (int c = 0; c < 8; c++)
            if (g[r] & (0x80 >> c)) put_px(x + c, y + r);
}
/* UTF-8 aware. ASCII uses the 5x7 font (6 px), hiragana/katakana the Misaki 8x8 font (8 px), anything else is '?'.
 * `max_cols` is a width budget of max_cols * 6 pixels. Returns the pixels drawn. */
static int draw_text(int x, int y, const char *s, int max_cols) {
    int px = 0;
    const int limit = max_cols * 6;
    const char *p = s;
    for (;;) {
        const char *q = p;
        uint32_t cp = fwt_next(&q);
        if (!cp) break;
        const int adv = fwt_advance(cp);
        if (px + adv > limit) break;
        const uint8_t *k = cp >= 0x80 ? fwt_kana(cp) : NULL;
        if (k) draw_kana(x + px, y, k); else draw_char(x + px, y, cp >= 0x20 && cp <= 0x7E ? (char)cp : '?');
        px += adv;
        p = q;
    }
    return px;
}
static void draw_centered(int y, const char *s) { draw_text((128 - fwt_width(s)) / 2, y, s, 22); }
static void draw_wrapped(int y, const char *s, int cols, int lines) {
    const char *p = s;
    char line[160];
    for (int l = 0; l < lines && *p; l++) {
        int cut = fwt_fit(p, cols * 6);
        if (cut >= (int)sizeof line) cut = (int)sizeof line - 1;
        memcpy(line, p, cut);
        line[cut] = 0;
        draw_centered(y + l * 8, line);
        p += cut;
        while (*p == ' ') p++;
    }
}

/* ---------------- LEDs ---------------- */
static void hsv(int h, uint8_t *r, uint8_t *g, uint8_t *b) {
    int s = (h % 360) / 60, f = ((h % 360) % 60) * 255 / 60;
    uint8_t q = 255 - f;
    switch (s) { case 0: *r = 255; *g = f; *b = 0; break; case 1: *r = q; *g = 255; *b = 0; break; case 2: *r = 0; *g = 255; *b = f; break;
                 case 3: *r = 0; *g = q; *b = 255; break; case 4: *r = f; *g = 0; *b = 255; break; default: *r = 255; *g = 0; *b = q; }
}
static void led_set_all(uint8_t r, uint8_t g, uint8_t b) {
    if (!g_strip) return;
    for (int i = 0; i < 3; i++) led_strip_set_pixel(g_strip, i, r, g, b);
    led_strip_refresh(g_strip);
}
static void led_update(uint32_t t, bool celebrating, bool awakening) {
    uint8_t r = g_base_r, g = g_base_g, b = g_base_b;
    int pat = 2; /* idle: slow pulse of the creature tint */
    if (g_led_until > t) { r = g_led_r; g = g_led_g; b = g_led_b; pat = g_led_pat; }
    else if (celebrating) pat = 3;
    else if (awakening) { r = 255; g = 160; b = 20; pat = 2; }
    if (g_power == FW_POWER_OFF || pat == 0) { led_set_all(0, 0, 0); return; }
    if (pat == 3) hsv((int)(t / 8), &r, &g, &b);
    int lvl = 255;
    if (pat == 2) { int ph = (int)(t % 3000); lvl = 40 + (ph < 1500 ? ph : 3000 - ph) * 215 / 1500; }
    if (g_power == FW_POWER_DIM) lvl /= 4;
    const int cap = 40; /* hard brightness cap: battery and eyes */
    led_set_all((uint8_t)(r * lvl / 255 * cap / 255), (uint8_t)(g * lvl / 255 * cap / 255), (uint8_t)(b * lvl / 255 * cap / 255));
}
static void led_init(void) {
    led_strip_config_t sc = {.strip_gpio_num = PIN_LED, .max_leds = 3, .led_pixel_format = LED_PIXEL_FORMAT_GRB, .led_model = LED_MODEL_WS2812};
    led_strip_rmt_config_t rc = {.clk_src = RMT_CLK_SRC_DEFAULT, .resolution_hz = 10 * 1000 * 1000};
    if (led_strip_new_rmt_device(&sc, &rc, &g_strip) != ESP_OK) { g_strip = NULL; ESP_LOGW(TAG, "NeoPixel init failed"); }
}

/* ---------------- sound ---------------- */
typedef struct { uint16_t hz, ms; } note_t;
static const note_t T_CHIRP[] = {{1800, 50}, {2400, 60}, {0, 0}};
static const note_t T_HELLO[] = {{1200, 80}, {1600, 80}, {2000, 120}, {0, 0}};
static const note_t T_SUCCESS[] = {{1500, 90}, {2000, 90}, {2600, 160}, {0, 0}};
static const note_t T_CELEB[] = {{1500, 80}, {1900, 80}, {2300, 80}, {2800, 80}, {2300, 80}, {2800, 200}, {0, 0}};
static const note_t T_ERROR[] = {{500, 140}, {350, 220}, {0, 0}};
static const note_t T_JUMP[] = {{1700, 25}, {2100, 20}, {0, 0}};
/* Dance riff: C major, 16 notes of 170 ms (about 2.7 s). It loops while the creature dances. */
static const note_t T_DANCE[] = {{1047, 170}, {1319, 170}, {1568, 170}, {1319, 170}, {1047, 170}, {1319, 170}, {1568, 170}, {2093, 170},
                                 {1760, 170}, {1397, 170}, {1760, 170}, {2093, 170}, {1568, 170}, {1319, 170}, {1175, 170}, {1047, 170}, {0, 0}};
#define DANCE_MS 2720
static volatile bool g_snd_abort; /* tells the sound task to drop the sequence it is playing */
static bool g_melody_on;
static uint32_t g_melody_until;
static const note_t *tone_by_name(const char *n) {
    if (!strcmp(n, "hello")) return T_HELLO;
    if (!strcmp(n, "success")) return T_SUCCESS;
    if (!strcmp(n, "celebrate")) return T_CELEB;
    if (!strcmp(n, "error")) return T_ERROR;
    return T_CHIRP;
}
static void play(const note_t *n) { if (!g_quiet) xQueueSend(g_soundq, &n, 0); }
static void sound_task(void *a) {
    (void)a;
    ledc_timer_config_t tc = {.speed_mode = LEDC_LOW_SPEED_MODE, .duty_resolution = LEDC_TIMER_10_BIT, .timer_num = LEDC_TIMER_0, .freq_hz = 2000, .clk_cfg = LEDC_AUTO_CLK};
    ledc_timer_config(&tc);
    ledc_channel_config_t cc = {.gpio_num = PIN_BUZZ, .speed_mode = LEDC_LOW_SPEED_MODE, .channel = LEDC_CHANNEL_0, .timer_sel = LEDC_TIMER_0, .duty = 0, .hpoint = 0};
    ledc_channel_config(&cc);
    for (;;) {
        const note_t *n;
        if (xQueueReceive(g_soundq, &n, portMAX_DELAY) != pdTRUE) continue;
        g_snd_abort = false;
        for (; n->hz && !g_snd_abort; n++) {
            ledc_set_freq(LEDC_LOW_SPEED_MODE, LEDC_TIMER_0, n->hz);
            ledc_set_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0, 200);
            ledc_update_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0);
            vTaskDelay(pdMS_TO_TICKS(n->ms));
        }
        ledc_set_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0, 0);
        ledc_update_duty(LEDC_LOW_SPEED_MODE, LEDC_CHANNEL_0);
    }
}

/* ---------------- state helpers ---------------- */
static uint32_t srv_to_local(double srv) { return (uint32_t)((int64_t)srv - g_off_ms); }

static void set_outfit_slot(const char *slot, const char *item) {
    for (int i = 0; i < FW_SLOT_COUNT; i++)
        if (!strcmp(slot, SLOTS[i])) { if (item && *item) strlcpy(g_outfit[i], item, sizeof g_outfit[i]); else g_outfit[i][0] = 0; }
}
static void load_outfit_json(const char *json) {
    for (int i = 0; i < FW_SLOT_COUNT; i++) g_outfit[i][0] = 0;
    cJSON *o = cJSON_Parse(json);
    if (!o) return;
    cJSON *it;
    cJSON_ArrayForEach(it, o) if (cJSON_IsString(it)) set_outfit_slot(it->string, it->valuestring);
    cJSON_Delete(o);
}
static void save_outfit(void) {
    cJSON *o = cJSON_CreateObject();
    for (int i = 0; i < FW_SLOT_COUNT; i++) if (g_outfit[i][0]) cJSON_AddStringToObject(o, SLOTS[i], g_outfit[i]);
    char *s = cJSON_PrintUnformatted(o);
    if (s) { cfg_set_str("outfit", s); free(s); }
    cJSON_Delete(o);
}
static void parse_tint(const char *hex) {
    if (hex && hex[0] == '#' && strlen(hex) == 7) {
        long v = strtol(hex + 1, NULL, 16);
        g_base_r = (v >> 16) & 255; g_base_g = (v >> 8) & 255; g_base_b = v & 255;
    }
}
static void start_awakening(const char *greeting, const char *serial, const char *starter, const char *species, const char *expr) {
    strlcpy(g_aw_greeting, greeting ? greeting : "", sizeof g_aw_greeting);
    strlcpy(g_aw_serial, serial ? serial : "", sizeof g_aw_serial);
    strlcpy(g_aw_starter, starter ? starter : "", sizeof g_aw_starter);
    strlcpy(g_aw_species, species && fw_find("body/frog/a") ? species : "frog", sizeof g_aw_species);
    strlcpy(g_aw_expr, expr && *expr ? expr : "happy", sizeof g_aw_expr);
    g_aw_start = now_ms();
    g_aw_active = true;
    play(T_HELLO);
}

/* ---------------- command execution ---------------- */
static void exec_action(cJSON *a, uint32_t t) {
    const char *type = cJSON_GetStringValue(cJSON_GetObjectItem(a, "type"));
    if (!type) return;
    if (!strcmp(type, "DISPLAY_EXPRESSION")) {
        const char *e = cJSON_GetStringValue(cJSON_GetObjectItem(a, "expression"));
        if (e) { strlcpy(g_expr, e, sizeof g_expr); g_expr_until = t + 8000; }
    } else if (!strcmp(type, "DISPLAY_MESSAGE")) {
        const char *s = cJSON_GetStringValue(cJSON_GetObjectItem(a, "text"));
        cJSON *d = cJSON_GetObjectItem(a, "duration_ms");
        if (s) { strlcpy(g_msg, s, sizeof g_msg); g_msg_until = t + (d ? (uint32_t)d->valuedouble : 4000); }
    } else if (!strcmp(type, "SET_LED")) {
        const char *p = cJSON_GetStringValue(cJSON_GetObjectItem(a, "pattern"));
        g_led_r = (uint8_t)cJSON_GetObjectItem(a, "r")->valuedouble; g_led_g = (uint8_t)cJSON_GetObjectItem(a, "g")->valuedouble;
        g_led_b = (uint8_t)cJSON_GetObjectItem(a, "b")->valuedouble;
        g_led_pat = !p ? 1 : !strcmp(p, "off") ? 0 : !strcmp(p, "pulse") ? 2 : !strcmp(p, "rainbow") ? 3 : 1;
        g_led_until = t + 15000;
    } else if (!strcmp(type, "PLAY_SOUND")) {
        const char *s = cJSON_GetStringValue(cJSON_GetObjectItem(a, "tone"));
        play(tone_by_name(s ? s : "chirp"));
    } else if (!strcmp(type, "EQUIP_ITEM")) {
        const char *slot = cJSON_GetStringValue(cJSON_GetObjectItem(a, "slot"));
        const char *item = cJSON_GetStringValue(cJSON_GetObjectItem(a, "item_id"));
        if (slot) { set_outfit_slot(slot, item); save_outfit(); }
    } else if (!strcmp(type, "START_ACTIVITY")) {
        const char *n = cJSON_GetStringValue(cJSON_GetObjectItem(a, "activity"));
        const char *p = cJSON_GetStringValue(cJSON_GetObjectItem(a, "prop"));
        cJSON *d = cJSON_GetObjectItem(a, "duration_s"), *sa = cJSON_GetObjectItem(a, "start_at");
        strlcpy(g_act, n ? n : "", sizeof g_act);
        strlcpy(g_prop, p ? p : "", sizeof g_prop);
        g_act_start = sa ? srv_to_local(sa->valuedouble) : t;
        g_act_end = g_act_start + (d ? (uint32_t)(d->valuedouble * 1000) : 5000);
        ESP_LOGI(TAG, "activity %s start_in=%ld ms for %lu ms", g_act, (long)((int32_t)g_act_start - (int32_t)t), (unsigned long)(g_act_end - g_act_start));
    } else if (!strcmp(type, "PLAY_AWAKENING")) {
        if (fw_should_play_awakening(g_awakened, true) && !g_aw_active)
            start_awakening(cJSON_GetStringValue(cJSON_GetObjectItem(a, "greeting")), cJSON_GetStringValue(cJSON_GetObjectItem(a, "serial")),
                            cJSON_GetStringValue(cJSON_GetObjectItem(a, "starter_item")), cJSON_GetStringValue(cJSON_GetObjectItem(a, "species")),
                            cJSON_GetStringValue(cJSON_GetObjectItem(a, "expression")));
    } else if (!strcmp(type, "CELEBRATE")) {
        const char *m = cJSON_GetStringValue(cJSON_GetObjectItem(a, "message"));
        cJSON *d = cJSON_GetObjectItem(a, "duration_ms"), *sa = cJSON_GetObjectItem(a, "start_at");
        uint32_t st = sa ? srv_to_local(sa->valuedouble) : t; /* synchronized start: absolute server time */
        g_cel_end = st + (d ? (uint32_t)d->valuedouble : 5000);
        if (m) { strlcpy(g_msg, m, sizeof g_msg); g_msg_until = g_cel_end; }
        strlcpy(g_expr, "celebrating", sizeof g_expr); g_expr_until = g_cel_end;
        g_ui = UI_HOME; /* a finished quest celebrates on the main screen */
        play(T_CELEB);
    } else if (!strcmp(type, "SET_POLICY")) {
        cJSON *q = cJSON_GetObjectItem(a, "quiet_mode"), *mn = cJSON_GetObjectItem(a, "local_min_s"), *mx = cJSON_GetObjectItem(a, "local_max_s");
        if (cJSON_IsBool(q)) g_quiet = cJSON_IsTrue(q);
        if (mn && mx && mn->valuedouble >= 1 && mx->valuedouble >= mn->valuedouble) { g_pol.local_min_s = (uint32_t)mn->valuedouble; g_pol.local_max_s = (uint32_t)mx->valuedouble; }
    } else {
        ESP_LOGW(TAG, "unknown action %s (acked and skipped)", type);
    }
}

/* Mirrors content/activities.json (expression, fx, motion). The command carries only the activity id. */
typedef struct { const char *id, *expr, *fx; char motion; const char *label; } act_def_t; /* motion: w walk, b bounce, s still */
static const act_def_t ACTS[] = {
    {"idle", "neutral", NULL, 's', "Chilling"}, {"walk", "happy", NULL, 'w', "Out for a walk"}, {"sleep", "sleeping", "zzz", 's', "Zzz... sleeping"},
    {"dance", "excited", "note", 'd', "Dance party!"}, {"explore", "curious", NULL, 'w', "Exploring"}, {"try_on_accessory", "wink", "sparkle", 'b', "Looking good!"},
    {"admire_collectible", "happy", "sparkle", 's', "Admiring a treasure"}, {"wave_at_nearby", "happy", "wave", 'b', "Hello, friend!"},
    {"celebrate", "celebrating", "heart", 'b', "Celebrating!"}, {"remember_encounter", "thinking", "heart", 's', "Remembering"}, {"wait_for_friend", "curious", "exclaim", 's', "Waiting for a friend"},
};
static const act_def_t *act_def(const char *id) {
    for (size_t i = 0; i < sizeof ACTS / sizeof ACTS[0]; i++) if (!strcmp(ACTS[i].id, id)) return &ACTS[i];
    return NULL;
}

/* ---------------- render ---------------- */
static void draw_creature_fx(const char *species, const char *expr, const char *prop, const char *fx, int frame, int x, int y);
static void draw_creature(const char *species, const char *expr, const char *prop, int frame, int x, int y) {
    draw_creature_fx(species, expr, prop, NULL, frame, x, y);
}
static void draw_creature_fx(const char *species, const char *expr, const char *prop, const char *fx, int frame, int x, int y) {
    const char *outfit[FW_SLOT_COUNT];
    for (int i = 0; i < FW_SLOT_COUNT; i++) outfit[i] = g_outfit[i][0] ? g_outfit[i] : NULL;
    if (g_prev_slot >= 0) outfit[g_prev_slot] = g_prev_item; /* outfit screen preview */
    fw_layer_t layers[FW_MAX_LAYERS];
    int n = fw_compose(species, outfit, frame, expr, prop && *prop ? prop : NULL, NULL, layers);
    fw_blit(g_fb, layers, n, x, y);
    /* Effects are 5x5 glyphs. On a 1-bit panel a white glyph over the white body is invisible, so draw them beside the
     * creature at 2x with a small bob (the web/colour renderer keeps the compositor placement). */
    if (fx) {
        char nm[24];
        snprintf(nm, sizeof nm, "fx/%s", fx);
        const fw_sprite_t *sp = fw_find(nm);
        if (sp) {
            const int bob = (frame & 1) ? -2 : 0;
            const int xs[2] = {x + 34, x - 12};
            for (int side = 0; side < 2; side++)
                for (int j = 0; j < 5; j++)
                    for (int i = 0; i < 5; i++)
                        if ((sp->ink[j * 4 + (i >> 3)] >> (7 - (i & 7))) & 1) {
                            const int px = xs[side] + i * 2, py = y + 4 + bob + j * 2 + side * 6;
                            put_px(px, py); put_px(px + 1, py); put_px(px, py + 1); put_px(px + 1, py + 1);
                        }
        }
    }
}

static void finish_awakening(void) {
    g_aw_active = false;
    strlcpy(g_species, g_aw_species, sizeof g_species);
    cfg_set_str("species", g_species);
    if (g_aw_starter[0]) { int s = fw_slot_of_item(g_aw_starter); if (s >= 0) { strlcpy(g_outfit[s], g_aw_starter, sizeof g_outfit[s]); save_outfit(); } }
    if (!g_demo_mode) { g_awakened = true; cfg_set_awakened(true); }
    play(T_SUCCESS); /* demo mode stays on until reboot so the creature remains visible */
}

static void render_ui(uint32_t t);
static void render_frame(uint32_t t) {
    memset(g_fb, 0, sizeof g_fb);
    int frame = (int)(t / 900);
    if (g_text_test == 2) { /* full-width lines at y=0,16,32,48,63 and verticals */
        for (int x = 0; x < 128; x++) for (int y = 0; y < 64; y += 16) put_px(x, y);
        for (int x = 0; x < 128; x++) put_px(x, 63);
        for (int y = 0; y < 64; y++) { put_px(0, y); put_px(127, y); put_px(64, y); }
        return;
    }
    if (g_text_test == 1) { /* console `text`: straight-line check */
        for (int x = 0; x < 128; x += 8) put_px(x, 0);
        for (int r = 0; r < 6; r++) { put_px(0, 10 + r * 9); draw_text(4, 10 + r * 9 - 3, r == 0 ? "ABCDEFGHIJKLMNOPQRSTU" : r == 1 ? "abcdefghijklmnopqrstu" : r == 2 ? "0123456789 !?.,:;-+=/" : r == 3 ? "HHHHHHHHHHHHHHHHHHHHH" : r == 4 ? "llllllllllllllllllllll" : "the quick brown fox 21", 21); }
        return;
    }
    bool celebrating = g_cel_end > t;
    if (g_aw_active) {
        uint32_t ms = t - g_aw_start;
        fw_aw_stage_t st = fw_awakening_stage(ms);
        if (st == FW_AW_DONE) { finish_awakening(); }
        else if (st <= FW_AW_CRACKING) {
            const fw_sprite_t *e = fw_find(fw_egg_sprite(ms));
            fw_layer_t l = {e, 0, 0};
            if (e) fw_blit(g_fb, &l, 1, 48, 12);
            draw_text(34, 52, "something stirs", 16);
        } else {
            const char *sp = g_aw_species;
            if (st == FW_AW_EMERGENCE) draw_creature(sp, "neutral", NULL, frame, 48, 8);
            else if (st == FW_AW_EXPRESSION) draw_creature(sp, g_aw_expr, NULL, frame, 48, 8);
            else if (st == FW_AW_GREETING) { draw_creature(sp, g_aw_expr, NULL, frame, 48, 4); draw_wrapped(40, g_aw_greeting, 21, 3); }
            else if (st == FW_AW_SERIAL) { draw_creature(sp, g_aw_expr, NULL, frame, 48, 4); draw_text(32, 42, "SERIAL NUMBER", 13); draw_text((128 - (int)strlen(g_aw_serial) * 6) / 2, 52, g_aw_serial, 21); }
            else { draw_creature(sp, "wink", g_aw_starter, frame, 48, 4); draw_text(20, 44, "a gift for you", 14); draw_text((128 - (int)strlen(g_aw_starter) * 6) / 2, 54, g_aw_starter, 21); }
        }
    } else if (!g_awakened && !g_demo_mode) {
        fw_layer_t l = {fw_find(fw_egg_sprite(t % FW_AWAKENING_MS)), 0, 0};
        if (l.sprite) fw_blit(g_fb, &l, 1, 48, 10);
        if (!cfg_ready()) { draw_text(10, 46, "serial 115200: help", 21); draw_text(10, 55, "set ssid/api/id/token", 21); }
        else draw_text(net_up() ? 22 : 16, 50, net_up() ? "waiting for hatch" : "connecting wifi...", 21);
    } else if (g_ui != UI_HOME) {
        render_ui(t);
    } else {
        if (g_expr_until && g_expr_until <= t) { strlcpy(g_expr, "neutral", sizeof g_expr); g_expr_until = 0; }
        bool offline = cfg_ready() && !net_up();
        const char *expr = g_expr;
        bool act = g_act_end > t && g_act_start <= t;
        draw_text(0, 0, g_cfg.name[0] ? g_cfg.name : g_species, 16);
        draw_text(128 - 6 * 3, 0, net_up() ? "ON" : (cfg_ready() ? "--" : "OFF"), 3);
        const act_def_t *ad = act ? act_def(g_act) : NULL;
        int cx = 48, cy = 10;
        if (ad && !g_expr_until) expr = ad->expr;
        if (ad && ad->motion == 'w') { int ph = (int)(t % 6000); cx = 48 + (ph < 3000 ? ph : 6000 - ph) / 100 - 15; } /* walks +-15 px */
        if (ad && ad->motion == 'b') cy -= (int)((t / 250) & 1) * 2;
        if (ad && ad->motion == 'd') { /* dance: sweep across the whole 128 px screen and back, hopping to the beat */
            const int period = 4800, ph = (int)(t % period);
            cx = (ph < period / 2 ? ph : period - ph) * 96 / (period / 2);
            static const int HOP[4] = {0, -4, -6, -4};
            cy = 14 + HOP[(t / 120) & 3];
        }
        if (offline && !g_expr_until && !ad) expr = "offline";
        draw_creature_fx(g_species[0] ? g_species : "frog", expr, act ? g_prop : NULL, ad ? ad->fx : NULL, frame, cx, cy);
        if (g_msg_until > t) draw_wrapped(46, g_msg, 21, 2);
        else if (act) draw_centered(56, act_def(g_act) ? act_def(g_act)->label : g_act);
        else if (t - g_last_input < 8000) { draw_text(0, 48, "LEFT dance RIGHT wave", 21); draw_text(0, 56, "MID menu   BACK sleep", 21); }
    }
    led_update(t, celebrating, g_aw_active);
}

/* ---------------- on-device UI ---------------- */
static void ui_header(const char *t);
static void ui_hint(const char *h, uint32_t t);
static void draw_big(int x, int y, const char *s, int sc);
/* ---------------- runner mission: a side-scroller (Geometry Dash style) ---------------- */
#define GY 56 /* screen row of the ground surface */
typedef enum { GS_LOAD, GS_ERR, GS_TITLE, GS_PLAY, GS_DEAD, GS_CLEAR, GS_ALL } gstate_t;
typedef struct { char name[52]; char bg[12]; fwr_level_t lv; } glevel_t;
static glevel_t g_lv[FWR_LEVELS];
static char g_gtitle[76], g_gstory[160], g_gskin[12] = "spikes", g_gground[10] = "flat";
static bool g_cleared[FWR_LEVELS];
static uint8_t g_best[FWR_LEVELS];
static bool g_pack_ok;
static gstate_t g_gs;
static int g_gsel, g_ready, g_jbuf, g_dead_pct;
static fwr_sim_t g_sim;
static uint32_t g_gs_t;
static uint16_t g_av[4][16]; /* 16x16 avatar: run A, run B, jump, dead */
static void push_req(req_kind_t k, const char *a, const char *b, int n, int64_t tt);

static int get_px(int x, int y) { return (g_fb[(y >> 3) * FW_OLED_W + x] >> (y & 7)) & 1; }
static void clr_px(int x, int y) {
    if (x < 0 || x >= FW_OLED_W || y < 0 || y >= FW_OLED_H) return;
    g_fb[(y >> 3) * FW_OLED_W + x] &= (uint8_t)~(1u << (y & 7));
}
static void hl(int x0, int x1, int y) { for (int x = x0; x <= x1; x++) put_px(x, y); }
static void vl(int x, int y0, int y1) { for (int y = y0; y <= y1; y++) put_px(x, y); }
static void box(int x, int y, int w, int h) { hl(x, x + w - 1, y); hl(x, x + w - 1, y + h - 1); vl(x, y, y + h - 1); vl(x + w - 1, y, y + h - 1); }
static void clr_rect(int x, int y, int w, int h) { for (int j = 0; j < h; j++) for (int i = 0; i < w; i++) clr_px(x + i, y + j); }
static uint32_t hsh(uint32_t i) { i *= 2654435761u; i ^= i >> 15; i *= 2246822519u; return i ^ (i >> 13); }
static int posmod(int a, int m) { int r = a % m; return r < 0 ? r + m : r; }
static int tri(int x, int period, int amp) { int p = posmod(x, period), half = period / 2; return (p < half ? p : period - p) * amp / half; }
static const int8_t SIN16[16] = {0, 3, 6, 7, 8, 7, 6, 3, 0, -3, -6, -7, -8, -7, -6, -3};
static void circle(int cx, int cy, int r) {
    int x = r, y = 0, e = 1 - r;
    while (x >= y) {
        put_px(cx + x, cy + y); put_px(cx - x, cy + y); put_px(cx + x, cy - y); put_px(cx - x, cy - y);
        put_px(cx + y, cy + x); put_px(cx - y, cy + x); put_px(cx + y, cy - x); put_px(cx - y, cy - x);
        y++;
        if (e < 0) e += 2 * y + 1; else { x--; e += 2 * (y - x) + 1; }
    }
}

/* Backdrops: sparse on purpose, so obstacles stay readable on a 1-bit panel. `sc` is the world scroll in pixels. */
static void draw_bg(const char *bg, int sc, uint32_t t) {
    if (!strcmp(bg, "stars") || !strcmp(bg, "space")) {
        for (int i = 0; i < 16; i++) {
            if (((t / 300) + (uint32_t)i) % 6 == 0) continue; /* twinkle */
            put_px(posmod((int)(hsh(i) % 190) - sc / 4, 128), 3 + (int)(hsh(i + 99) % 36));
        }
        if (!strcmp(bg, "space")) {
            int cx = 128 + 30 - posmod(sc / 6, 220);
            circle(cx, 22, 9); hl(cx - 14, cx + 14, 23); /* planet with a ring */
        }
    } else if (!strcmp(bg, "clouds")) {
        for (int i = 0; i < 3; i++) {
            int x = posmod(i * 56 + 10 - sc / 3, 160) - 20, y = 8 + (i * 11) % 22;
            circle(x + 6, y + 4, 4); circle(x + 13, y + 3, 5); hl(x, x + 18, y + 8);
        }
    } else if (!strcmp(bg, "mountains")) {
        for (int x = 0; x < 128; x++) {
            int w = x + sc / 3;
            put_px(x, 46 - tri(w, 64, 20) - tri(w * 2 + 17, 40, 4));
        }
    } else if (!strcmp(bg, "city")) {
        int k0 = (sc / 2) / 18;
        for (int j = 0; j < 9; j++) {
            int idx = k0 + j, bx = idx * 18 - sc / 2, h = 14 + (int)(hsh(idx) % 22);
            box(bx, GY - 1 - h, 14, h);
            for (int wy = GY - h + 3; wy < GY - 4; wy += 6) { put_px(bx + 3, wy); put_px(bx + 8, wy); }
        }
    } else if (!strcmp(bg, "forest")) {
        int k0 = (sc / 2) / 20;
        for (int j = 0; j < 8; j++) {
            int idx = k0 + j, bx = idx * 20 - sc / 2, h = 14 + (int)(hsh(idx) % 12);
            for (int r = 0; r < h; r++) { int half = 5 * (h - r) / h; put_px(bx + 6 - half, GY - 1 - r); put_px(bx + 6 + half, GY - 1 - r); }
            hl(bx + 1, bx + 11, GY - 1);
        }
    } else if (!strcmp(bg, "waves")) {
        for (int x = 0; x < 128; x++) {
            put_px(x, 36 + SIN16[posmod(x / 2 + sc / 3, 16)] / 3);
            put_px(x, 46 + SIN16[posmod(x / 2 + sc / 2 + 5, 16)] / 3);
        }
    } else if (!strcmp(bg, "desert")) {
        circle(100, 14, 6);
        for (int x = 0; x < 128; x++) put_px(x, 48 - tri(x + sc / 3, 70, 9));
    }
}

static void draw_ground(const char *style, int sc) {
    hl(0, FW_OLED_W - 1, GY);
    if (!strcmp(style, "dots")) {
        for (int x = 0; x < 128; x++) if (posmod(x + sc, 8) == 0) { put_px(x, GY + 3); put_px(x + 4, GY + 6); }
    } else if (!strcmp(style, "bricks")) {
        hl(0, 127, GY + 3); hl(0, 127, GY + 7);
        for (int x = 0; x < 128; x++) {
            if (posmod(x + sc, 14) == 0) vl(x, GY + 1, GY + 2);
            if (posmod(x + sc + 7, 14) == 0) vl(x, GY + 4, GY + 6);
        }
    } else if (!strcmp(style, "waves")) {
        for (int x = 0; x < 128; x++) put_px(x, GY + 4 + SIN16[posmod(x / 2 + sc / 2, 16)] / 4);
    } else if (!strcmp(style, "grass")) {
        for (int x = 0; x < 128; x++) if (posmod(x + sc, 9) == 0) { put_px(x, GY - 1); put_px(x + 1, GY - 2); put_px(x + 2, GY - 1); }
        hl(0, 127, GY + 4);
    } else { hl(0, 127, GY + 4); }
}

/* One spike-like unit of width 8 and height h, in the obstacle style of the world. */
static void unit(const char *skin, int sx, int h) {
    const int by = GY - 1;
    for (int r = 0; r < h; r++) {
        const int y = by - r;
        if (!strcmp(skin, "cacti")) {
            hl(sx + 3, sx + 4, y);
            if (r >= h / 3 && r <= (2 * h) / 3) put_px(sx, y);
            if (r >= h / 2 && r <= (5 * h) / 6) put_px(sx + 7, y);
            if (r == h / 3) hl(sx, sx + 3, y);
            if (r == h / 2) hl(sx + 4, sx + 7, y);
        } else if (!strcmp(skin, "trees")) {
            if (r < 2) { hl(sx + 3, sx + 4, y); continue; }
            int half = 4 * (h - r) / (h - 2);
            put_px(sx + 4 - half, y); put_px(sx + 3 + half, y);
            if (r == 2) hl(sx, sx + 7, y);
            if (r == h - 1) hl(sx + 3, sx + 4, y);
        } else if (!strcmp(skin, "crystals")) {
            int tt = r < h / 2 ? r : h - 1 - r;
            int half = 1 + 3 * tt / (h / 2);
            hl(sx + 4 - half, sx + 3 + half, y);
            if (tt == h / 4) clr_px(sx + 3, y);
        } else if (!strcmp(skin, "blocks")) {
            if (r == 0 || r == h - 1) hl(sx, sx + 7, y); else { put_px(sx, y); put_px(sx + 7, y); }
            if (r == h / 2) { put_px(sx + 3, y); put_px(sx + 4, y); }
        } else { /* spikes */
            int half = 4 * (h - r) / h;
            if (half < 1) half = 1;
            hl(sx + 4 - half, sx + 3 + half, y);
        }
    }
}

static void blk(const char *skin, int x, int ytop, int w, int h) {
    box(x, ytop, w, h);
    for (int j = 1; j < h - 1; j++)
        for (int i = 1; i < w - 1; i++) {
            bool on;
            if (!strcmp(skin, "cacti")) on = (i % 3 == 1 && j % 3 == 1);
            else if (!strcmp(skin, "trees")) on = (j % 3 == 1);
            else if (!strcmp(skin, "crystals")) on = ((i + j) % 6 == 0 || posmod(i - j, 6) == 0);
            else if (!strcmp(skin, "blocks")) on = true;
            else on = ((i + j) % 4 == 0);
            if (on) put_px(x + i, ytop + j);
        }
}

static void draw_obstacle(int kind, int sx) {
    const char *k = g_gskin;
    switch (kind) {
    case 0: unit(k, sx, 8); break;
    case 1: blk(k, sx, GY - 12, 12, 12); break;
    case 2: unit(k, sx, 16); break;
    case 3: clr_rect(sx, GY, 24, 8); vl(sx, GY, GY + 7); vl(sx + 23, GY, GY + 7); break;
    case 4: unit(k, sx, 8); unit(k, sx + 12, 8); break;
    case 5: blk(k, sx, GY - 32, 12, 8); for (int y = 3; y < GY - 32; y += 2) put_px(sx + 6, y); break;
    case 6: unit(k, sx, 8); unit(k, sx + 13, 8); unit(k, sx + 26, 8); break;
    case 7: blk(k, sx, GY - 20, 12, 20); break;
    default: break;
    }
}

static void draw_avatar(int x, int y, int v) {
    for (int r = 0; r < 16; r++)
        for (int c = 0; c < 16; c++)
            if ((g_av[v][r] >> (15 - c)) & 1) { clr_px(x + c - 1, y + r); clr_px(x + c + 1, y + r); clr_px(x + c, y + r - 1); clr_px(x + c, y + r + 1); }
    for (int r = 0; r < 16; r++)
        for (int c = 0; c < 16; c++)
            if ((g_av[v][r] >> (15 - c)) & 1) put_px(x + c, y + r);
}

/* The avatar is the creature itself, composed with what it is wearing and shrunk to 16x16. */
static void game_make_avatars(void) {
    static uint8_t save[FW_FB_BYTES];
    static const struct { int frame; const char *expr; } V[4] = {{0, "happy"}, {1, "happy"}, {0, "excited"}, {0, "sad"}};
    memcpy(save, g_fb, sizeof save);
    for (int v = 0; v < 4; v++) {
        memset(g_fb, 0, sizeof g_fb);
        draw_creature_fx(g_species[0] ? g_species : "frog", V[v].expr, NULL, NULL, V[v].frame, 0, 0);
        for (int r = 0; r < 16; r++) {
            g_av[v][r] = 0;
            for (int c = 0; c < 16; c++) {
                int n = get_px(2 * c, 2 * r) + get_px(2 * c + 1, 2 * r) + get_px(2 * c, 2 * r + 1) + get_px(2 * c + 1, 2 * r + 1);
                if (n >= 2) g_av[v][r] |= (uint16_t)(1u << (15 - c));
            }
        }
    }
    memcpy(g_fb, save, sizeof save);
}

static int game_unlocked(void) {
    int n = 0;
    while (n < FWR_LEVELS && g_cleared[n]) n++;
    return n < FWR_LEVELS ? n + 1 : FWR_LEVELS;
}

static void game_overlay(const char *big, const char *small_txt) {
    clr_rect(12, 10, 104, 38);
    box(12, 10, 104, 38);
    int n = (int)strlen(big);
    if (n * 12 <= 96) draw_big((128 - n * 12) / 2, 15, big, 2); else draw_centered(18, big);
    draw_centered(35, small_txt);
}

static void game_start_level(void) {
    if (!g_pack_ok) return;
    game_make_avatars();
    fwr_reset(&g_sim);
    g_ready = 60; g_jbuf = 0; g_jump_req = 0;
    g_gs = GS_PLAY; g_gs_t = now_ms();
    g_game_active = true;
}

static void game_scene(const glevel_t *L, int sc, int h8, int variant, uint32_t t) {
    draw_bg(L->bg, sc, t);
    draw_ground(g_gground, sc);
    for (int i = 0; i < L->lv.n; i++) {
        int sx = L->lv.obs[i].x - sc;
        if (sx > 130) break;
        if (sx > -40) draw_obstacle(L->lv.obs[i].kind, sx);
    }
    draw_avatar(FWR_AVATAR_X, GY - 16 - (h8 >> 3), variant);
    hl(0, FW_OLED_W * (sc > L->lv.length_px ? L->lv.length_px : sc) / L->lv.length_px - 1, 0); /* progress */
    hl(0, FW_OLED_W * (sc > L->lv.length_px ? L->lv.length_px : sc) / L->lv.length_px - 1, 1);
}

static void game_render(uint32_t t) {
    char line[120];
    const glevel_t *L = &g_lv[g_gsel];
    switch (g_gs) {
    case GS_LOAD:
        ui_header("RUNNER");
        draw_text(10, 26, "creating your world", 21);
        draw_text(52, 38, "...." + 4 - (int)((t / 300) % 5 > 4 ? 4 : (t / 300) % 5), 4);
        ui_hint("BACK", t);
        break;
    case GS_ERR:
        ui_header("RUNNER");
        draw_wrapped(24, "Could not reach the cloud. Check wifi and try again", 21, 3);
        ui_hint("BACK", t);
        break;
    case GS_TITLE: {
        ui_header("RUNNER");
        draw_wrapped(13, g_gtitle, 21, 2);
        snprintf(line, sizeof line, "Screen %d/%d", g_gsel + 1, FWR_LEVELS);
        draw_text(0, 31, line, 21);
        draw_text(0, 40, L->name, 16);
        snprintf(line, sizeof line, "best %d%%%s", g_best[g_gsel], g_cleared[g_gsel] ? " *" : "");
        draw_text(0, 49, line, 14);
        draw_avatar(104, 33 + ((t / 250) & 1), (int)((t / 150) & 1));
        ui_hint("L/R pick  MID play", t);
        break; }
    case GS_PLAY: {
        if (g_ready > 0) {
            game_scene(L, 0, 0, 0, t);
            snprintf(line, sizeof line, "%d", g_ready / 20 + 1);
            draw_big(58, 14, line, 3);
            g_ready--;
            g_jump_req = 0;
            break;
        }
        if (g_jump_req) { g_jbuf = 5; g_jump_req = 0; }
        bool jump = false;
        if (g_jbuf > 0) { if (fwr_on_ground(&g_sim)) { jump = true; g_jbuf = 0; play(T_JUMP); } else g_jbuf--; }
        const fwr_outcome_t out = fwr_step(&g_sim, jump, &L->lv);
        const int sc = g_sim.wx8 >> 3;
        const int variant = out == FWR_DEAD ? 3 : (fwr_on_ground(&g_sim) ? (g_sim.frame / 3) & 1 : 2);
        game_scene(L, sc, g_sim.h8, variant, t);
        snprintf(line, sizeof line, "%d/%d", g_gsel + 1, FWR_LEVELS);
        draw_text(104, 4, line, 5);
        if (out == FWR_DEAD) {
            g_gs = GS_DEAD; g_gs_t = t; g_game_active = false;
            g_dead_pct = sc * 100 / L->lv.length_px; if (g_dead_pct > 99) g_dead_pct = 99;
            if (g_dead_pct > g_best[g_gsel]) g_best[g_gsel] = (uint8_t)g_dead_pct;
            play(T_ERROR);
            push_req(R_RUNNER_RESULT, "0", NULL, g_gsel, g_dead_pct);
        } else if (out == FWR_CLEARED) {
            g_game_active = false; g_gs_t = t;
            g_cleared[g_gsel] = true; g_best[g_gsel] = 100;
            g_cel_end = t + 3500;
            play(T_CELEB);
            push_req(R_RUNNER_RESULT, "1", NULL, g_gsel, 100);
            g_gs = game_unlocked() == FWR_LEVELS && g_cleared[FWR_LEVELS - 1] ? GS_ALL : GS_CLEAR;
        }
        break; }
    case GS_DEAD:
        game_scene(L, g_sim.wx8 >> 3, g_sim.h8, 3, t);
        snprintf(line, sizeof line, "%d%% done", g_dead_pct);
        game_overlay("OOPS!", line);
        ui_hint("MID retry  BACK exit", t);
        break;
    case GS_CLEAR:
        game_scene(L, g_sim.wx8 >> 3, g_sim.h8, (int)((t / 150) & 1), t);
        game_overlay("CLEAR!", L->name);
        ui_hint("MID next  BACK exit", t);
        break;
    case GS_ALL:
        game_scene(L, g_sim.wx8 >> 3, g_sim.h8, (int)((t / 150) & 1), t);
        game_overlay("YOU DID IT!", "course complete");
        ui_hint("BACK", t);
        break;
    }
}

static void ui_header(const char *t) {
    draw_text((128 - fwt_width(t)) / 2, 0, t, 22);
    for (int x = 0; x < 128; x++) put_px(x, 9);
}
static void ui_hint(const char *h, uint32_t t) {
    if (g_msg_until > t) draw_text(0, 56, g_msg, 21); else draw_text(0, 56, h, 21);
}
static void ui_line(int row, bool sel, const char *txt) {
    draw_text(0, 12 + row * 9, sel ? ">" : " ", 1);
    draw_text(8, 12 + row * 9, txt, 19);
}
static uint32_t g_q_wait_until;
static void draw_big(int x, int y, const char *s, int sc) {
    for (; *s; s++) {
        char c = *s;
        if (c < 0x20 || c > 0x7E) c = '?';
        const unsigned char *g = FONT5X7[c - 0x20];
        for (int col = 0; col < 5; col++)
            for (int row = 0; row < 7; row++)
                if (g[col] & (1u << row))
                    for (int dx = 0; dx < sc; dx++) for (int dy = 0; dy < sc; dy++) put_px(x + col * sc + dx, y + row * sc + dy);
        x += 6 * sc;
    }
}
static const char *MENU_ITEMS[5] = {"Outfit", "Quests", "Game", "Friends", "Me"};

static bool quest_my_turn(const quest_t *q, const char **sym) {
    for (int i = 0; i < q->clue_n; i++)
        if (q->clue_step[i] == q->next_step) { if (sym) *sym = q->clue_sym[i]; return true; }
    return false;
}

static void render_ui(uint32_t t) {
    char line[120];
    switch (g_ui) {
    case UI_MENU:
        ui_header("MENU");
        for (int i = 0; i < 5; i++) ui_line(i, i == g_sel, MENU_ITEMS[i]);
        ui_hint("L/R move  MID ok  BACK", t);
        break;
    case UI_OUTFIT: {
        ui_header("OUTFIT");
        if (g_inv_n == 0) { draw_wrapped(26, "Nothing yet. Collect items at the event", 21, 3); ui_hint("BACK", t); break; }
        const char *id = g_inv[g_sel];
        int slot = fw_slot_of_item(id);
        g_prev_slot = slot; strlcpy(g_prev_item, id, sizeof g_prev_item);
        draw_creature(g_species[0] ? g_species : "frog", "happy", NULL, (int)(t / 900), 48, 11);
        g_prev_slot = -1;
        bool worn = slot >= 0 && !strcmp(g_outfit[slot], id);
        snprintf(line, sizeof line, "%d/%d", g_sel + 1, g_inv_n);
        draw_text(0, 12, line, 6);
        if (worn) draw_text(0, 22, "WORN", 4);
        draw_text(0, 47, id, 21);
        ui_hint(worn ? "L/R  MID take off" : "L/R browse  MID wear", t);
        break; }
    case UI_QUESTS:
        ui_header("QUESTS");
        if (g_q_n == 0) { draw_wrapped(24, "No quests yet. Meet a friend and say hi", 21, 3); ui_hint("BACK", t); break; }
        for (int i = 0; i < g_q_n && i < 4; i++) {
            snprintf(line, sizeof line, "%s%s", g_q[i].state == 0 ? "? " : "", g_q[i].title);
            ui_line(i, i == g_q_sel, line);
        }
        ui_hint("L/R move  MID open", t);
        break;
    case UI_QUEST: {
        quest_t *q = &g_q[g_q_sel];
        ui_header("QUEST");
        draw_text(0, 12, q->title, 21);
        if (q->state == 0 && q->my_dec < 0) {
            draw_wrapped(26, "Accept this quest with your friend?", 21, 2);
            ui_hint("MID yes  LEFT no", t);
        } else if (q->state == 0) {
            draw_wrapped(30, q->my_dec ? "Waiting for your friend..." : "You said no.", 21, 2);
            ui_hint("BACK", t);
        } else if (q->state == 1 && !strcmp(q->tpl, "beat-match")) {
            snprintf(line, sizeof line, "Taps %d/%d", g_taps, q->steps);
            draw_text(0, 26, line, 21);
            draw_wrapped(38, "Tap MIDDLE together with your friend", 21, 2);
            ui_hint("hold BACK to leave", t);
        } else if (q->state == 1) {
            const char *sym = NULL;
            bool mine = quest_my_turn(q, &sym);
            snprintf(line, sizeof line, "Step %d of %d", q->next_step + 1, q->steps);
            draw_text((128 - (int)strlen(line) * 6) / 2, 22, line, 21);
            if (t < g_q_wait_until) {
                draw_text(34, 36, "sending...", 10);
            } else if (mine) {
                char up[10]; int k = 0;
                for (; sym && sym[k] && k < 8; k++) up[k] = (char)toupper((unsigned char)sym[k]);
                up[k] = 0;
                draw_big((128 - k * 12) / 2, 31, up, 2);
                draw_text(22, 47, "press this button", 17);
            } else {
                draw_text(22, 34, "Your friend plays", 17);
                draw_text(52, 44, "..." + 3 - (int)((t / 400) % 4 > 3 ? 3 : (t / 400) % 4), 3);
            }
            ui_hint("hold BACK to leave", t);
        } else {
            draw_wrapped(30, "This quest is over", 21, 2);
            ui_hint("BACK", t);
        }
        break; }
    case UI_FRIENDS:
        ui_header("FRIENDS");
        if (g_fr_n == 0) { draw_wrapped(24, "No friends yet. Bring your badge close to another", 21, 3); ui_hint("BACK", t); break; }
        for (int i = 0; i < g_fr_n && i < 4; i++) ui_line(i, false, g_friends[(g_sel / 4) * 4 + i < g_fr_n ? (g_sel / 4) * 4 + i : i]);
        snprintf(line, sizeof line, "%d friend(s)", g_fr_n);
        ui_hint(line, t);
        break;
    case UI_GAME:
        game_render(t);
        break;
    case UI_ME:
        ui_header("ME");
        snprintf(line, sizeof line, "%s", g_cfg.name[0] ? g_cfg.name : "(unnamed)"); draw_text(0, 13, line, 21);
        snprintf(line, sizeof line, "%s / %s", g_species, g_pers); draw_text(0, 23, line, 21);
        snprintf(line, sizeof line, "S/N %s", g_serial); draw_text(0, 33, line, 21);
        snprintf(line, sizeof line, "wifi %s", net_up() ? "on" : "off"); draw_text(0, 43, line, 21);
        ui_hint("BACK", t);
        break;
    default: break;
    }
}

static void push_req(req_kind_t k, const char *a, const char *b, int n, int64_t tt) {
    req_t r = {.kind = k, .n = n, .t = tt};
    strlcpy(r.a, a ? a : "", sizeof r.a);
    strlcpy(r.b, b ? b : "", sizeof r.b);
    xQueueSend(g_reqq, &r, 0);
}
static void toast(const char *m, uint32_t ms) { strlcpy(g_msg, m, sizeof g_msg); g_msg_until = now_ms() + ms; }

/* Button semantics per screen. Called with g_mx held. */
static void ui_handle(btn_ev_t e) {
    if (g_aw_active) return;
    uint32_t t = now_ms();
    g_ui_last = t;
    const int b = e.btn;
    switch (g_ui) {
    case UI_HOME:
        if (b == B_MIDDLE && !e.lng && (g_awakened || g_demo_mode)) { g_ui = UI_MENU; g_sel = 0; push_req(R_REFRESH, NULL, NULL, 0, 0); }
        else if (g_awakened || g_demo_mode) {
            /* LEFT dances, RIGHT waves, BACK takes a nap (press again to wake). Each also reports the interaction. */
            static const char *NAME[3] = {"dance", "wave_at_nearby", "sleep"};
            static const char *PROP[3] = {NULL, NULL, "prop-nightcap"};
            static const uint32_t DUR[3] = {8000, 6000, 15000};
            int k = b == B_LEFT ? 0 : b == B_RIGHT ? 1 : 2;
            bool sleeping = g_act_end > t && !strcmp(g_act, "sleep");
            if (k == 2 && sleeping) { g_act_end = 0; strlcpy(g_expr, "happy", sizeof g_expr); g_expr_until = t + 1500; }
            else {
                strlcpy(g_act, NAME[k], sizeof g_act);
                strlcpy(g_prop, PROP[k] ? PROP[k] : "", sizeof g_prop);
                g_act_start = t; g_act_end = t + DUR[k];
                g_expr_until = 0; strlcpy(g_expr, "neutral", sizeof g_expr);
                if (k == 0) play(T_CELEB); else if (k == 1) play(T_HELLO);
                int code = 100 + k;
                xQueueSend(g_evq, &code, 0);
            }
            xQueueSend(g_evq, &b, 0);
        }
        break;
    case UI_MENU:
        if (b == B_BACK) g_ui = UI_HOME;
        else if (b == B_LEFT) g_sel = (g_sel + 4) % 5;
        else if (b == B_RIGHT) g_sel = (g_sel + 1) % 5;
        else if (b == B_MIDDLE) {
            int pick = g_sel;
            g_ui = pick == 0 ? UI_OUTFIT : pick == 1 ? UI_QUESTS : pick == 2 ? UI_GAME : pick == 3 ? UI_FRIENDS : UI_ME;
            g_sel = 0; g_q_sel = 0;
            if (g_ui == UI_GAME) { g_gs = GS_LOAD; g_gs_t = now_ms(); push_req(R_RUNNER_OPEN, NULL, NULL, 0, 0); }
            else push_req(R_REFRESH, NULL, NULL, 0, 0);
        }
        break;
    case UI_OUTFIT:
        if (b == B_BACK) { g_ui = UI_MENU; g_sel = 0; }
        else if (g_inv_n) {
            if (b == B_LEFT) g_sel = (g_sel + g_inv_n - 1) % g_inv_n;
            else if (b == B_RIGHT) g_sel = (g_sel + 1) % g_inv_n;
            else if (b == B_MIDDLE) {
                int slot = fw_slot_of_item(g_inv[g_sel]);
                if (slot >= 0 && !strcmp(g_outfit[slot], g_inv[g_sel])) { /* already worn: take it off */
                    push_req(R_UNEQUIP, SLOTS[slot], NULL, 0, 0);
                    g_outfit[slot][0] = 0;
                    save_outfit();
                    toast("taking it off...", 3000);
                } else { push_req(R_EQUIP, g_inv[g_sel], NULL, 0, 0); toast("equipping...", 3000); }
            }
        }
        break;
    case UI_QUESTS:
        if (b == B_BACK) { g_ui = UI_MENU; g_sel = 1; }
        else if (g_q_n) {
            if (b == B_LEFT) g_q_sel = (g_q_sel + g_q_n - 1) % g_q_n;
            else if (b == B_RIGHT) g_q_sel = (g_q_sel + 1) % g_q_n;
            else if (b == B_MIDDLE) { g_ui = UI_QUEST; g_taps = 0; }
        }
        break;
    case UI_QUEST: {
        quest_t *q = &g_q[g_q_sel];
        if (q->state == 1) {
            if (b == B_BACK && e.lng) { g_ui = UI_QUESTS; break; } /* BACK is also a game symbol: hold to leave */
            if (e.lng) break;
            if (!strcmp(q->tpl, "beat-match")) {
                if (b == B_MIDDLE) { push_req(R_TAP, q->id, NULL, g_taps, (int64_t)t + g_off_ms); g_taps++; play(T_CHIRP); }
            } else {
                static const char *SYM[B_COUNT] = {"back", "left", "middle", "right"};
                if (t < g_q_wait_until) break; /* a request is already in flight */
                if (quest_my_turn(q, NULL)) { push_req(R_SUBMIT, q->id, SYM[b], q->next_step, 0); g_q_wait_until = t + 4000; }
                else toast("wait for your friend", 1500);
            }
        } else if (q->state == 0 && q->my_dec < 0) {
            if (b == B_MIDDLE) { push_req(R_DECIDE, q->id, NULL, 1, 0); toast("accepted!", 2500); q->my_dec = 1; }
            else if (b == B_LEFT) { push_req(R_DECIDE, q->id, NULL, 0, 0); toast("declined", 2500); q->my_dec = 0; }
            else if (b == B_BACK) g_ui = UI_QUESTS;
        } else if (b == B_BACK) g_ui = UI_QUESTS;
        break; }
    case UI_GAME:
        switch (g_gs) {
        case GS_LOAD:
        case GS_ERR:
            if (b == B_BACK) { g_ui = UI_MENU; g_sel = 2; }
            break;
        case GS_TITLE:
            if (b == B_BACK) { g_ui = UI_MENU; g_sel = 2; }
            else if (b == B_LEFT) g_gsel = (g_gsel + game_unlocked() - 1) % game_unlocked();
            else if (b == B_RIGHT) g_gsel = (g_gsel + 1) % game_unlocked();
            else if (b == B_MIDDLE) game_start_level();
            break;
        case GS_PLAY:
            /* every button jumps (handled at press time); holding BACK leaves the run */
            if (b == B_BACK && e.lng) {
                int pct = (g_sim.wx8 >> 3) * 100 / g_lv[g_gsel].lv.length_px;
                g_game_active = false; g_gs = GS_TITLE;
                push_req(R_RUNNER_RESULT, "0", NULL, g_gsel, pct > 99 ? 99 : pct);
            }
            break;
        case GS_DEAD:
        case GS_CLEAR:
        case GS_ALL:
            if (t - g_gs_t < 700) break; /* do not retry by accident */
            if (b == B_BACK) { g_gs = GS_TITLE; g_game_active = false; if (g_gsel < FWR_LEVELS - 1 && g_cleared[g_gsel]) g_gsel++; }
            else if (g_gs == GS_ALL) g_gs = GS_TITLE;
            else {
                if (g_gs == GS_CLEAR && g_gsel < FWR_LEVELS - 1) g_gsel++;
                game_start_level();
            }
            break;
        }
        break;
    case UI_FRIENDS:
        if (b == B_BACK) { g_ui = UI_MENU; g_sel = 3; }
        break;
    case UI_ME:
        if (b == B_BACK) { g_ui = UI_MENU; g_sel = 4; }
        break;
    }
}

static void ui_task(void *a) {
    (void)a;
    btn_ev_t e;
    for (;;)
        if (xQueueReceive(g_btnq, &e, portMAX_DELAY) == pdTRUE) { LOCK(); ui_handle(e); UNLOCK(); }
}

/* The dance riff plays while the creature dances on the main screen and stops the moment it does not. Quiet mode mutes it. */
static void melody_tick(uint32_t t) {
    const bool dancing = g_ui == UI_HOME && g_act_end > t && g_act_start <= t && !strcmp(g_act, "dance") && !g_quiet;
    if (dancing) {
        if (!g_melody_on || t >= g_melody_until) { play(T_DANCE); g_melody_on = true; g_melody_until = t + DANCE_MS; }
    } else if (g_melody_on) {
        g_melody_on = false;
        g_snd_abort = true;
    }
}

static void render_task(void *a) {
    (void)a;
    uint32_t next_local = now_ms() + 5000;
    TickType_t last_wake = xTaskGetTickCount();
    for (;;) {
        uint32_t t = now_ms();
        LOCK();
        uint32_t idle = (t - g_last_input) / 1000;
        melody_tick(t);
        const bool playing = g_ui == UI_GAME && g_gs == GS_PLAY;
        if (g_ui != UI_HOME && !playing && t - g_ui_last > 30000) { g_ui = UI_HOME; g_game_active = false; } /* menus time out */
        fw_power_t pw = fw_power_state(&g_pol, idle, -1);
        if (g_aw_active || g_cel_end > t || playing) pw = FW_POWER_ACTIVE;
        if (pw != g_power) {
            g_power = pw;
            if (g_oled_ok) { oled_power(pw != FW_POWER_OFF); oled_contrast(pw == FW_POWER_DIM ? 0x10 : 0xCF); }
        }
        if ((g_awakened || g_demo_mode) && !g_aw_active && !g_expr_until && t >= next_local) {
            static const char *E[] = {"happy", "curious", "wink", "thinking", "neutral"};
            uint64_t seed = esp_random();
            strlcpy(g_expr, E[seed % 5], sizeof g_expr);
            g_expr_until = t + 2500;
            next_local = t + fw_local_delay_s(&g_pol, seed) * 1000;
        }
        if (g_power != FW_POWER_OFF) { render_frame(t); if (g_oled_ok) oled_show(g_fb); }
        else led_update(t, false, false);
        UNLOCK();
        vTaskDelayUntil(&last_wake, pdMS_TO_TICKS(playing ? 40 : 100));
    }
}

/* ---------------- input ---------------- */
static void input_task(void *a) {
    (void)a;
    int stable[B_COUNT], cnt[B_COUNT];
    uint32_t down_at[B_COUNT];
    bool swallow[B_COUNT] = {0};
    for (int i = 0; i < B_COUNT; i++) { gpio_config_t g = {.pin_bit_mask = 1ULL << BPIN[i], .mode = GPIO_MODE_INPUT, .pull_up_en = GPIO_PULLUP_ENABLE}; gpio_config(&g); stable[i] = 1; cnt[i] = 0; down_at[i] = 0; }
    for (;;) {
        for (int i = 0; i < B_COUNT; i++) {
            int v = gpio_get_level(BPIN[i]);
            if (v == stable[i]) { cnt[i] = 0; continue; }
            if (++cnt[i] < 3) continue;
            stable[i] = v; cnt[i] = 0;
            uint32_t t = now_ms();
            if (v == 0) { /* press */
                down_at[i] = t;
                if (g_game_active) g_jump_req = g_jump_req + 1; /* before taking the lock: lowest latency */
                LOCK();
                if (g_power == FW_POWER_OFF) swallow[i] = true; /* the press that wakes the screen does nothing else */
                else if (!g_aw_active) { if (g_ui != UI_HOME && !g_game_active) play(T_CHIRP); }
                g_last_input = t;
                UNLOCK();
            } else { /* release: long press = held 700 ms or more */
                LOCK(); g_last_input = t; UNLOCK();
                if (swallow[i]) { swallow[i] = false; continue; }
                btn_ev_t e = {i, t - down_at[i] >= 700};
                xQueueSend(g_btnq, &e, 0);
            }
        }
        vTaskDelay(pdMS_TO_TICKS(10));
    }
}

/* ---------------- network ---------------- */
static char g_rx[6144];
static uint32_t g_evn;

static void post_event(const char *type, const char *payload) {
    char body[400];
    snprintf(body, sizeof body, "{\"schema_version\":1,\"event_id\":\"%.20s-%lu-%lu\",\"device_id\":\"%s\",\"event_type\":\"%s\",\"timestamp\":%lld,\"payload\":%s}",
             g_cfg.id, (unsigned long)now_ms(), (unsigned long)g_evn++, g_cfg.id, type, (long long)((int64_t)now_ms() + g_off_ms), payload);
    char path[96];
    snprintf(path, sizeof path, "/api/device/%s/events", g_cfg.id);
    net_request("POST", path, body, g_rx, sizeof g_rx);
}

static void sync_state(void) {
    char path[96];
    snprintf(path, sizeof path, "/api/device/%s/state", g_cfg.id);
    int st = net_request("GET", path, NULL, g_rx, sizeof g_rx);
    if (st != 200) { ESP_LOGW(TAG, "state -> %d", st); return; }
    cJSON *j = cJSON_Parse(g_rx);
    if (!j) return;
    LOCK();
    cJSON *sv = cJSON_GetObjectItem(j, "server_time");
    if (sv) g_off_ms = (int64_t)sv->valuedouble - (int64_t)now_ms();
    const char *sp = cJSON_GetStringValue(cJSON_GetObjectItem(j, "species"));
    const char *nm = cJSON_GetStringValue(cJSON_GetObjectItem(j, "name"));
    const char *tn = cJSON_GetStringValue(cJSON_GetObjectItem(j, "tint"));
    if (sp) { strlcpy(g_species, sp, sizeof g_species); cfg_set_str("species", sp); }
    if (nm) cfg_set_str("name", nm);
    if (tn) { cfg_set_str("tint", tn); parse_tint(tn); }
    cJSON *eq = cJSON_GetObjectItem(j, "equipped");
    if (cJSON_IsObject(eq)) {
        for (int i = 0; i < FW_SLOT_COUNT; i++) g_outfit[i][0] = 0;
        cJSON *it;
        cJSON_ArrayForEach(it, eq) if (cJSON_IsString(it)) set_outfit_slot(it->string, it->valuestring);
        save_outfit();
    }
    const char *sn = cJSON_GetStringValue(cJSON_GetObjectItem(j, "serial_number"));
    const char *pe = cJSON_GetStringValue(cJSON_GetObjectItem(j, "personality"));
    if (sn) strlcpy(g_serial, sn, sizeof g_serial);
    if (pe) strlcpy(g_pers, pe, sizeof g_pers);
    g_inv_n = 0;
    cJSON *it2;
    cJSON_ArrayForEach(it2, cJSON_GetObjectItem(j, "inventory")) if (cJSON_IsString(it2) && g_inv_n < 16) strlcpy(g_inv[g_inv_n++], it2->valuestring, sizeof g_inv[0]);
    if (g_sel >= g_inv_n && g_ui == UI_OUTFIT) g_sel = 0;
    g_fr_n = 0;
    cJSON_ArrayForEach(it2, cJSON_GetObjectItem(j, "friends")) {
        const char *fn = cJSON_GetStringValue(cJSON_GetObjectItem(it2, "name"));
        if (fn && g_fr_n < 8) strlcpy(g_friends[g_fr_n++], fn, sizeof g_friends[0]);
    }
    {
        int keep = g_q_n ? g_q_sel : 0; (void)keep;
        g_q_n = 0;
        cJSON_ArrayForEach(it2, cJSON_GetObjectItem(j, "quests")) {
            if (g_q_n >= 4) break;
            quest_t *q = &g_q[g_q_n];
            memset(q, 0, sizeof *q);
            strlcpy(q->id, cJSON_GetStringValue(cJSON_GetObjectItem(it2, "quest_id")) ?: "", sizeof q->id);
            strlcpy(q->title, cJSON_GetStringValue(cJSON_GetObjectItem(it2, "title")) ?: "Quest", sizeof q->title);
            strlcpy(q->tpl, cJSON_GetStringValue(cJSON_GetObjectItem(it2, "template")) ?: "", sizeof q->tpl);
            const char *qs = cJSON_GetStringValue(cJSON_GetObjectItem(it2, "state")) ?: "";
            q->state = !strcmp(qs, "proposed") ? 0 : !strcmp(qs, "active") ? 1 : 2;
            const char *md = cJSON_GetStringValue(cJSON_GetObjectItem(it2, "my_decision"));
            q->my_dec = !md ? -1 : !strcmp(md, "accepted") ? 1 : 0;
            cJSON *ns = cJSON_GetObjectItem(it2, "next_step"), *st = cJSON_GetObjectItem(it2, "steps");
            q->next_step = ns ? (int)ns->valuedouble : 0;
            q->steps = st ? (int)st->valuedouble : 0;
            cJSON *cl;
            cJSON_ArrayForEach(cl, cJSON_GetObjectItem(it2, "clue")) {
                cJSON *si = cJSON_GetArrayItem(cl, 0), *sy = cJSON_GetArrayItem(cl, 1);
                if (si && cJSON_IsString(sy) && q->clue_n < 8) { q->clue_step[q->clue_n] = (uint8_t)si->valuedouble; strlcpy(q->clue_sym[q->clue_n], sy->valuestring, 8); q->clue_n++; }
            }
            g_q_n++;
        }
        if (g_q_sel >= g_q_n) g_q_sel = 0;
        if (g_ui == UI_QUEST && g_q_n == 0) g_ui = UI_QUESTS;
    }
    cJSON *aw = cJSON_GetObjectItem(j, "awakened");
    if (cJSON_IsTrue(aw) && !g_awakened) { g_awakened = true; cfg_set_awakened(true); } /* creature already awake: do not replay */
    UNLOCK();
    cJSON_Delete(j);
    ESP_LOGI(TAG, "state synced: species=%s awakened=%d", g_species, g_awakened);
}

static bool parse_pack(cJSON *pack) {
    cJSON *lvs = cJSON_GetObjectItem(pack, "levels");
    if (!cJSON_IsArray(lvs) || cJSON_GetArraySize(lvs) < FWR_LEVELS) return false;
    static glevel_t tmp[FWR_LEVELS];
    for (int i = 0; i < FWR_LEVELS; i++) {
        cJSON *l = cJSON_GetArrayItem(lvs, i);
        cJSON *sp = cJSON_GetObjectItem(l, "speed"), *len = cJSON_GetObjectItem(l, "length"), *obs = cJSON_GetObjectItem(l, "obs");
        if (!sp || !len || !cJSON_IsArray(obs) || sp->valueint <= 0 || len->valueint <= 0) return false;
        memset(&tmp[i], 0, sizeof tmp[i]);
        strlcpy(tmp[i].name, cJSON_GetStringValue(cJSON_GetObjectItem(l, "name")) ?: "?", sizeof tmp[i].name);
        strlcpy(tmp[i].bg, cJSON_GetStringValue(cJSON_GetObjectItem(l, "bg")) ?: "stars", sizeof tmp[i].bg);
        tmp[i].lv.speed8 = sp->valueint;
        tmp[i].lv.length_px = len->valueint;
        cJSON *o;
        cJSON_ArrayForEach(o, obs) {
            cJSON *x = cJSON_GetArrayItem(o, 0), *k = cJSON_GetArrayItem(o, 1);
            if (x && k && tmp[i].lv.n < FWR_MAX_OBS) { tmp[i].lv.obs[tmp[i].lv.n].x = (int16_t)x->valueint; tmp[i].lv.obs[tmp[i].lv.n].kind = (uint8_t)k->valueint; tmp[i].lv.n++; }
        }
    }
    LOCK();
    memcpy(g_lv, tmp, sizeof g_lv);
    strlcpy(g_gtitle, cJSON_GetStringValue(cJSON_GetObjectItem(pack, "title")) ?: "Runner", sizeof g_gtitle);
    strlcpy(g_gstory, cJSON_GetStringValue(cJSON_GetObjectItem(pack, "story")) ?: "", sizeof g_gstory);
    strlcpy(g_gskin, cJSON_GetStringValue(cJSON_GetObjectItem(pack, "skin")) ?: "spikes", sizeof g_gskin);
    strlcpy(g_gground, cJSON_GetStringValue(cJSON_GetObjectItem(pack, "ground")) ?: "flat", sizeof g_gground);
    cJSON *cl = cJSON_GetObjectItem(pack, "cleared"), *bp = cJSON_GetObjectItem(pack, "best_pct");
    for (int i = 0; i < FWR_LEVELS; i++) {
        cJSON *c = cJSON_GetArrayItem(cl, i), *b = cJSON_GetArrayItem(bp, i);
        g_cleared[i] = c && cJSON_IsTrue(c);
        g_best[i] = b ? (uint8_t)b->valueint : 0;
    }
    g_pack_ok = true;
    g_gsel = game_unlocked() - 1;
    game_make_avatars();
    UNLOCK();
    return true;
}

static void pack_cache_save(cJSON *pack) {
    char *txt = cJSON_PrintUnformatted(pack);
    if (!txt) return;
    const size_t n = strlen(txt) + 1;
    if (n < 3900) cfg_set_blob("rpack", txt, n); /* NVS keeps it across reboots; larger worlds are simply not cached */
    free(txt);
}

static void pack_cache_load(void) {
    static char buf[4000];
    size_t n = sizeof buf;
    if (!cfg_get_blob("rpack", buf, &n) || n < 2) return;
    cJSON *pack = cJSON_Parse(buf);
    if (pack && parse_pack(pack)) {
        uint8_t prog[2 * FWR_LEVELS];
        size_t pn = sizeof prog;
        if (cfg_get_blob("rprog", prog, &pn) && pn == sizeof prog) {
            for (int i = 0; i < FWR_LEVELS; i++) { g_cleared[i] = g_cleared[i] || prog[i]; if (prog[FWR_LEVELS + i] > g_best[i]) g_best[i] = prog[FWR_LEVELS + i]; }
            g_gsel = game_unlocked() - 1;
        }
        ESP_LOGI(TAG, "runner world restored from flash: %s", g_gtitle);
    }
    if (pack) cJSON_Delete(pack);
}

/* Results that could not be delivered (no network, server error) are kept and retried in order. RAM only. */
#define PENDING_MAX 6
static req_t g_pending[PENDING_MAX];
static int g_pending_n;

static void runner_progress_save(void) {
    uint8_t blob[2 * FWR_LEVELS];
    for (int i = 0; i < FWR_LEVELS; i++) { blob[i] = g_cleared[i] ? 1 : 0; blob[FWR_LEVELS + i] = g_best[i]; }
    cfg_set_blob("rprog", blob, sizeof blob);
}

static int send_runner_result(const req_t *r) {
    char path[96], body[96];
    snprintf(path, sizeof path, "/api/device/%s/runner/result", g_cfg.id);
    snprintf(body, sizeof body, "{\"level\":%d,\"cleared\":%s,\"progress\":%d}", r->n, r->a[0] == '1' ? "true" : "false", (int)r->t);
    return net_request("POST", path, body, g_rx, sizeof g_rx);
}

static void pending_flush(void) {
    while (g_pending_n > 0) {
        int st = send_runner_result(&g_pending[0]);
        if (st == -1 || st >= 500) return; /* still offline or the server is busy: keep it and try again later */
        ESP_LOGI(TAG, "delivered a queued runner result (level %d) -> %d", g_pending[0].n, st);
        memmove(&g_pending[0], &g_pending[1], sizeof(req_t) * (size_t)(g_pending_n - 1));
        g_pending_n--;
    }
}

static void handle_req(const req_t *r) {
    char path[160], body[160], out[240];
    int st = -1;
    switch (r->kind) {
    case R_REFRESH: sync_state(); g_refresh_at = now_ms(); return;
    case R_UNEQUIP:
        snprintf(path, sizeof path, "/api/device/%s/unequip", g_cfg.id);
        snprintf(body, sizeof body, "{\"slot\":\"%s\"}", r->a);
        st = net_request("POST", path, body, g_rx, sizeof g_rx);
        LOCK(); toast(st == 200 ? "outfit removed" : st == 403 ? "locked right now" : "could not remove", 2500); UNLOCK();
        break;
    case R_RUNNER_OPEN: {
        snprintf(path, sizeof path, "/api/device/%s/runner/open", g_cfg.id);
        st = net_request("POST", path, "{}", g_rx, sizeof g_rx);
        bool ok = false;
        if (st == 200) {
            cJSON *j = cJSON_Parse(g_rx);
            if (j) {
                cJSON *pk = cJSON_GetObjectItem(j, "pack");
                ok = parse_pack(pk);
                if (ok) pack_cache_save(pk);
                cJSON_Delete(j);
            }
        }
        LOCK();
        if (g_ui == UI_GAME && g_gs == GS_LOAD) g_gs = (ok || g_pack_ok) ? GS_TITLE : GS_ERR; /* a pack from an earlier visit still works offline */
        UNLOCK();
        ESP_LOGI(TAG, "runner open -> %d ok=%d", st, ok);
        return;
    }
    case R_RUNNER_RESULT: {
        pending_flush(); /* older results go first, in order */
        st = g_pending_n == 0 ? send_runner_result(r) : -1;
        ESP_LOGI(TAG, "runner result level=%d cleared=%s -> %d", r->n, r->a, st);
        if (st == -1 || st >= 500) {
            if (g_pending_n == PENDING_MAX) { memmove(&g_pending[0], &g_pending[1], sizeof(req_t) * (PENDING_MAX - 1)); g_pending_n--; }
            g_pending[g_pending_n++] = *r;
            LOCK(); toast("saved, will sync later", 2000); UNLOCK();
        }
        LOCK(); runner_progress_save(); UNLOCK();
        return;
    }
    case R_EQUIP:
        snprintf(path, sizeof path, "/api/device/%s/equip", g_cfg.id);
        snprintf(body, sizeof body, "{\"item_id\":\"%s\"}", r->a);
        st = net_request("POST", path, body, g_rx, sizeof g_rx);
        LOCK(); toast(st == 200 ? "outfit changed!" : st == 403 ? "locked right now" : "could not equip", 2500); UNLOCK();
        break;
    case R_DECIDE:
        snprintf(path, sizeof path, "/api/device/%s/quest/%s/decide", g_cfg.id, r->a);
        snprintf(body, sizeof body, "{\"accept\":%s,\"reason\":\"button\"}", r->n ? "true" : "false");
        st = net_request("POST", path, body, g_rx, sizeof g_rx);
        if (st != 200) { LOCK(); toast("could not send", 2500); UNLOCK(); }
        break;
    case R_SUBMIT:
        snprintf(path, sizeof path, "/api/device/%s/quest/%s/submit", g_cfg.id, r->a);
        snprintf(body, sizeof body, "{\"step\":%d,\"symbol\":\"%s\"}", r->n, r->b);
        st = net_request("POST", path, body, g_rx, sizeof g_rx);
        LOCK(); toast(st == 200 ? "sent!" : "could not send", 1800); g_q_wait_until = 0; UNLOCK();
        break;
    case R_TAP:
        snprintf(path, sizeof path, "/api/device/%s/quest/%s/submit", g_cfg.id, r->a);
        snprintf(body, sizeof body, "{\"step\":%d,\"tap_ms\":%lld}", r->n, (long long)r->t);
        st = net_request("POST", path, body, g_rx, sizeof g_rx);
        break;
    }
    (void)out;
    sync_state(); /* show the new quest or outfit state right away */
    g_refresh_at = now_ms();
}

static void net_task(void *a) {
    (void)a;
    uint64_t after = 0;
    uint32_t last_hb = 0;
    bool synced = false;
    for (;;) {
        if (!net_up()) { vTaskDelay(pdMS_TO_TICKS(500)); synced = false; continue; }
        if (g_ui == UI_GAME && g_gs == GS_PLAY) { vTaskDelay(pdMS_TO_TICKS(100)); continue; }
        if (g_pending_n > 0) pending_flush();
        if (!synced) { sync_state(); synced = true; }
        int b;
        while (xQueueReceive(g_evq, &b, 0) == pdTRUE) {
            if (b >= 100) {
                static const char *AN[3] = {"dance", "wave_at_nearby", "sleep"};
                static const int AD[3] = {8, 6, 15};
                char pl[80];
                snprintf(pl, sizeof pl, "{\"activity\":\"%s\",\"duration_s\":%d}", AN[(b - 100) % 3], AD[(b - 100) % 3]);
                post_event("ACTIVITY_STARTED", pl);
                continue;
            }
            char p[48]; snprintf(p, sizeof p, "{\"button\":\"%s\"}", BNAME[b]); post_event("BUTTON_PRESSED", p); }
        req_t r;
        while (xQueueReceive(g_reqq, &r, 0) == pdTRUE) handle_req(&r);
        if (g_ui == UI_QUEST || g_ui == UI_QUESTS) { if (now_ms() - g_refresh_at > 1500) { sync_state(); g_refresh_at = now_ms(); } }
        if (now_ms() - last_hb > 30000 || !last_hb) { post_event("HEARTBEAT", "{}"); last_hb = now_ms(); }
        char path[112];
        snprintf(path, sizeof path, "/api/device/%s/commands?after=%llu", g_cfg.id, (unsigned long long)after);
        int st = net_request("GET", path, NULL, g_rx, sizeof g_rx);
        if (st == 200) {
            cJSON *j = cJSON_Parse(g_rx);
            if (j) {
                uint64_t maxseq = after;
                LOCK();
                cJSON *sv = cJSON_GetObjectItem(j, "server_time");
                if (sv) g_off_ms = (int64_t)sv->valuedouble - (int64_t)now_ms();
                uint32_t t = now_ms();
                cJSON *c;
                cJSON_ArrayForEach(c, cJSON_GetObjectItem(j, "commands")) {
                    cJSON *seq = cJSON_GetObjectItem(c, "seq"), *acts = cJSON_GetObjectItem(c, "actions"), *exp = cJSON_GetObjectItem(c, "expires_at");
                    if (!seq) continue;
                    uint64_t s = (uint64_t)seq->valuedouble;
                    if (s > maxseq) maxseq = s;
                    if (exp && exp->valuedouble < (double)((int64_t)t + g_off_ms)) continue; /* expired: skip, still acked */
                    cJSON *ac;
                    cJSON_ArrayForEach(ac, acts) exec_action(ac, t);
                }
                UNLOCK();
                cJSON_Delete(j);
                if (maxseq > after) {
                    char body[48], ap[96];
                    snprintf(body, sizeof body, "{\"seq\":%llu}", (unsigned long long)maxseq);
                    snprintf(ap, sizeof ap, "/api/device/%s/ack", g_cfg.id);
                    if (net_request("POST", ap, body, g_rx, sizeof g_rx) == 200) after = maxseq;
                }
            }
        } else if (st == 401) ESP_LOGE(TAG, "device token rejected (401). Check `set token` / `set id`");
        vTaskDelay(pdMS_TO_TICKS(g_ui != UI_HOME ? 200 : g_power == FW_POWER_ACTIVE ? 1000 : 5000));
    }
}

/* ---------------- serial console (provisioning) ---------------- */
static void say(const char *s) { printf("%s\r\n", s); fflush(stdout); }
static void console_exec(char *line) {
    while (*line == ' ') line++;
    if (!*line) return;
    char *arg = strchr(line, ' ');
    if (arg) { *arg++ = 0; while (*arg == ' ') arg++; }
    if (!strcmp(line, "help")) {
        say("commands: show | set ssid|pass|api|id|token <value> | reboot | reset | demo | led <r> <g> <b> | beep | forget");
        say("  api = base URL without trailing slash, e.g. https://xxxx.execute-api.us-east-1.amazonaws.com");
    } else if (!strcmp(line, "set") && arg) {
        char *v = strchr(arg, ' ');
        if (v) { *v++ = 0; while (*v == ' ') v++; }
        if (!v || !*v) { say("usage: set <ssid|pass|api|id|token> <value>"); return; }
        if (strcmp(arg, "ssid") && strcmp(arg, "pass") && strcmp(arg, "api") && strcmp(arg, "id") && strcmp(arg, "token")) { say("unknown key"); return; }
        size_t n = strlen(v);
        if (!strcmp(arg, "api") && n && v[n - 1] == '/') v[n - 1] = 0;
        cfg_set_str(arg, v);
        say("saved. `reboot` to apply");
    } else if (!strcmp(line, "show")) {
        printf("ssid=%s pass=%s api=%s id=%s token=%s\r\nawakened=%d species=%s wifi=%s power=%d\r\n", g_cfg.ssid, g_cfg.pass[0] ? "***" : "(none)", g_cfg.api, g_cfg.id,
               g_cfg.token[0] ? "***" : "(none)", g_awakened, g_species, net_up() ? "up" : "down", (int)g_power);
        fflush(stdout);
    } else if (!strcmp(line, "reboot")) { say("rebooting"); vTaskDelay(pdMS_TO_TICKS(200)); esp_restart(); }
    else if (!strcmp(line, "reset")) { cfg_set_awakened(false); LOCK(); g_awakened = false; UNLOCK(); say("awakened flag cleared"); }
    else if (!strcmp(line, "forget")) { cfg_set_str("ssid", ""); cfg_set_str("pass", ""); cfg_set_str("token", ""); say("wifi and token cleared"); }
    else if (!strcmp(line, "demo")) {
        LOCK(); g_demo_mode = true; strlcpy(g_species, "frog", sizeof g_species);
        start_awakening("Hello! I am here.", "SD-DEMO-0001", "crown", "frog", "happy"); UNLOCK();
        say("playing the awakening locally (not persisted)");
    } else if (!strcmp(line, "led") && arg) {
        int r = 0, g = 0, b = 0; sscanf(arg, "%d %d %d", &r, &g, &b);
        LOCK(); g_led_r = r; g_led_g = g; g_led_b = b; g_led_pat = 1; g_led_until = now_ms() + 5000; UNLOCK();
        say("led override for 5 s");
    } else if (!strcmp(line, "beep")) { play(T_SUCCESS); say("beep"); }
    else if (!strcmp(line, "text")) { LOCK(); g_text_test = (g_text_test + 1) % 3; UNLOCK(); say(g_text_test == 1 ? "text test" : g_text_test == 2 ? "grid test" : "tests off"); }
    else if (!strcmp(line, "oled") && arg) {
        unsigned d5 = 0x80, da = 0x12, d9 = 0xF1, db = 0x40; sscanf(arg, "%x %x %x %x", &d5, &da, &d9, &db);
        LOCK(); esp_err_t r = oled_tune(d5, da, d9, db); UNLOCK(); printf("oled tune D5=%02X DA=%02X D9=%02X DB=%02X -> %s\r\n", d5, da, d9, db, esp_err_to_name(r)); fflush(stdout);
    }
    else if (!strcmp(line, "scan")) net_scan_print();
    else if (!strcmp(line, "msg") && arg) { LOCK(); strlcpy(g_msg, arg, sizeof g_msg); g_msg_until = now_ms() + 8000; g_last_input = now_ms(); UNLOCK(); say("showing the message for 8 s"); }
    else if (!strcmp(line, "act") && arg) {
        LOCK(); strlcpy(g_act, arg, sizeof g_act); g_prop[0] = 0; g_act_start = now_ms(); g_act_end = g_act_start + 20000; g_demo_mode = true; UNLOCK();
        printf("activity %s for 20 s (known=%d)\r\n", arg, act_def(arg) != NULL); fflush(stdout);
    }
    else say("unknown command, try `help`");
}
static void console_task(void *a) {
    (void)a;
    char line[260]; int n = 0;
    for (;;) {
        uint8_t c;
        if (usb_serial_jtag_read_bytes(&c, 1, pdMS_TO_TICKS(100)) != 1) continue;
        if (c == '\r' || c == '\n') { line[n] = 0; if (n) console_exec(line); n = 0; }
        else if (c == 0x7F || c == 0x08) { if (n) n--; }
        else if (n < (int)sizeof line - 1 && c >= 0x20) line[n++] = (char)c;
    }
}

void app_main(void) {
    esp_err_t e = nvs_flash_init();
    if (e == ESP_ERR_NVS_NO_FREE_PAGES || e == ESP_ERR_NVS_NEW_VERSION_FOUND) { nvs_flash_erase(); nvs_flash_init(); }
    usb_serial_jtag_driver_config_t uc = USB_SERIAL_JTAG_DRIVER_CONFIG_DEFAULT();
    usb_serial_jtag_driver_install(&uc);
    cfg_load();
    g_mx = xSemaphoreCreateMutex();
    g_btnq = xQueueCreate(8, sizeof(btn_ev_t));
    g_evq = xQueueCreate(8, sizeof(int));
    g_reqq = xQueueCreate(6, sizeof(req_t));
    g_soundq = xQueueCreate(4, sizeof(const note_t *));
    fw_policy_default(&g_pol);
    g_awakened = g_cfg.awakened;
    strlcpy(g_species, g_cfg.species, sizeof g_species);
    if (g_cfg.outfit_json[0]) load_outfit_json(g_cfg.outfit_json);
    parse_tint(g_cfg.tint);
    g_last_input = now_ms();
    pack_cache_load();
    ESP_LOGI(TAG, "Strandlings badge app. awakened=%d configured=%d", g_awakened, cfg_ready());

    i2c_master_bus_config_t bc = {.i2c_port = I2C_NUM_0, .sda_io_num = PIN_SDA, .scl_io_num = PIN_SCL, .clk_source = I2C_CLK_SRC_DEFAULT, .glitch_ignore_cnt = 7, .flags.enable_internal_pullup = true};
    i2c_master_bus_handle_t bus;
    ESP_ERROR_CHECK(i2c_new_master_bus(&bc, &bus));
    g_oled_ok = oled_init(bus, OLED_ADDR, false) == ESP_OK;
    ESP_LOGI(TAG, "OLED %s", g_oled_ok ? "ok" : "FAILED");
    led_init();

    xTaskCreate(sound_task, "sound", 3072, NULL, 3, NULL);
    xTaskCreate(input_task, "input", 3072, NULL, 6, NULL);
    xTaskCreate(console_task, "console", 4096, NULL, 2, NULL);
    xTaskCreate(ui_task, "ui", 4096, NULL, 5, NULL);
    xTaskCreate(render_task, "render", 6144, NULL, 5, NULL);
    if (cfg_ready()) {
        net_wifi_start();
        xTaskCreate(net_task, "net", 10240, NULL, 4, NULL);
    } else ESP_LOGW(TAG, "not provisioned: use the serial console (`help`)");
}
