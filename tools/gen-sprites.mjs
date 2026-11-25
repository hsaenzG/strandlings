#!/usr/bin/env node
// Generates assets/sprites.json: ORIGINAL 1-bit pixel art for the Strandlings.
// Target display (docs/hardware.md): SSD1306 128x64 monochrome OLED, so every sprite is
// 32x32 with three pixel values: '.' transparent, '0' opaque-off (black), '1' opaque-on (lit).
// Color builds (dashboard, simulator, share cards) map '1' to a per-layer tint; the art is the same.
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const S = 32;
const root = join(dirname(fileURLToPath(import.meta.url)), "..");

class Grid {
  constructor() { this.p = Array.from({ length: S }, () => Array(S).fill(".")); }
  set(x, y, c) { x = Math.round(x); y = Math.round(y); if (x >= 0 && y >= 0 && x < S && y < S) this.p[y][x] = c; }
  get(x, y) { return x >= 0 && y >= 0 && x < S && y < S ? this.p[y][x] : "."; }
  rect(x, y, w, h, c) { for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) this.set(x + i, y + j, c); }
  line(x0, y0, x1, y1, c) {
    const n = Math.max(Math.abs(x1 - x0), Math.abs(y1 - y0), 1);
    for (let i = 0; i <= n; i++) this.set(x0 + ((x1 - x0) * i) / n, y0 + ((y1 - y0) * i) / n, c);
  }
  rows() { return this.p.map((r) => r.join("")); }
}

// A mask is a Set of "x,y". Shapes are unioned, then filled '0' and outlined '1'.
const key = (x, y) => `${x},${y}`;
function ellipseMask(cx, cy, rx, ry) {
  const m = new Set();
  for (let y = 0; y < S; y++) for (let x = 0; x < S; x++) {
    const dx = (x - cx) / (rx + 0.5), dy = (y - cy) / (ry + 0.5);
    if (dx * dx + dy * dy <= 1) m.add(key(x, y));
  }
  return m;
}
function polyMask(pts) {
  const m = new Set();
  for (let y = 0; y < S; y++) for (let x = 0; x < S; x++) {
    let inside = false;
    for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
      const [xi, yi] = pts[i], [xj, yj] = pts[j];
      if ((yi > y) !== (yj > y) && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside;
    }
    if (inside) m.add(key(x, y));
  }
  return m;
}
const rectMask = (x, y, w, h) => { const m = new Set(); for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) m.add(key(x + i, y + j)); return m; };
const union = (...ms) => { const u = new Set(); for (const m of ms) for (const k of m) u.add(k); return u; };
const minus = (a, b) => { const u = new Set(); for (const k of a) if (!b.has(k)) u.add(k); return u; };

function paint(g, mask, { fill = "0", outline = "1" } = {}) {
  for (const k of mask) { const [x, y] = k.split(",").map(Number); g.set(x, y, fill); }
  for (const k of mask) {
    const [x, y] = k.split(",").map(Number);
    const edge = [[1, 0], [-1, 0], [0, 1], [0, -1]].some(([dx, dy]) => !mask.has(key(x + dx, y + dy)));
    if (edge) g.set(x, y, outline);
  }
}

// ---------- species bodies (no eyes / mouth: those are the face layer) ----------
const SPECIES = {
  frog: { topY: 6, eyeY: 10, eyeDx: 7, mouthY: 17, torsoDy: 0 },
  cat: { topY: 4, eyeY: 16, eyeDx: 6, mouthY: 20, torsoDy: 0 },
  ghost: { topY: 5, eyeY: 14, eyeDx: 5, mouthY: 19, torsoDy: 0 },
  fox: { topY: 3, eyeY: 15, eyeDx: 6, mouthY: 20, torsoDy: 0 },
};

function body(species, frame) {
  const g = new Grid();
  const feet = frame % 2 === 0 ? 0 : 1; // alternate foot position between frames
  if (species === "frog") {
    const m = union(ellipseMask(16, 19, 12, 9), ellipseMask(9, 10, 4, 4), ellipseMask(23, 10, 4, 4));
    paint(g, m);
    g.rect(11, 22, 10, 5, "1"); g.rect(12, 23, 8, 3, "0"); // belly
    paint(g, union(ellipseMask(8 - feet, 29, 3, 1), ellipseMask(24 + feet, 29, 3, 1)));
  } else if (species === "cat") {
    const m = union(ellipseMask(16, 19, 11, 10), polyMask([[5, 12], [6, 3], [12, 8]]), polyMask([[27, 12], [26, 3], [20, 8]]));
    paint(g, m);
    g.rect(12, 24, 8, 4, "1"); g.rect(13, 25, 6, 2, "0");
    paint(g, union(ellipseMask(10 - feet, 29, 2, 1), ellipseMask(22 + feet, 29, 2, 1)));
    g.line(27, 24, 30, 20 - feet, "1"); g.line(28, 25, 31, 21 - feet, "1");
  } else if (species === "ghost") {
    const top = ellipseMask(16, 15, 11, 10);
    const wave = new Set();
    for (let x = 5; x <= 27; x++) {
      const yb = 27 + (((x + feet * 2) % 6) < 3 ? 2 : 0);
      for (let y = 15; y <= yb; y++) wave.add(key(x, y));
    }
    paint(g, union(top, wave));
    g.line(4, 17, 2, 21, "1"); g.line(28, 17, 30, 21, "1");
  } else if (species === "fox") {
    const m = union(ellipseMask(16, 19, 12, 9), polyMask([[5, 13], [6, 1], [13, 9]]), polyMask([[27, 13], [26, 1], [19, 9]]));
    paint(g, m);
    g.rect(11, 22, 10, 6, "1"); g.rect(12, 23, 8, 4, "0");
    paint(g, union(ellipseMask(9 - feet, 29, 3, 1), ellipseMask(23 + feet, 29, 3, 1)));
    paint(g, polyMask([[26, 26], [31, 18 - feet], [31, 26], [29, 29]]));
  }
  return g;
}

// ---------- faces: eyes + mouth on a transparent 32x32 ----------
function face(species, expr) {
  const { eyeY, eyeDx, mouthY } = SPECIES[species];
  const g = new Grid();
  const lx = 16 - eyeDx, rx = 16 + eyeDx;
  const eye = (cx, mode) => {
    if (mode === "open") { g.rect(cx - 1, eyeY - 1, 3, 3, "1"); g.set(cx, eyeY, "0"); }
    else if (mode === "wide") { g.rect(cx - 2, eyeY - 2, 5, 5, "1"); g.rect(cx - 1, eyeY - 1, 3, 3, "0"); g.set(cx, eyeY, "1"); }
    else if (mode === "closed") g.line(cx - 2, eyeY + 1, cx + 2, eyeY + 1, "1");
    else if (mode === "happy") { g.set(cx - 2, eyeY + 1, "1"); g.line(cx - 1, eyeY, cx + 1, eyeY, "1"); g.set(cx + 2, eyeY + 1, "1"); }
    else if (mode === "x") { g.line(cx - 2, eyeY - 2, cx + 2, eyeY + 2, "1"); g.line(cx + 2, eyeY - 2, cx - 2, eyeY + 2, "1"); }
    else if (mode === "sad") { g.rect(cx - 1, eyeY, 3, 2, "1"); g.line(cx - 2, eyeY - 2, cx + 1, eyeY - 1, "1"); }
    else if (mode === "star") { g.rect(cx - 2, eyeY, 5, 1, "1"); g.rect(cx, eyeY - 2, 1, 5, "1"); g.set(cx, eyeY, "0"); }
    else if (mode === "dot") g.set(cx, eyeY, "1");
  };
  const mouth = (kind) => {
    const y = mouthY;
    if (kind === "smile") { g.set(14, y, "1"); g.set(15, y + 1, "1"); g.set(16, y + 1, "1"); g.set(17, y + 1, "1"); g.set(18, y, "1"); }
    else if (kind === "grin") { g.line(12, y, 20, y, "1"); g.rect(13, y + 1, 7, 1, "1"); g.rect(14, y + 2, 5, 1, "1"); }
    else if (kind === "o") { g.rect(15, y, 3, 3, "1"); g.set(16, y + 1, "0"); }
    else if (kind === "flat") g.line(14, y + 1, 18, y + 1, "1");
    else if (kind === "frown") { g.set(14, y + 1, "1"); g.set(15, y, "1"); g.set(16, y, "1"); g.set(17, y, "1"); g.set(18, y + 1, "1"); }
    else if (kind === "wavy") { g.set(13, y + 1, "1"); g.set(14, y, "1"); g.set(15, y + 1, "1"); g.set(16, y, "1"); g.set(17, y + 1, "1"); g.set(18, y, "1"); }
  };
  const table = {
    neutral: ["open", "open", "flat"], happy: ["happy", "happy", "grin"], curious: ["wide", "open", "o"],
    sleeping: ["closed", "closed", "flat"], excited: ["star", "star", "grin"], confused: ["open", "wide", "wavy"],
    celebrating: ["happy", "star", "grin"], sad: ["sad", "sad", "frown"], thinking: ["open", "open", "flat"],
    offline: ["x", "x", "flat"], wink: ["happy", "open", "smile"],
  };
  const [l, r, m] = table[expr];
  eye(lx, l); eye(rx, r); mouth(m);
  if (expr === "thinking") { g.set(26, eyeY - 6, "1"); g.rect(27, eyeY - 8, 2, 2, "1"); g.rect(29, eyeY - 12, 2, 3, "1"); }
  return g;
}
const EXPRESSIONS = ["neutral", "happy", "curious", "sleeping", "excited", "confused", "celebrating", "sad", "thinking", "offline", "wink"];

// ---------- accessories: drawn on a reference body (topY 6, eyes ~15, torso y 21-29) ----------
const ACC = {
  "genesis-crown"() { // head
    const g = new Grid();
    paint(g, polyMask([[9, 9], [9, 3], [13, 6], [16, 2], [19, 6], [23, 3], [23, 9]]));
    g.set(16, 5, "1"); g.set(9, 2, "1"); g.set(23, 2, "1");
    return g;
  },
  "space-explorer-helmet"() { // head
    const g = new Grid();
    paint(g, union(ellipseMask(16, 9, 11, 7), rectMask(5, 9, 22, 4)));
    paint(g, union(ellipseMask(16, 11, 8, 4)), { fill: "1", outline: "1" });
    g.line(11, 9, 14, 8, "0"); g.line(11, 11, 12, 10, "0"); // glint
    g.rect(15, 0, 2, 3, "1"); g.set(16, 0, "1"); // antenna
    return g;
  },
  "cloud-developer-hoodie"() { // torso
    const g = new Grid();
    paint(g, union(rectMask(6, 22, 20, 8), ellipseMask(16, 21, 10, 2)));
    g.rect(12, 26, 8, 3, "1"); g.rect(13, 27, 6, 1, "0"); // pocket
    g.line(14, 22, 14, 25, "1"); g.line(18, 22, 18, 25, "1"); // strings
    g.set(10, 24, "1"); g.set(11, 24, "1"); g.set(9, 25, "1"); g.set(12, 25, "1"); g.rect(10, 25, 2, 1, "1"); // cloud mark (original)
    return g;
  },
  "las-vegas-sunglasses"() { // face
    const g = new Grid();
    g.rect(6, 13, 9, 5, "1"); g.rect(17, 13, 9, 5, "1"); g.rect(15, 14, 2, 1, "1");
    g.line(7, 14, 9, 14, "0"); g.set(7, 15, "0"); // glint
    g.line(18, 14, 20, 14, "0"); g.set(18, 15, "0");
    g.set(8, 8, "."); g.line(3, 13, 6, 13, "1"); g.line(26, 13, 29, 13, "1");
    g.set(16, 11, "1"); g.set(15, 11, "1"); g.set(17, 11, "1"); // tiny star on bridge
    return g;
  },
  "neon-headphones"() { // ears
    const g = new Grid();
    for (let a = 0; a <= 180; a += 4) { const r = a * Math.PI / 180; const x = 16 - Math.cos(r) * 13, y = 17 - Math.sin(r) * 14; g.set(x, y, "1"); g.set(x, y + 1, "1"); }
    paint(g, rectMask(1, 14, 5, 8)); paint(g, rectMask(26, 14, 5, 8));
    g.rect(3, 16, 1, 4, "1"); g.rect(28, 16, 1, 4, "1");
    return g;
  },
  "agent-builder-backpack"() { // back (drawn BEHIND the body)
    const g = new Grid();
    paint(g, rectMask(0, 13, 8, 16)); paint(g, rectMask(24, 13, 8, 16));
    g.rect(2, 20, 4, 4, "1"); g.rect(26, 20, 4, 4, "1");
    g.line(0, 16, 7, 16, "1"); g.line(24, 16, 31, 16, "1");
    return g;
  },
  "golden-bow-tie"() { // neck
    const g = new Grid();
    paint(g, polyMask([[10, 20], [10, 26], [16, 23]])); paint(g, polyMask([[22, 20], [22, 26], [16, 23]]));
    g.rect(15, 22, 3, 3, "1");
    return g;
  },
  "genesis-commemorative-badge"() { // chest
    const g = new Grid();
    paint(g, ellipseMask(10, 26, 3, 3));
    g.set(10, 26, "1"); g.set(10, 25, "1"); g.set(9, 26, "1"); g.set(11, 26, "1"); g.set(10, 27, "1"); // star mark
    g.line(8, 22, 10, 23, "1"); g.line(12, 22, 10, 23, "1");
    return g;
  },
  "prop-nightcap"() { // head (temporary sleeping prop, not a collectible)
    const g = new Grid();
    paint(g, polyMask([[8, 9], [10, 4], [18, 3], [24, 6], [27, 12], [24, 9]]));
    g.rect(26, 11, 3, 3, "1"); g.rect(27, 12, 1, 1, "0");
    g.line(8, 9, 23, 9, "1");
    return g;
  },
};

// ---------- 8x8 effects drawn near the character ----------
function fx(kind) {
  const g = new Grid();
  const put = (rows, ox, oy) => rows.forEach((r, j) => [...r].forEach((c, i) => c !== "." && g.set(ox + i, oy + j, c)));
  if (kind === "zzz") put(["111", "..1", ".1.", "111"], 0, 0);
  if (kind === "note") put([".111", ".1.1", ".1.1", "11.1", "11.."], 0, 0);
  if (kind === "heart") put([".1.1.", "11111", "11111", ".111.", "..1.."], 0, 0);
  if (kind === "sparkle") put(["..1..", "..1..", "11111", "..1..", "..1.."], 0, 0);
  if (kind === "ball") { paint(g, ellipseMask(3, 3, 3, 3)); g.line(0, 3, 6, 3, "1"); }
  if (kind === "exclaim") put(["1", "1", "1", ".", "1"], 0, 0);
  if (kind === "wave") put(["1...1", ".1.1.", "..1..", ".1.1.", "1...1"], 0, 0);
  return g;
}
const FX = ["zzz", "note", "heart", "sparkle", "ball", "exclaim", "wave"];

// ---------- egg frames ----------
function egg(stage) {
  const g = new Grid();
  const shell = union(ellipseMask(16, 17, 9, 12));
  paint(g, shell);
  for (let y = 9; y < 25; y++) for (let x = 9; x < 24; x++) if (shell.has(key(x, y)) && ((x * 7 + y * 3) % 11 === 0) && g.get(x, y) === "0") g.set(x, y, "1"); // speckles
  const zig = (x0, y0, n) => { let x = x0, y = y0; for (let i = 0; i < n; i++) { g.set(x, y, "1"); x += i % 2 ? -1 : 1; y += 1; g.set(x, y, "1"); } };
  if (stage >= 3) zig(15, 8, 7);
  if (stage >= 4) { zig(12, 14, 6); zig(18, 15, 7); }
  if (stage >= 5) { for (let x = 8; x < 25; x++) for (let y = 8; y <= 15; y++) if ((x + y) % 2 === 0) g.set(x, y, "."); }
  return g;
}
const EGG_FRAMES = ["egg-0", "egg-wobble-l", "egg-wobble-r", "egg-crack-1", "egg-crack-2", "egg-crack-3"];
function eggFrame(name) {
  const stage = { "egg-0": 0, "egg-wobble-l": 0, "egg-wobble-r": 0, "egg-crack-1": 3, "egg-crack-2": 4, "egg-crack-3": 5 }[name];
  return egg(stage);
}
function shellHalves() { // bottom of the eggshell left on the floor after emergence
  const g = new Grid();
  paint(g, polyMask([[4, 30], [6, 25], [9, 28], [12, 24], [16, 28], [20, 24], [23, 28], [26, 25], [28, 30]]));
  return g;
}

// ---------- assemble ----------
const sprites = {};
const species = {};
for (const [sp, p] of Object.entries(SPECIES)) {
  species[sp] = {
    bodies: ["a", "b"].map((f) => `body/${sp}/${f}`),
    anchors: { // [dx, dy] offsets of each accessory slot relative to the reference body
      head: [0, p.topY - 6], face: [0, p.eyeY - 15], ears: [0, 0], torso: [0, 0], neck: [0, 0], chest: [0, 0], back: [0, 0],
    },
    eye_y: p.eyeY,
  };
  sprites[`body/${sp}/a`] = body(sp, 0).rows();
  sprites[`body/${sp}/b`] = body(sp, 1).rows();
  for (const e of EXPRESSIONS) sprites[`face/${sp}/${e}`] = face(sp, e).rows();
}
const items = {};
for (const [id, fn] of Object.entries(ACC)) { sprites[`item/${id}`] = fn().rows(); items[id] = `item/${id}`; }
for (const k of FX) sprites[`fx/${k}`] = fx(k).rows();
for (const n of EGG_FRAMES) sprites[`egg/${n}`] = eggFrame(n).rows();
sprites["egg/shell"] = shellHalves().rows();

const manifest = {
  schema_version: 1,
  size: S,
  display: { width: 128, height: 64, controller: "SSD1306", color: "monochrome", status: "from official Kconfig defaults; physical check pending" },
  pixel_values: { ".": "transparent", "0": "opaque, off", "1": "opaque, lit" },
  frames: { a: [0, 0], b: [0, 1] }, // per-frame [dx,dy] applied to every layer so accessories follow the motion
  z_order: ["back", "body", "torso", "neck", "chest", "face-expr", "face", "ears", "head", "fx"],
  slots: ["head", "face", "ears", "torso", "neck", "chest", "back"],
  expressions: EXPRESSIONS,
  egg_frames: EGG_FRAMES.map((n) => `egg/${n}`),
  fx: FX.map((n) => `fx/${n}`),
  species,
  items,
  sprites,
};
writeFileSync(join(root, "assets", "sprites.json"), JSON.stringify(manifest));
writeFileSync(join(root, "assets", "sprites.pretty.txt"), Object.entries(sprites).map(([k, r]) => `## ${k}\n${r.join("\n")}`).join("\n\n"));
console.log(`sprites: ${Object.keys(sprites).length}; bytes (1bpp+mask) ~ ${Object.keys(sprites).length * (S * S / 8) * 2}`);
