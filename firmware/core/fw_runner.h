/* Runner mission physics (portable C). Mirrors crates/strandlings-core/src/runner.rs exactly: integer-only,
 * 25 fps, heights and speeds in 1/8 pixel. The Rust tests write a golden trace that tests/test_core.c replays here. */
#pragma once
#include <stdbool.h>
#include <stdint.h>

#define FWR_LEVELS 5
#define FWR_MAX_OBS 80
#define FWR_FPS 25
#define FWR_AVATAR_X 24
#define FWR_HB_X0 3
#define FWR_HB_W 10
#define FWR_HB_H 12
#define FWR_JUMP_V0 44
#define FWR_GRAVITY 4
#define FWR_KIND_GAP 3
#define FWR_KINDS 8

typedef struct { int16_t x; uint8_t kind; } fwr_obs_t;
typedef struct { int speed8; int length_px; int n; fwr_obs_t obs[FWR_MAX_OBS]; } fwr_level_t;
typedef struct { int wx8, h8, vy8, frame; } fwr_sim_t;
typedef enum { FWR_RUNNING, FWR_DEAD, FWR_CLEARED } fwr_outcome_t;

/* Collision box (x offset, width, bottom, top above the ground) and drawn width of each obstacle kind. */
typedef struct { int8_t dx, w, bottom, top; } fwr_shape_t;
extern const fwr_shape_t FWR_SHAPES[FWR_KINDS];
extern const int8_t FWR_VIS_W[FWR_KINDS];

void fwr_reset(fwr_sim_t *s);
bool fwr_on_ground(const fwr_sim_t *s);
fwr_outcome_t fwr_step(fwr_sim_t *s, bool jump, const fwr_level_t *lv);
int fwr_frames(const fwr_level_t *lv);
