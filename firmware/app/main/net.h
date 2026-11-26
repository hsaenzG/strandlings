#pragma once
#include <stdbool.h>
void net_wifi_start(void);
bool net_up(void);
/* Returns HTTP status or -1 on transport error. `out` is NUL-terminated. */
int net_request(const char *method, const char *path, const char *body, char *out, int cap);
