/* Provisioning data lives in NVS (namespace "strandlings"). Nothing secret is ever compiled into the image. */
#pragma once
#include <stdbool.h>
#include <stddef.h>
typedef struct {
    char ssid[33], pass[65], api[160], id[48], token[80];
    char outfit_json[256]; /* cached equipped map from the backend, e.g. {"head":"crown"} */
    char species[16], tint[8], name[72];
    bool awakened;
} cfg_t;
extern cfg_t g_cfg;
void cfg_load(void);
void cfg_set_str(const char *key, const char *val);
void cfg_set_awakened(bool v);
bool cfg_ready(void); /* wifi + api + id + token all present */
/* Small binary values (the runner world and progress). */
bool cfg_set_blob(const char *key, const void *data, size_t len);
bool cfg_get_blob(const char *key, void *out, size_t *len);
