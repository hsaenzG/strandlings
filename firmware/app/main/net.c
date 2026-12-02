#include "net.h"
#include <string.h>
#include "cfg.h"
#include "esp_crt_bundle.h"
#include "esp_event.h"
#include "esp_http_client.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_timer.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"

static const char *TAG = "net";
static volatile bool s_up;
static volatile bool s_scanning; /* pauses auto-reconnect so a scan can run */
bool net_up(void) { return s_up; }

static void on_wifi(void *a, esp_event_base_t base, int32_t id, void *d) {
    (void)a;
    if (base == WIFI_EVENT && id == WIFI_EVENT_STA_START) esp_wifi_connect();
    else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) {
        wifi_event_sta_disconnected_t *ev = d;
        ESP_LOGW(TAG, "wifi disconnected, reason=%d", ev ? ev->reason : -1);
        s_up = false;
        if (!s_scanning) esp_wifi_connect();
    }
    else if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) { s_up = true; ESP_LOGI(TAG, "wifi connected"); }
}

void net_wifi_start(void) {
    ESP_ERROR_CHECK(esp_netif_init());
    ESP_ERROR_CHECK(esp_event_loop_create_default());
    esp_netif_create_default_wifi_sta();
    wifi_init_config_t ic = WIFI_INIT_CONFIG_DEFAULT();
    ESP_ERROR_CHECK(esp_wifi_init(&ic));
    ESP_ERROR_CHECK(esp_event_handler_register(WIFI_EVENT, ESP_EVENT_ANY_ID, on_wifi, NULL));
    ESP_ERROR_CHECK(esp_event_handler_register(IP_EVENT, IP_EVENT_STA_GOT_IP, on_wifi, NULL));
    wifi_config_t wc = {0};
    strlcpy((char *)wc.sta.ssid, g_cfg.ssid, sizeof wc.sta.ssid);
    strlcpy((char *)wc.sta.password, g_cfg.pass, sizeof wc.sta.password);
    wc.sta.threshold.authmode = g_cfg.pass[0] ? WIFI_AUTH_WPA2_PSK : WIFI_AUTH_OPEN;
    ESP_ERROR_CHECK(esp_wifi_set_mode(WIFI_MODE_STA));
    ESP_ERROR_CHECK(esp_wifi_set_config(WIFI_IF_STA, &wc));
    esp_wifi_set_ps(WIFI_PS_MIN_MODEM);
    ESP_ERROR_CHECK(esp_wifi_start());
}

typedef struct { char *buf; int cap, len; } rx_t;

static esp_err_t on_http(esp_http_client_event_t *e) {
    rx_t *r = e->user_data;
    if (e->event_id == HTTP_EVENT_ON_DATA && r && r->buf) {
        int n = e->data_len;
        if (r->len + n > r->cap - 1) n = r->cap - 1 - r->len;
        if (n > 0) { memcpy(r->buf + r->len, e->data, n); r->len += n; r->buf[r->len] = 0; }
    }
    return ESP_OK;
}

/* One client is kept for the whole session: reusing the TLS connection removes the 1-2 s handshake from every call. */
static esp_http_client_handle_t s_cli;
static rx_t s_rx;
static char s_base[160];

static void drop_client(void) {
    if (s_cli) esp_http_client_cleanup(s_cli);
    s_cli = NULL;
}

static int request_once(const char *method, const char *url, const char *body) {
    if (!s_cli || strcmp(s_base, g_cfg.api) != 0) {
        drop_client();
        esp_http_client_config_t c = {.url = url, .timeout_ms = 6000, .event_handler = on_http, .user_data = &s_rx, .keep_alive_enable = true,
                                      .crt_bundle_attach = esp_crt_bundle_attach, .buffer_size = 1024, .buffer_size_tx = 1024};
        s_cli = esp_http_client_init(&c);
        if (!s_cli) return -1;
        strlcpy(s_base, g_cfg.api, sizeof s_base);
    } else {
        esp_http_client_set_url(s_cli, url);
    }
    esp_http_client_set_method(s_cli, strcmp(method, "POST") == 0 ? HTTP_METHOD_POST : HTTP_METHOD_GET);
    esp_http_client_set_header(s_cli, "x-device-token", g_cfg.token);
    if (body) {
        esp_http_client_set_header(s_cli, "Content-Type", "application/json");
        esp_http_client_set_post_field(s_cli, body, (int)strlen(body));
    } else {
        esp_http_client_delete_header(s_cli, "Content-Type");
        esp_http_client_set_post_field(s_cli, NULL, 0);
    }
    esp_err_t e = esp_http_client_perform(s_cli);
    if (e != ESP_OK) { ESP_LOGW(TAG, "%s failed: %s", method, esp_err_to_name(e)); return -1; }
    return esp_http_client_get_status_code(s_cli);
}

int net_request(const char *method, const char *path, const char *body, char *out, int cap) {
    char url[256];
    snprintf(url, sizeof url, "%s%s", g_cfg.api, path);
    static int logged;
    const int64_t t0 = esp_timer_get_time();
    const bool reused = s_cli != NULL;
    s_rx = (rx_t){out, cap, 0};
    if (out && cap) out[0] = 0;
    int st = request_once(method, url, body);
    if (st == -1 && reused) { /* the server may have closed an idle connection: start a fresh one once */
        drop_client();
        s_rx = (rx_t){out, cap, 0};
        if (out && cap) out[0] = 0;
        st = request_once(method, url, body);
    }
    if (st == -1) drop_client();
    if (logged < 24) { logged++; ESP_LOGI(TAG, "%s %s -> %d in %d ms (%s)", method, path, st, (int)((esp_timer_get_time() - t0) / 1000), reused ? "connection reused" : "new connection"); }
    return st;
}

void net_scan_print(void) {
    wifi_scan_config_t sc = {.show_hidden = true};
    s_scanning = true;
    esp_wifi_disconnect();
    vTaskDelay(pdMS_TO_TICKS(500));
    if (esp_wifi_scan_start(&sc, true) != ESP_OK) { printf("scan failed\r\n"); s_scanning = false; esp_wifi_connect(); return; }
    uint16_t n = 0;
    esp_wifi_scan_get_ap_num(&n);
    if (n > 20) n = 20;
    wifi_ap_record_t recs[20];
    esp_wifi_scan_get_ap_records(&n, recs);
    printf("%u network(s):\r\n", n);
    for (int i = 0; i < n; i++) printf("  [%s] ch%d %ddBm\r\n", (char *)recs[i].ssid, recs[i].primary, recs[i].rssi);
    fflush(stdout);
    s_scanning = false;
    esp_wifi_connect();
}
