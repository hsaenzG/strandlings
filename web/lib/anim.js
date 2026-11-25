// Activity animation table: the same motion rules the firmware runs locally (firmware/core/activity.c).
// No model is involved in any frame. Strands only picks the high-level activity id.

const T = (ms, period) => Math.floor(ms / period);

/**
 * Pose for an activity at time `ms` since it started.
 * Returns { frame, dx, dy, expression, prop, fx, flip }.
 */
export function pose(activity, ms, def) {
  const motion = (def && def.motion) || 'still';
  const base = { frame: 0, dx: 0, dy: 0, expression: (def && def.expression) || 'neutral', prop: (def && def.prop) || null, fx: (def && def.fx) || null, flip: false };
  // blink every ~3.2 s for 120 ms unless the expression is already closed-eyed
  const blink = ms % 3200 < 120 && base.expression !== 'sleeping';
  if (blink) base.expression = base.expression === 'excited' ? 'happy' : 'sleeping';
  switch (motion) {
    case 'walk': {
      const step = T(ms, 250);
      const span = 34;
      const phase = (ms / 40) % (span * 2);
      const x = phase < span ? phase : span * 2 - phase;
      return { ...base, frame: step, dx: Math.round(x) - 17, dy: 0, flip: phase >= span };
    }
    case 'bounce': {
      const up = T(ms, 200) % 2 === 0;
      return { ...base, frame: T(ms, 200), dy: up ? -2 : 0 };
    }
    default: {
      // breathing: slow 2-frame toggle
      return { ...base, frame: T(ms, 900) };
    }
  }
}

/** Awakening timeline (ms): egg -> movement -> cracking -> emergence -> expression -> greeting -> serial -> accessory. */
export const AWAKENING = [
  { id: 'egg', from: 0, to: 2000 },
  { id: 'movement', from: 2000, to: 4200 },
  { id: 'cracking', from: 4200, to: 7200 },
  { id: 'emergence', from: 7200, to: 9000 },
  { id: 'expression', from: 9000, to: 11000 },
  { id: 'greeting', from: 11000, to: 15000 },
  { id: 'serial', from: 15000, to: 17500 },
  { id: 'accessory', from: 17500, to: 21000 },
];
export const AWAKENING_MS = 21000;

export function awakeningStage(ms) {
  return AWAKENING.find((s) => ms >= s.from && ms < s.to) || null;
}

/** Egg sprite id for the time in the sequence. */
export function eggSprite(ms) {
  if (ms < 2000) return ms % 1000 < 500 ? 'egg/egg-0' : 'egg/egg-wobble-l';
  if (ms < 4200) return Math.floor(ms / 140) % 2 ? 'egg/egg-wobble-l' : 'egg/egg-wobble-r';
  if (ms < 5200) return 'egg/egg-crack-1';
  if (ms < 6200) return 'egg/egg-crack-2';
  return 'egg/egg-crack-3';
}
