/* Minimal SSD1306 128x64 I2C driver (written from the SSD1306 datasheet command set). */
#pragma once
#include <stdbool.h>
#include <stdint.h>
#include "esp_err.h"
#include "driver/i2c_master.h"

esp_err_t oled_init(i2c_master_bus_handle_t bus, uint8_t addr, bool flip);
esp_err_t oled_show(const uint8_t *fb /* 1024 bytes, page-addressed */);
esp_err_t oled_contrast(uint8_t c);
esp_err_t oled_power(bool on);
esp_err_t oled_tune(uint8_t d5, uint8_t da, uint8_t d9, uint8_t db);
