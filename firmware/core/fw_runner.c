#include "fw_runner.h"

const fwr_shape_t FWR_SHAPES[FWR_KINDS] = {
    {1, 6, 0, 7},   /* 0 spike */
    {0, 12, 0, 12}, /* 1 block */
    {1, 6, 0, 15},  /* 2 tall spike */
    {0, 24, 0, 0},  /* 3 gap */
    {1, 18, 0, 7},  /* 4 twin spikes */
    {0, 12, 24, 32},/* 5 hanging block */
    {1, 32, 0, 7},  /* 6 triple spikes */
    {0, 12, 0, 20}, /* 7 tower */
};
const int8_t FWR_VIS_W[FWR_KINDS] = {8, 12, 8, 24, 20, 12, 34, 12};

void fwr_reset(fwr_sim_t *s) { s->wx8 = 0; s->h8 = 0; s->vy8 = 0; s->frame = 0; }
bool fwr_on_ground(const fwr_sim_t *s) { return s->h8 == 0 && s->vy8 == 0; }
int fwr_frames(const fwr_level_t *lv) { return (lv->length_px * 8 + lv->speed8 - 1) / lv->speed8; }

static bool collides(int h8, int wx8, const fwr_level_t *lv) {
    const int hb_l = FWR_AVATAR_X + FWR_HB_X0, hb_r = hb_l + FWR_HB_W;
    const int h = h8 >> 3, scroll = wx8 >> 3;
    for (int i = 0; i < lv->n; i++) {
        const int sx = lv->obs[i].x - scroll;
        if (sx > hb_r + 40) break; /* obstacles are sorted by x */
        const fwr_shape_t *s = &FWR_SHAPES[lv->obs[i].kind % FWR_KINDS];
        if (lv->obs[i].kind == FWR_KIND_GAP) {
            if (h8 == 0 && sx + 2 <= hb_l && sx + s->w - 2 >= hb_r) return true; /* the whole hitbox is over the hole */
            continue;
        }
        const int ol = sx + s->dx, orr = ol + s->w;
        if (ol < hb_r && orr > hb_l && s->bottom < h + FWR_HB_H && s->top > h) return true;
    }
    return false;
}

fwr_outcome_t fwr_step(fwr_sim_t *s, bool jump, const fwr_level_t *lv) {
    if (jump && fwr_on_ground(s)) s->vy8 = FWR_JUMP_V0;
    if (s->h8 > 0 || s->vy8 != 0) {
        s->h8 += s->vy8;
        s->vy8 -= FWR_GRAVITY;
        if (s->h8 <= 0) { s->h8 = 0; s->vy8 = 0; }
    }
    s->wx8 += lv->speed8;
    s->frame++;
    if (collides(s->h8, s->wx8, lv)) return FWR_DEAD;
    if ((s->wx8 >> 3) >= lv->length_px) return FWR_CLEARED;
    return FWR_RUNNING;
}
