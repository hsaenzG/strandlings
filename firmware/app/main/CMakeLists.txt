idf_component_register(
    SRCS "app_main.c" "oled.c" "cfg.c" "net.c" "../../core/fw_core.c" "../../core/fw_runner.c" "../../core/fw_text.c" "../../core/assets_gen.c"
    INCLUDE_DIRS "." "../../core"
    REQUIRES nvs_flash esp_driver_i2c esp_driver_gpio esp_driver_ledc esp_driver_usb_serial_jtag esp_timer
             esp_wifi esp_netif esp_event esp_http_client esp_http_client mbedtls json esp-tls
)
