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
static char g_msg[64];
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
static char g_aw_greeting[96], g_aw_serial[32], g_aw_starter[40], g_aw_species[16], g_aw_expr[16];
static bool g_demo_mode;
static int g_text_test; /* 0 off, 1 text, 2 grid */
static QueueHandle_t g_btnq, g_soundq;
static led_strip_handle_t g_strip;
static uint8_t g_fb[FW_FB_BYTES];
static bool g_oled_ok;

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
/* UTF-8 aware: the OLED font is ASCII only, every non-ASCII character becomes one '?'. */
static int draw_text(int x, int y, const char *s, int max_cols) {
    int n = 0;
    for (; *s && n < max_cols; s++) {
        unsigned char u = (unsigned char)*s;
        if ((u & 0xC0) == 0x80) continue;
        draw_char(x + n * 6, y, u < 0x80 ? (char)u : '?');
        n++;
    }
    return n;
}
static void draw_wrapped(int y, const char *s, int cols, int lines) {
    char buf[96];
    strlcpy(buf, s, sizeof buf);
    char *p = buf;
    for (int l = 0; l < lines && *p; l++) {
        int len = (int)strlen(p);
        int cut = len > cols ? cols : len;
        if (len > cols) { int k = cut; while (k > 0 && p[k] != ' ') k--; if (k > 0) cut = k; }
        char line[24];
        memcpy(line, p, cut); line[cut] = 0;
        draw_text((128 - (int)strlen(line) * 6) / 2, y + l * 8, line, cols);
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
        for (; n->hz; n++) {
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
typedef struct { const char *id, *expr, *fx; char motion; } act_def_t; /* motion: w walk, b bounce, s still */
static const act_def_t ACTS[] = {
    {"idle", "neutral", NULL, 's'}, {"walk", "happy", NULL, 'w'}, {"sleep", "sleeping", "zzz", 's'}, {"dance", "excited", "note", 'b'},
    {"explore", "curious", NULL, 'w'}, {"try_on_accessory", "wink", "sparkle", 'b'}, {"admire_collectible", "happy", "sparkle", 's'},
    {"wave_at_nearby", "happy", "wave", 'b'}, {"celebrate", "celebrating", "heart", 'b'}, {"remember_encounter", "thinking", "heart", 's'},
    {"wait_for_friend", "curious", "exclaim", 's'},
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
        if (offline && !g_expr_until && !ad) expr = "offline";
        draw_creature_fx(g_species[0] ? g_species : "frog", expr, act ? g_prop : NULL, ad ? ad->fx : NULL, frame, cx, cy);
        if (g_msg_until > t) draw_wrapped(46, g_msg, 21, 2);
        else if (act) draw_wrapped(54, g_act, 21, 1);
    }
    led_update(t, celebrating, g_aw_active);
}

static void render_task(void *a) {
    (void)a;
    uint32_t next_local = now_ms() + 5000;
    for (;;) {
        uint32_t t = now_ms();
        LOCK();
        uint32_t idle = (t - g_last_input) / 1000;
        fw_power_t pw = fw_power_state(&g_pol, idle, -1);
        if (g_aw_active || g_cel_end > t) pw = FW_POWER_ACTIVE;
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
        vTaskDelay(pdMS_TO_TICKS(100));
    }
}

/* ---------------- input ---------------- */
static void input_task(void *a) {
    (void)a;
    int stable[B_COUNT], cnt[B_COUNT];
    for (int i = 0; i < B_COUNT; i++) { gpio_config_t g = {.pin_bit_mask = 1ULL << BPIN[i], .mode = GPIO_MODE_INPUT, .pull_up_en = GPIO_PULLUP_ENABLE}; gpio_config(&g); stable[i] = 1; cnt[i] = 0; }
    for (;;) {
        for (int i = 0; i < B_COUNT; i++) {
            int v = gpio_get_level(BPIN[i]);
            if (v != stable[i]) {
                if (++cnt[i] >= 3) {
                    stable[i] = v; cnt[i] = 0;
                    if (v == 0) { /* press */
                        LOCK();
                        bool was_off = g_power == FW_POWER_OFF;
                        g_last_input = now_ms();
                        if (!was_off && !g_aw_active) { strlcpy(g_expr, "happy", sizeof g_expr); g_expr_until = now_ms() + 1500; play(T_CHIRP); }
                        UNLOCK();
                        if (!was_off) { int b = i; xQueueSend(g_btnq, &b, 0); }
                    }
                }
            } else cnt[i] = 0;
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
    cJSON *aw = cJSON_GetObjectItem(j, "awakened");
    if (cJSON_IsTrue(aw) && !g_awakened) { g_awakened = true; cfg_set_awakened(true); } /* creature already awake: do not replay */
    UNLOCK();
    cJSON_Delete(j);
    ESP_LOGI(TAG, "state synced: species=%s awakened=%d", g_species, g_awakened);
}

static void net_task(void *a) {
    (void)a;
    uint64_t after = 0;
    uint32_t last_hb = 0;
    bool synced = false;
    for (;;) {
        if (!net_up()) { vTaskDelay(pdMS_TO_TICKS(500)); synced = false; continue; }
        if (!synced) { sync_state(); synced = true; }
        int b;
        while (xQueueReceive(g_btnq, &b, 0) == pdTRUE) { char p[48]; snprintf(p, sizeof p, "{\"button\":\"%s\"}", BNAME[b]); post_event("BUTTON_PRESSED", p); }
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
        vTaskDelay(pdMS_TO_TICKS(g_power == FW_POWER_ACTIVE ? 1000 : 5000));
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
    g_btnq = xQueueCreate(8, sizeof(int));
    g_soundq = xQueueCreate(4, sizeof(const note_t *));
    fw_policy_default(&g_pol);
    g_awakened = g_cfg.awakened;
    strlcpy(g_species, g_cfg.species, sizeof g_species);
    if (g_cfg.outfit_json[0]) load_outfit_json(g_cfg.outfit_json);
    parse_tint(g_cfg.tint);
    g_last_input = now_ms();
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
    xTaskCreate(render_task, "render", 6144, NULL, 5, NULL);
    if (cfg_ready()) {
        net_wifi_start();
        xTaskCreate(net_task, "net", 10240, NULL, 4, NULL);
    } else ESP_LOGW(TAG, "not provisioned: use the serial console (`help`)");
}
