/* Text helpers (portable C): UTF-8 decoding, pixel widths and line breaking for the OLED.
 * ASCII uses the 5x7 font drawn by the app (6 px advance). Hiragana, katakana and a few marks use the Misaki 8x8
 * font (8 px advance). Anything else (kanji, emoji) is shown as '?'. */
#pragma once
#include <stdint.h>

/* Next code point; advances *s. Returns 0 at the end of the string. Invalid UTF-8 yields U+FFFD and skips one byte. */
uint32_t fwt_next(const char **s);
/* Horizontal advance in pixels of a code point as it will be drawn. */
int fwt_advance(uint32_t cp);
/* 8 rows (top first, bit 7 = leftmost) for kana and marks, NULL for everything else. */
const uint8_t *fwt_kana(uint32_t cp);
/* Width of the whole string in pixels. */
int fwt_width(const char *s);
/* Bytes of `s` that fit in max_px, breaking at the last space when the text does not fit entirely.
 * At least one character is always taken so callers always make progress. */
int fwt_fit(const char *s, int max_px);
