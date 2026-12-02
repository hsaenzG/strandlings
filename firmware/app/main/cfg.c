#include "cfg.h"
#include <string.h>
#include "nvs.h"
#include "nvs_flash.h"

cfg_t g_cfg;
#define NS "strandlings"

static void rd(nvs_handle_t h, const char *k, char *dst, size_t cap) {
    size_t n = cap;
    if (nvs_get_str(h, k, dst, &n) != ESP_OK) dst[0] = 0;
}

void cfg_load(void) {
    memset(&g_cfg, 0, sizeof g_cfg);
    nvs_handle_t h;
    if (nvs_open(NS, NVS_READONLY, &h) != ESP_OK) return;
    rd(h, "ssid", g_cfg.ssid, sizeof g_cfg.ssid);
    rd(h, "pass", g_cfg.pass, sizeof g_cfg.pass);
    rd(h, "api", g_cfg.api, sizeof g_cfg.api);
    rd(h, "id", g_cfg.id, sizeof g_cfg.id);
    rd(h, "token", g_cfg.token, sizeof g_cfg.token);
    rd(h, "outfit", g_cfg.outfit_json, sizeof g_cfg.outfit_json);
    rd(h, "species", g_cfg.species, sizeof g_cfg.species);
    rd(h, "tint", g_cfg.tint, sizeof g_cfg.tint);
    rd(h, "name", g_cfg.name, sizeof g_cfg.name);
    uint8_t a = 0;
    nvs_get_u8(h, "awakened", &a);
    g_cfg.awakened = a != 0;
    nvs_close(h);
}

void cfg_set_str(const char *key, const char *val) {
    nvs_handle_t h;
    if (nvs_open(NS, NVS_READWRITE, &h) != ESP_OK) return;
    nvs_set_str(h, key, val);
    nvs_commit(h);
    nvs_close(h);
    cfg_load();
}

void cfg_set_awakened(bool v) {
    nvs_handle_t h;
    if (nvs_open(NS, NVS_READWRITE, &h) != ESP_OK) return;
    nvs_set_u8(h, "awakened", v ? 1 : 0);
    nvs_commit(h);
    nvs_close(h);
    g_cfg.awakened = v;
}

bool cfg_ready(void) { return g_cfg.ssid[0] && g_cfg.api[0] && g_cfg.id[0] && g_cfg.token[0]; }

bool cfg_set_blob(const char *key, const void *data, size_t len) {
    nvs_handle_t h;
    if (nvs_open(NS, NVS_READWRITE, &h) != ESP_OK) return false;
    bool ok = nvs_set_blob(h, key, data, len) == ESP_OK && nvs_commit(h) == ESP_OK;
    nvs_close(h);
    return ok;
}

bool cfg_get_blob(const char *key, void *out, size_t *len) {
    nvs_handle_t h;
    if (nvs_open(NS, NVS_READONLY, &h) != ESP_OK) return false;
    bool ok = nvs_get_blob(h, key, out, len) == ESP_OK;
    nvs_close(h);
    return ok;
}
