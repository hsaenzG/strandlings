#include "net.h"
#include <string.h>
#include "cfg.h"
#include "esp_crt_bundle.h"
#include "esp_event.h"
#include "esp_http_client.h"
#include "esp_log.h"
#include "esp_netif.h"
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

int net_request(const char *method, const char *path, const char *body, char *out, int cap) {
    char url[256];
    snprintf(url, sizeof url, "%s%s", g_cfg.api, path);
    rx_t rx = {out, cap, 0};
    if (out && cap) out[0] = 0;
    esp_http_client_config_t c = {.url = url, .timeout_ms = 6000, .event_handler = on_http, .user_data = &rx,
                                  .crt_bundle_attach = esp_crt_bundle_attach, .buffer_size = 1024, .buffer_size_tx = 1024};
    esp_http_client_handle_t h = esp_http_client_init(&c);
    if (!h) return -1;
    esp_http_client_set_method(h, strcmp(method, "POST") == 0 ? HTTP_METHOD_POST : HTTP_METHOD_GET);
    esp_http_client_set_header(h, "x-device-token", g_cfg.token);
    if (body) {
        esp_http_client_set_header(h, "Content-Type", "application/json");
        esp_http_client_set_post_field(h, body, (int)strlen(body));
    }
    esp_err_t e = esp_http_client_perform(h);
    int st = e == ESP_OK ? esp_http_client_get_status_code(h) : -1;
    if (e != ESP_OK) ESP_LOGW(TAG, "%s %s failed: %s", method, path, esp_err_to_name(e));
    esp_http_client_cleanup(h);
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
