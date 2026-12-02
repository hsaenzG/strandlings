#include "fw_text.h"

#include <string.h>

#include "kana_font.h"

uint32_t fwt_next(const char **s) {
    const unsigned char *p = (const unsigned char *)*s;
    if (!*p) return 0;
    uint32_t cp;
    int extra;
    if (*p < 0x80) { cp = *p; extra = 0; }
    else if ((*p & 0xE0) == 0xC0) { cp = *p & 0x1F; extra = 1; }
    else if ((*p & 0xF0) == 0xE0) { cp = *p & 0x0F; extra = 2; }
    else if ((*p & 0xF8) == 0xF0) { cp = *p & 0x07; extra = 3; }
    else { *s += 1; return 0xFFFD; }
    for (int i = 1; i <= extra; i++) {
        if ((p[i] & 0xC0) != 0x80) { *s += i; return 0xFFFD; } /* truncated sequence (also stops at the terminator) */
        cp = (cp << 6) | (p[i] & 0x3F);
    }
    *s += extra + 1;
    return cp;
}

const uint8_t *fwt_kana(uint32_t cp) {
    if (cp > 0xFFFF) return NULL;
    int lo = 0, hi = KANA_COUNT - 1;
    while (lo <= hi) {
        int mid = (lo + hi) / 2;
        if (KANA_CP[mid] == cp) return KANA_BITS[mid];
        if (KANA_CP[mid] < cp) lo = mid + 1; else hi = mid - 1;
    }
    return NULL;
}

int fwt_advance(uint32_t cp) { return fwt_kana(cp) ? 8 : 6; }

int fwt_width(const char *s) {
    int w = 0;
    uint32_t cp;
    while ((cp = fwt_next(&s)) != 0) w += fwt_advance(cp);
    return w;
}

int fwt_fit(const char *s, int max_px) {
    const char *p = s;
    int w = 0;
    const char *last_space = NULL;
    for (;;) {
        const char *q = p;
        uint32_t cp = fwt_next(&q);
        if (!cp) return (int)(p - s); /* everything fits */
        int adv = fwt_advance(cp);
        if (w + adv > max_px && p != s) {
            if (last_space && last_space > s) return (int)(last_space - s);
            return (int)(p - s);
        }
        if (cp == ' ') last_space = p;
        w += adv;
        p = q;
    }
}
