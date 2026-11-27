import { apiUrl } from '/lib/api.js';
import { loadAll, compose, draw, getCatalog } from '/lib/sprites.js';
import { pose } from '/lib/anim.js';
const $ = (id) => document.getElementById(id);
const el = (t, c, x) => { const e = document.createElement(t); if (c) e.className = c; if (x != null) e.textContent = x; return e; };
await loadAll();
let me = null, fmt = null, hash = null;
const h = () => ({ 'x-owner-token': $('otoken').value, 'content-type': 'application/json' });
const api = async (path, method = 'GET', body) => { const r = await fetch(apiUrl(`/api/owner/${$('aid').value}${path}`), { method, headers: h(), body: body ? JSON.stringify(body) : undefined }); if (!r.ok) { const j = await r.json().catch(() => ({})); throw new Error(j.error || r.status); } return r; };
async function load() {
  try { me = await (await api('/passport')).json(); } catch (e) { $('msg').textContent = e.message; return; }
  $('msg').textContent = ''; $('app').classList.remove('hidden'); sessionStorage.setItem('owner', JSON.stringify([$('aid').value, $('otoken').value]));
  $('consent').checked = me.public_consent;
  $('link').textContent = me.public_consent ? me.public_link : 'Not public';
  if (me.public_consent) { $('qr').src = apiUrl(`/api/public/${me.public_id}/qr.png`); $('qr').hidden = false; } else $('qr').hidden = true;
  $('lock').textContent = me.outfit_lock_until > Date.now() ? 'Your outfit choice is locked in; the agent will not change it for a while.' : '';
  $('inv').replaceChildren(...me.inventory.map((i) => { const it = getCatalog().itemById[i.item_id]; const b = el('button', me.equipped[it.slot] === it.id ? 'primary' : '', it.name); b.title = me.equipped[it.slot] === it.id ? 'Worn: click to take it off' : 'Click to wear'; b.onclick = async () => { if (me.equipped[it.slot] === it.id) await api('/unequip', 'POST', { slot: it.slot }); else await api('/equip', 'POST', { item_id: it.id }); load(); }; return b; }));
  $('mem').replaceChildren(...me.event_memories.map((m) => { const li = el('li'); const c = el('input'); c.type = 'checkbox'; c.checked = m.public; c.onchange = async () => { await api(`/memory/${m.id}/public`, 'POST', { public: c.checked }); }; li.append(c, el('span', null, ' ' + m.text)); return li; }));
}
$('load').onclick = load;
$('mkworld').onclick = async () => {
  $('worldmsg').textContent = 'Asking your Strandling to design a world…';
  try { const t = await (await api('/runner', 'POST', { tastes: $('tastes').value })).json(); $('worldmsg').textContent = `Created "${t.title}" (${t.source}). ${t.story} Open Game on the badge to play it.`; }
  catch (e) { $('worldmsg').textContent = `Could not create it: ${e.message}`; }
};
$('consent').onchange = async (e) => { await api('/consent', 'POST', { consent: e.target.checked }); load(); };
async function preview(f) {
  try { const r = await api(`/card/${f}`); hash = r.headers.get('x-card-sha256'); fmt = f; const blob = await r.blob(); const url = URL.createObjectURL(blob); $('preview').src = url; $('dl').href = url; $('approve').disabled = false; $('dlb').disabled = false; $('msg').textContent = ''; }
  catch (e) { $('msg').textContent = e.message; }
}
$('pv-square').onclick = () => preview('square'); $('pv-story').onclick = () => preview('story');
$('approve').onclick = async () => { const r = await (await api(`/card/${fmt}/approve`, 'POST', { sha256: hash })).json(); $('msg').textContent = `Approved. Public card URL (not posted anywhere): ${r.share_url}`; };
const ctx = $('char').getContext('2d'); const t0 = Date.now();
setInterval(() => { if (!me) return; const p = pose('idle', Date.now() - t0, { motion: 'still', expression: 'happy' }); ctx.clearRect(0, 0, 192, 192); draw(ctx, compose(me.species, me.equipped, p.frame, p.expression, null, null), 0, 0, 6, { body: me.tint || '#5eea8a' }); }, 150);
const saved = JSON.parse(sessionStorage.getItem('owner') || 'null'); if (saved) { $('aid').value = saved[0]; $('otoken').value = saved[1]; load(); }
