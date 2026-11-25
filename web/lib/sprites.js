import { apiUrl } from '/lib/api.js';
// Layered sprite engine for the browser (dashboard, simulator, passport).
// Mirrors crates/strandlings-core/src/render.rs `compose` so every surface draws the same layers.
// The art is 1-bit (what the SSD1306 OLED can show); color mode only tints it.

let assets = null;
let font = null;
let catalog = null;

export async function loadAll() {
  if (assets) return { assets, font, catalog };
  const [a, f, c] = await Promise.all([
    fetch('/assets/sprites.json').then((r) => r.json()),
    fetch('/assets/font5x7.json').then((r) => r.json()),
    fetch(apiUrl('/api/catalog')).then((r) => r.json()),
  ]);
  assets = a;
  font = f;
  catalog = c;
  catalog.itemById = Object.fromEntries(c.items.map((i) => [i.id, i]));
  return { assets, font, catalog };
}

export const getCatalog = () => catalog;

/** Same z-order as Rust: back, body, torso, neck, chest, face expression, face, ears, head/prop, fx. */
export function compose(species, outfit, frame, expression, prop, fx) {
  const fkey = frame % 2 === 0 ? 'a' : 'b';
  const [fx0, fy0] = assets.frames[fkey];
  const anchors = assets.species[species].anchors;
  const layers = [];
  const item = (slot) => {
    const id = outfit && outfit[slot];
    if (id && assets.sprites['item/' + id]) {
      const [ax, ay] = anchors[slot] || [0, 0];
      layers.push({ sprite: 'item/' + id, dx: fx0 + ax, dy: fy0 + ay, tint: id });
    }
  };
  item('back');
  layers.push({ sprite: `body/${species}/${fkey}`, dx: fx0, dy: fy0, tint: 'body' });
  ['torso', 'neck', 'chest'].forEach(item);
  layers.push({ sprite: `face/${species}/${expression}`, dx: fx0, dy: fy0, tint: 'face' });
  ['face', 'ears'].forEach(item);
  if (prop) {
    const [ax, ay] = anchors.head || [0, 0];
    layers.push({ sprite: 'item/' + prop, dx: fx0 + ax, dy: fy0 + ay, tint: 'body' });
  } else item('head');
  if (fx) layers.push({ sprite: 'fx/' + fx, dx: 24 + fx0, dy: 2 + fy0, tint: 'fx' });
  return layers;
}

function shade(hex, pct) {
  const n = parseInt(hex.slice(1), 16);
  const c = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => Math.round((v * pct) / 100));
  return `rgb(${c[0]},${c[1]},${c[2]})`;
}

/**
 * Draws layers. mode 'color': tinted art; mode 'oled': pure white-on-black like the real panel.
 * Pixel values: '1' lit, '0' opaque off, '.' transparent.
 */
export function draw(ctx, layers, x, y, scale, { mode = 'color', body = '#5eea8a', flip = false } = {}) {
  for (const l of layers) {
    const rows = assets.sprites[l.sprite];
    if (!rows) continue;
    let tint = '#ffffff';
    if (mode === 'color') {
      if (l.tint === 'body') tint = body;
      else if (l.tint === 'face') tint = '#f5f5f5';
      else if (l.tint === 'fx') tint = '#ffd65a';
      else tint = (catalog.itemById[l.tint] || {}).tint || '#ffffff';
    }
    const on = mode === 'oled' ? '#ffffff' : tint;
    const off = mode === 'oled' ? '#000000' : shade(tint, 22);
    for (let j = 0; j < rows.length; j++) {
      const row = rows[j];
      for (let i = 0; i < row.length; i++) {
        const c = row[i];
        if (c === '.') continue;
        ctx.fillStyle = c === '1' ? on : off;
        const px = flip ? 31 - (l.dx + i) : l.dx + i;
        ctx.fillRect(x + px * scale, y + (l.dy + j) * scale, scale, scale);
      }
    }
  }
}

export function drawSprite(ctx, id, x, y, scale, color = '#fff', off = '#000') {
  const rows = assets.sprites[id];
  if (!rows) return;
  for (let j = 0; j < rows.length; j++)
    for (let i = 0; i < rows[j].length; i++) {
      const c = rows[j][i];
      if (c === '.') continue;
      ctx.fillStyle = c === '1' ? color : off;
      ctx.fillRect(x + i * scale, y + j * scale, scale, scale);
    }
}

/** 5x7 pixel font, 6px advance. Returns the width drawn. */
export function text(ctx, s, x, y, scale, color = '#fff') {
  ctx.fillStyle = color;
  let cx = Math.round(x);
  y = Math.round(y);
  for (const ch of s.toUpperCase()) {
    const g = font[ch];
    if (g) for (let j = 0; j < 7; j++) for (let i = 0; i < 5; i++) if (g[j][i] === '1') ctx.fillRect(cx + i * scale, y + j * scale, scale, scale);
    cx += 6 * scale;
  }
  return cx - x;
}

export const textWidth = (s, scale) => Math.max(0, s.length * 6 - 1) * scale;
