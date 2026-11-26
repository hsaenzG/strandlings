#include "oled.h"
#include <string.h>

static i2c_master_dev_handle_t s_dev;

static esp_err_t cmd(const uint8_t *c, size_t n) {
    uint8_t buf[8];
    if (n > 7) return ESP_ERR_INVALID_SIZE;
    buf[0] = 0x00; /* Co=0, D/C#=0: command stream */
    memcpy(buf + 1, c, n);
    return i2c_master_transmit(s_dev, buf, n + 1, 100);
}

esp_err_t oled_init(i2c_master_bus_handle_t bus, uint8_t addr, bool flip) {
    i2c_device_config_t dc = {.dev_addr_length = I2C_ADDR_BIT_LEN_7, .device_address = addr, .scl_speed_hz = 400000};
    esp_err_t e = i2c_master_bus_add_device(bus, &dc, &s_dev);
    if (e != ESP_OK) return e;
    const uint8_t seq[][3] = {
        {0xAE, 0, 0}, {0xD5, 0x80, 1}, {0xA8, 0x3F, 1}, {0xD3, 0x00, 1}, {0x40, 0, 0}, {0x8D, 0x14, 1},
        {0x20, 0x02, 1}, /* page addressing */
        {flip ? 0xA0 : 0xA1, 0, 0}, {flip ? 0xC0 : 0xC8, 0, 0}, {0xDA, 0x12, 1}, {0x81, 0xCF, 1},
        {0xD9, 0xF1, 1}, {0xDB, 0x40, 1}, {0xA4, 0, 0}, {0xA6, 0, 0}, {0xAF, 0, 0},
    };
    for (size_t i = 0; i < sizeof seq / sizeof seq[0]; i++) {
        uint8_t b[2] = {seq[i][0], seq[i][1]};
        e = cmd(b, seq[i][2] ? 2 : 1);
        if (e != ESP_OK) return e;
    }
    return ESP_OK;
}

esp_err_t oled_show(const uint8_t *fb) {
    uint8_t buf[1 + 128];
    for (int page = 0; page < 8; page++) {
        const uint8_t set[3] = {(uint8_t)(0xB0 | page), 0x00, 0x10};
        esp_err_t e = cmd(set, 3);
        if (e != ESP_OK) return e;
        buf[0] = 0x40; /* data stream */
        memcpy(buf + 1, fb + page * 128, 128);
        e = i2c_master_transmit(s_dev, buf, sizeof buf, 100);
        if (e != ESP_OK) return e;
    }
    return ESP_OK;
}

esp_err_t oled_contrast(uint8_t c) { const uint8_t b[2] = {0x81, c}; return cmd(b, 2); }
esp_err_t oled_power(bool on) { const uint8_t b = on ? 0xAF : 0xAE; return cmd(&b, 1); }

/* Console experiment: re-send the timing/hardware config bytes (clock, COM pins, pre-charge, vcomh). */
esp_err_t oled_tune(uint8_t d5, uint8_t da, uint8_t d9, uint8_t db) {
    const uint8_t seq[][2] = {{0xD5, d5}, {0xDA, da}, {0xD9, d9}, {0xDB, db}};
    for (size_t i = 0; i < 4; i++) { esp_err_t e = cmd(seq[i], 2); if (e != ESP_OK) return e; }
    return ESP_OK;
}
