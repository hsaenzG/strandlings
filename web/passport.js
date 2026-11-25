import { apiUrl } from '/lib/api.js';
import { loadAll, compose, draw, getCatalog } from '/lib/sprites.js';
import { pose } from '/lib/anim.js';

const $ = (id) => document.getElementById(id);
const li = (t) => { const e = document.createElement('li'); e.textContent = t; return e; };
const fill = (id, items, empty) => $(id).replaceChildren(...(items.length ? items.map(li) : [li(empty)]));
const date = (ts) => new Date(ts).toLocaleString();

const pid = location.pathname.split('/').pop();
await loadAll();
const r = await fetch(apiUrl(`/api/public/${pid}`));
if (!r.ok) { document.body.textContent = 'This passport is not public.'; throw new Error('not public'); }
const p = await r.json();
document.title = `${p.name} · Strandling passport`;
$('name').textContent = p.name; $('serial').textContent = p.serial_number;
$('meta').textContent = `${p.personality} ${p.species} · ${p.event} · ${p.edition} · activated ${p.activated_at ? date(p.activated_at) : 'not yet'}`;
$('outfit').textContent = 'Wearing: ' + (p.outfit.map((i) => i.name).join(', ') || 'nothing yet');
fill('ach', p.achievements.map((a) => `${a.name} · ${date(a.unlocked_at)}`), 'None yet');
fill('col', p.collectibles.map((c) => `${c.name} (${c.rarity})`), 'None yet');
fill('quests', p.quests.map((q) => `${q.title} with ${q.with} · ${date(q.completed_at)}`), 'None yet');
fill('friends', p.friends.map((f) => f.name + (f.serial_number ? ` (${f.serial_number})` : '')), 'None yet');
fill('timeline', p.timeline.map((t) => `${date(t.ts)} · ${t.text}`), 'Nothing yet');
fill('memories', p.memories.map((m) => m.text), 'The owner has not shared any memories');
$('qr').src = apiUrl(`/api/public/${pid}/qr.png`);
const c = await fetch(apiUrl(`/api/public/${pid}/card/square.png`));
if (c.ok) { $('card').src = URL.createObjectURL(await c.blob()); $('cardbox').classList.remove('hidden'); }

const outfit = Object.fromEntries(p.outfit.map((i) => [i.slot, i.item_id]));
const ctx = $('char').getContext('2d');
const t0 = Date.now();
setInterval(() => {
  const ms = Date.now() - t0;
  const ps = pose('dance', ms % 12000 < 6000 ? 0 : ms, { motion: ms % 12000 < 6000 ? 'still' : 'bounce', expression: ms % 12000 < 6000 ? 'happy' : 'excited' });
  ctx.clearRect(0, 0, 192, 192);
  draw(ctx, compose(p.species, outfit, ps.frame, ps.expression, null, null), 0, ps.dy * 6, 6, { body: p.tint });
}, 100);
