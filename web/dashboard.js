import { apiUrl, eventsConfig } from '/lib/api.js';
import { loadAll, compose, draw, getCatalog } from '/lib/sprites.js';
import { pose } from '/lib/anim.js';

const $ = (id) => document.getElementById(id);
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };

let state = null;
let offset = 0; // serverNow - Date.now()
let lastSeq = 0;
const cards = new Map();
const lit = new Map();
const glow = new Map();
let refreshTimer = null;
const lanes = new Map();   // agent id -> { root, ul, now }
const laneLog = new Map(); // agent id -> number of entries kept
let selected = null;

// ---------------------------------------------------------------- data

async function refresh() {
  const r = await fetch(apiUrl('/api/state'));
  state = await r.json();
  offset = state.now - Date.now();
  renderCounters();
  renderCreatures();
  renderQuests();
  $('brain').textContent = state.brain === 'strands' ? 'Strands · Bedrock' : 'Offline rules';
  const fresh = state.events.filter((e) => e.seq > lastSeq);
  const quiet = lastSeq === 0;
  fresh.forEach((e) => { addEvent(e, quiet); lastSeq = Math.max(lastSeq, e.seq); });
  if (quiet) lastSeq = Math.max(lastSeq, state.last_seq || 0);
}
const scheduleRefresh = () => { clearTimeout(refreshTimer); refreshTimer = setTimeout(refresh, 150); };

function onEvent(ev) {
  if (ev.seq <= lastSeq) return;
  lastSeq = ev.seq;
  addEvent(ev, false);
  scheduleRefresh();
}

function connect() {
  const cfg = eventsConfig();
  if (cfg) return connectAppSync(cfg);
  const es = new EventSource(apiUrl('/api/stream'));
  es.onopen = () => $('conn').classList.add('on');
  es.onerror = () => $('conn').classList.remove('on');
  es.addEventListener('event', (m) => onEvent(JSON.parse(m.data)));
}

// AppSync Events over WebSocket (protocol: connection_init, connection_ack, subscribe, data). Reconnects forever.
function connectAppSync(cfg) {
  const auth = { 'x-api-key': cfg.apiKey, host: cfg.httpDns };
  const header = btoa(JSON.stringify(auth)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const ws = new WebSocket(`wss://${cfg.realtimeDns}/event/realtime`, ['aws-appsync-event-ws', `header-${header}`]);
  ws.onopen = () => ws.send(JSON.stringify({ type: 'connection_init' }));
  ws.onmessage = (m) => {
    const msg = JSON.parse(m.data);
    if (msg.type === 'connection_ack') {
      ws.send(JSON.stringify({ type: 'subscribe', id: crypto.randomUUID(), channel: cfg.channel || '/dashboard/events', authorization: auth }));
    } else if (msg.type === 'subscribe_success') {
      $('conn').classList.add('on');
    } else if (msg.type === 'data') {
      const raw = msg.event ?? (msg.events && msg.events[0]);
      try { onEvent(typeof raw === 'string' ? JSON.parse(raw) : raw); } catch { /* ignore malformed */ }
    }
  };
  ws.onclose = ws.onerror = () => { $('conn').classList.remove('on'); setTimeout(() => connectAppSync(cfg), 3000); };
}

// ---------------------------------------------------------------- per-badge action lanes

// What each badge did, in order. Social events show in both badges' lanes.
const LANE_KINDS = new Set(['awakened', 'interaction', 'discovered', 'introduced', 'friendship_established', 'compliment', 'quest_proposed', 'quest_decision', 'quest_progress', 'item_granted', 'item_equipped', 'achievement_unlocked', 'activity_started', 'exchange_proposed', 'inference_denied', 'device_reset', 'tool_invoked', 'command_queued', 'command_acked']);
function laneText(ev) {
  const k = ev.kind;
  if (k === 'tool_invoked') return `tool ${ev.data.tool} ${ev.data.ok ? '✓' : '✗'} ${ev.data.latency_ms}ms`;
  if (k === 'command_queued') return `→ badge: ${ev.data.actions.join('+')}`;
  if (k === 'command_acked') return `badge executed ${ev.data.actions.join('+')} (${ev.data.latency_ms}ms)`;
  return fmt[k] ? fmt[k](ev) : k;
}
function logForBadges(ev, quiet) {
  if (!LANE_KINDS.has(ev.kind)) return;
  const text = laneText(ev);
  for (const id of new Set([ev.agent_id, ev.other].filter(Boolean))) laneAdd(id, ev, text, quiet);
}
function ensureLane(c) {
  let l = lanes.get(c.agent_id);
  if (!l) {
    const root = el('div', 'lane'); const h = el('h3'); const name = el('span'); const serial = el('em'); h.append(name, serial);
    const now = el('div', 'now'); const ul = el('ul');
    root.append(h, now, ul); h.onclick = () => select(c.agent_id);
    $('lanes').append(root);
    l = { root, name, serial, now, ul }; lanes.set(c.agent_id, l);
  }
  return l;
}
function updateLane(c) {
  const l = lanes.get(c.agent_id); if (!l) return;
  l.name.textContent = c.name; l.serial.textContent = c.serial_number;
  const a = c.activity;
  l.now.textContent = a ? `now: ${a.activity.replaceAll('_', ' ')}` : 'now: waking up';
  l.root.classList.toggle('sel', c.agent_id === selected);
}
function laneAdd(id, ev, text, quiet) {
  let l = lanes.get(id);
  if (!l) { const c = state && state.creatures.find((x) => x.agent_id === id); if (!c) return; l = ensureLane(c); }
  const li = el('li', quiet ? '' : 'new'); li.append(el('time', null, time(ev.ts)), el('span', null, text));
  if (ev.kind !== 'tool_invoked' && ev.kind !== 'command_queued' && ev.kind !== 'command_acked') li.append(sourceChip(ev.source));
  l.ul.prepend(li);
  while (l.ul.children.length > 40) l.ul.lastChild.remove();
}

// ---------------------------------------------------------------- choose a badge and send it an interaction

const ACTIONS = [['dance', 'Dance'], ['wave_at_nearby', 'Wave'], ['sleep', 'Sleep'], ['walk', 'Walk'], ['explore', 'Explore'], ['admire_collectible', 'Admire'], ['try_on_accessory', 'Try on']];
function select(id) { selected = id; renderControls(); for (const [cid, c] of cards) c.root.classList.toggle('sel', cid === id); for (const [lid, l] of lanes) l.root.classList.toggle('sel', lid === id); }
let ctlFor;
function renderControls() {
  if (ctlFor === selected && $('ctl-btns').children.length) return; // keep the buttons stable between refreshes
  ctlFor = selected;
  const known = new Set(getCatalog().activities.map((a) => a.id));
  $('ctl-who').replaceChildren(document.createTextNode(selected ? 'Send to ' : 'Select a badge'), ...(selected ? [Object.assign(el('b'), { textContent: nm(selected) })] : []));
  $('ctl-btns').replaceChildren(...ACTIONS.filter(([id]) => known.has(id)).map(([id, label]) => {
    const b = el('button', 'act', label); b.disabled = !selected; b.onclick = () => interact(id, label); return b;
  }));
}
async function interact(activity, label) {
  const msg = $('ctl-msg'); const who = selected; if (!who) return;
  if (!tok()) { msg.className = 'note bad'; msg.textContent = 'Enter the presenter token first (press P).'; return; }
  msg.className = 'note'; msg.textContent = '…';
  const r = await admin(`/devices/${who}/activity`, 'POST', { activity });
  if (r.ok) { msg.className = 'note ok'; msg.textContent = `✓ ${nm(who)}: ${label.toLowerCase()}`; scheduleRefresh(); }
  else { msg.className = 'note bad'; msg.textContent = r.status === 401 ? 'Wrong or missing presenter token (press P).' : `✗ ${(r.body && (r.body.error || r.body.message)) || r.status}`; }
}

// ---------------------------------------------------------------- rendering

function renderCounters() {
  const t = state.totals;
  const items = [['Activated', t.activated], ['Friendships', t.friendships], ['Quests completed', t.quests_completed], ['Collectibles unlocked', t.collectibles_unlocked], ['Achievements', t.achievements_unlocked]];
  const box = $('counters');
  box.replaceChildren(...items.map(([l, v]) => { const d = el('div', 'counter'); d.append(el('b', null, String(v)), el('span', null, l)); return d; }));
}

function sourceChip(s) { return el('span', 'src ' + (s || 'rules'), s || 'rules'); }

function renderCreatures() {
  const box = $('creatures');
  const awake = state.creatures.filter((c) => c.awakened);
  const ids = new Set(awake.map((c) => c.agent_id));
  box.querySelectorAll('p.note').forEach((n) => n.remove());
  for (const [id, c] of cards) if (!ids.has(id)) { c.root.remove(); cards.delete(id); }
  for (const [id, l] of lanes) if (!ids.has(id)) { l.root.remove(); lanes.delete(id); }
  if (!selected || !ids.has(selected)) selected = awake.length ? awake[0].agent_id : null;
  renderControls();
  for (const c of awake) {
    let card = cards.get(c.agent_id);
    if (!card) {
      const root = el('div', 'card');
      const canvas = el('canvas'); canvas.width = 128; canvas.height = 128;
      const h = el('h3'); const name = el('span'); const serial = el('em'); h.append(name, serial);
      const meta = el('div', 'meta'); const act = el('div', 'activity'); const chips = el('div', 'chips');
      root.append(canvas, h, meta, act, chips);
      root.onclick = () => select(c.agent_id);
      box.append(root);
      card = { root, canvas, name, serial, meta, act, chips, data: c };
      cards.set(c.agent_id, card);
    }
    card.data = c;
    card.name.textContent = c.name; card.serial.textContent = c.serial_number;
    card.meta.textContent = `${c.personality} ${c.species} · ${c.friends.length} friends · ${c.achievements} achievements`;
    const a = c.activity;
    card.act.replaceChildren(el('span', null, a ? a.activity.replaceAll('_', ' ') : 'waking up'));
    if (a) { card.act.append(sourceChip(a.source)); if (a.speech) card.act.append(el('div', 'meta', `“${a.speech}”`)); }
    card.chips.replaceChildren(...Object.values(c.equipped).map((id) => { const it = getCatalog().itemById[id]; const s = el('span', it && it.tags.includes('genesis') ? 'genesis' : '', it ? it.name : id); return s; }));
    card.root.classList.toggle('glow', (glow.get(c.agent_id) || 0) > Date.now());
    card.root.classList.toggle('sel', c.agent_id === selected);
    ensureLane(c); updateLane(c);
  }
  if (!awake.length) box.replaceChildren(el('p', 'note', 'No creature has awakened yet. Open the Presenter panel (P) to register badges, or run the demo.'));
}

function animate() {
  const cat = getCatalog();
  const now = Date.now() + offset;
  for (const [, c] of cards) {
    const d = c.data; const a = d.activity;
    const def = a ? cat.activities.find((x) => x.id === a.activity) : null;
    const p = pose(a ? a.activity : 'idle', now - (a ? a.since : now), def);
    const ctx = c.canvas.getContext('2d');
    ctx.clearRect(0, 0, 128, 128);
    const layers = compose(d.species, d.equipped, p.frame, p.expression, p.prop, p.fx);
    ctx.save();
    draw(ctx, layers, 0 + p.dx * 4, p.dy * 4, 4, { body: d.tint, flip: p.flip });
    ctx.restore();
  }
  drawGraph();
  requestAnimationFrame(() => setTimeout(animate, 90));
}

function drawGraph() {
  const cv = $('graph'); const ctx = cv.getContext('2d');
  ctx.clearRect(0, 0, cv.width, cv.height);
  if (!state) return;
  const awake = state.creatures.filter((c) => c.awakened);
  const n = awake.length; if (!n) return;
  const cx = cv.width / 2, cy = cv.height / 2, R = Math.min(cx, cy) - 55;
  const pos = new Map(awake.map((c, i) => { const ang = (i / n) * Math.PI * 2 - Math.PI / 2; return [c.agent_id, [n === 1 ? cx : cx + R * Math.cos(ang), n === 1 ? cy : cy + R * Math.sin(ang)]]; }));
  const t = Date.now() / 1000;
  ctx.lineWidth = 3;
  for (const c of awake) for (const f of c.friends) if (c.agent_id < f && pos.has(f)) {
    const [x1, y1] = pos.get(c.agent_id), [x2, y2] = pos.get(f);
    ctx.strokeStyle = '#7c5cff'; ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke();
    const k = (t % 2) / 2; ctx.fillStyle = '#ffd23f'; ctx.fillRect(x1 + (x2 - x1) * k - 3, y1 + (y2 - y1) * k - 3, 6, 6);
  }
  for (const c of awake) {
    const [x, y] = pos.get(c.agent_id);
    ctx.fillStyle = c.tint || '#5eea8a'; ctx.fillRect(x - 14, y - 14, 28, 28);
    ctx.fillStyle = '#0b0f14'; ctx.fillRect(x - 10, y - 10, 20, 20); ctx.fillStyle = c.tint || '#5eea8a'; ctx.fillRect(x - 6, y - 6, 12, 12);
    ctx.fillStyle = '#f4f6fa'; ctx.font = '14px ui-monospace,monospace'; ctx.textAlign = 'center'; ctx.fillText(c.name, x, y + 32);
    ctx.fillStyle = '#93a0b4'; ctx.font = '11px ui-monospace,monospace'; ctx.fillText(c.serial_number, x, y + 46);
  }
}

function renderQuests() {
  const box = $('quests');
  const qs = state.quests.slice(-4).reverse();
  box.replaceChildren(...qs.map((q) => {
    const d = el('div', 'quest' + (q.genesis ? ' genesis' : ''));
    d.append(el('b', null, q.title), el('span', null, `  ${q.state} · ${q.flavor_source === 'strands' ? 'written by Strands' : 'template text'}`));
    const bar = el('div', 'bar2'); const i = el('i'); i.style.width = `${Math.round((q.progress / q.steps) * 100)}%`; bar.append(i); d.append(bar);
    return d;
  }));
}

// ---------------------------------------------------------------- events

const fmt = {
  device_registered: (e) => `Registered ${e.agent_id} (${e.data.serial})`,
  awakened: (e) => `${nm(e.agent_id)} hatched: “${e.data.greeting}”`,
  interaction: (e) => `${nm(e.agent_id)} was greeted by a human`,
  discovered: (e) => `${nm(e.agent_id)} noticed ${nm(e.other)} nearby`,
  introduced: (e) => `${nm(e.agent_id)} → ${nm(e.other)}: “${e.data.message}”`,
  friendship_established: (e) => `${nm(e.agent_id)} and ${nm(e.other)} are now friends`,
  compliment: (e) => `${nm(e.agent_id)} to ${nm(e.other)}: “${e.data.text}”`,
  quest_proposed: (e) => `${nm(e.agent_id)} invited ${nm(e.other)}: ${e.data.title}`,
  quest_decision: (e) => `${nm(e.agent_id)} ${e.data.accept ? 'accepted' : 'declined'}: “${e.data.reason}”`,
  quest_started: () => 'Quest started',
  quest_progress: (e) => `${nm(e.agent_id)} step ${e.data.step + 1} ${e.data.accepted ? '✓' : '✗'}`,
  quest_completed: (e) => `Quest completed: ${e.data.title}`,
  celebration: (e) => `Synchronized celebration: ${e.data.message}`,
  item_granted: (e) => `${nm(e.agent_id)} unlocked ${e.data.name}`,
  item_equipped: (e) => `${nm(e.agent_id)} equipped ${itemName(e.data.item_id)}`,
  achievement_unlocked: (e) => `${nm(e.agent_id)} earned ${e.data.name}`,
  activity_started: (e) => `${nm(e.agent_id)} → ${e.data.activity.replaceAll('_', ' ')}${e.data.reason ? ' · ' + e.data.reason : ''}`,
  exchange_proposed: (e) => `${nm(e.agent_id)} proposed an item exchange (needs human approval)`,
  inference_denied: (e) => `${nm(e.agent_id)}: model call skipped (${e.data.reason})`,
  config_changed: () => 'Presenter changed autonomy settings',
  device_reset: (e) => `${nm(e.agent_id)} was reset for the demo`,
  demo_step: (e) => `Step ${e.data.n}: ${e.data.title}`,
};
function nm(id) { const c = state && state.creatures.find((x) => x.agent_id === id); return c ? c.name : id; }
function itemName(id) { const it = getCatalog().itemById[id]; return it ? it.name : id; }
const time = (ts) => new Date(ts).toLocaleTimeString([], { hour12: false });
function push(list, li, max = 60) { list.prepend(li); while (list.children.length > max) list.lastChild.remove(); }

function addEvent(ev, quiet) {
  const k = ev.kind;
  markLit(k);
  logForBadges(ev, quiet);
  if (k === 'tool_invoked') {
    const li = el('li'); li.append(el('time', null, time(ev.ts)), el('b', null, `${nm(ev.agent_id)}.${ev.data.tool}`), el('span', ev.data.ok ? 'ok' : 'bad', ev.data.ok ? '  ✓ ' : '  ✗ '), el('span', null, `${ev.data.latency_ms}ms  ${ev.data.summary || ''}`.slice(0, 160)));
    return push($('toolfeed'), li);
  }
  if (k === 'command_queued' || k === 'command_acked') {
    const li = el('li'); li.append(el('time', null, time(ev.ts)), el('b', null, `${nm(ev.agent_id)}`), el('span', k === 'command_acked' ? 'ok' : null, k === 'command_acked' ? `  ✓ executed ${ev.data.actions.join('+')} (${ev.data.latency_ms}ms)` : `  → ${ev.data.actions.join('+')}`));
    return push($('hwfeed'), li);
  }
  if (!fmt[k]) return;
  const li = el('li'); li.append(el('time', null, time(ev.ts)), el('span', null, fmt[k](ev)), sourceChip(ev.source));
  push($('feed'), li, 80);
  if (quiet) return;
  if (k === 'achievement_unlocked') toast('Achievement', `${nm(ev.agent_id)}: ${ev.data.name}`, '');
  if (k === 'item_granted' && ev.data.source !== 'starter') toast('Collectible unlocked', `${nm(ev.agent_id)}: ${ev.data.name}`, 'unlock');
  if (k === 'item_granted' || k === 'item_equipped' || k === 'awakened') glow.set(ev.agent_id, Date.now() + 2500);
  if (k === 'celebration') celebrate(ev);
  if (k === 'demo_step') story(ev.data.narration);
}

function toast(title, body, cls) {
  const t = el('div', 'toast ' + cls); t.append(el('b', null, title), el('div', null, body)); $('toasts').append(t);
  setTimeout(() => t.remove(), 6000);
}
let storyTimer = null;
function story(text) { const s = $('story'); s.textContent = text; s.classList.remove('hidden'); clearTimeout(storyTimer); storyTimer = setTimeout(() => s.classList.add('hidden'), 8000); }

// ---------------------------------------------------------------- celebration

function celebrate(ev) {
  const wait = Math.max(0, ev.data.start_at - (Date.now() + offset)); // same absolute start as the badges
  setTimeout(() => {
    const box = $('celebration');
    const names = [ev.agent_id, ev.other].map(nm);
    box.replaceChildren(el('h1', null, 'THE FIRST ENCOUNTER'), el('p', null, `${names[0]} & ${names[1]}`), el('p', null, ev.data.message));
    const row = el('div'); const cvs = [ev.agent_id, ev.other].map(() => { const c = el('canvas'); c.width = 128; c.height = 128; c.style.width = '220px'; row.append(c); return c; });
    box.append(row); box.classList.remove('hidden');
    const t0 = Date.now();
    const tick = () => {
      const ms = Date.now() - t0; if (ms > 12000) { box.classList.add('hidden'); return; }
      [ev.agent_id, ev.other].forEach((id, i) => {
        const d = state.creatures.find((c) => c.agent_id === id); if (!d) return;
        const p = pose('dance', ms, { motion: 'bounce', expression: 'celebrating', fx: ms % 800 < 400 ? 'heart' : 'sparkle' });
        const ctx = cvs[i].getContext('2d'); ctx.clearRect(0, 0, 128, 128);
        draw(ctx, compose(d.species, d.equipped, p.frame, p.expression, null, p.fx), 0, p.dy * 4, 4, { body: d.tint });
      });
      requestAnimationFrame(tick);
    };
    tick(); confetti(12000);
  }, wait);
}

function confetti(ms) {
  const cv = $('confetti'); cv.classList.remove('hidden'); cv.width = innerWidth; cv.height = innerHeight;
  const ctx = cv.getContext('2d'); const cols = ['#ffd23f', '#7c5cff', '#3ddc97', '#7fd8ff', '#ff5fa2'];
  const ps = Array.from({ length: 160 }, () => ({ x: Math.random() * cv.width, y: -Math.random() * cv.height, v: 2 + Math.random() * 4, s: 6 + Math.random() * 8, c: cols[(Math.random() * cols.length) | 0] }));
  const t0 = Date.now();
  (function tick() {
    ctx.clearRect(0, 0, cv.width, cv.height);
    ps.forEach((p) => { p.y += p.v; if (p.y > cv.height) p.y = -10; ctx.fillStyle = p.c; ctx.fillRect(p.x, p.y, p.s, p.s); });
    if (Date.now() - t0 < ms) requestAnimationFrame(tick); else cv.classList.add('hidden');
  })();
}

// ---------------------------------------------------------------- architecture view

const NODES = [
  ['badge', 'Badge / simulator', 'ESP32-S3 · 128×64 OLED<br>layered sprites, local schedule', ['interaction', 'command_acked', 'activity_started']],
  ['api', 'Device API', 'HTTP now · AWS IoT Core target<br>validated, versioned commands', ['command_queued', 'command_acked']],
  ['engine', 'Game engine (Rust)', 'deterministic · idempotent<br>the only writer of state', ['item_granted', 'quest_progress', 'achievement_unlocked', 'friendship_established', 'quest_completed']],
  ['agent', 'Strands Harness agent', '17 typed tools · one per creature<br>chooses, never grants', ['tool_invoked', 'quest_decision', 'introduced']],
  ['model', 'Amazon Bedrock · Nova', 'inference only for meaningful decisions<br>capped per device / hour', ['model_turn']],
];
function buildArch() { $('archbody').replaceChildren(Object.assign(el('div', 'arch'), {})); const g = $('archbody').firstChild; NODES.forEach(([id, t, d]) => { const n = el('div', 'node'); n.id = 'n-' + id; const b = el('b', null, t); const s = el('small'); s.innerHTML = d; n.append(b, s); g.append(n); }); }
function markLit(kind) { NODES.forEach(([id, , , kinds]) => { if (kinds.includes(kind)) { lit.set(id, Date.now() + 5000); const n = $('n-' + id); if (n) n.classList.add('lit'); } }); }
setInterval(() => { for (const [id, t] of lit) if (t < Date.now()) { const n = $('n-' + id); if (n) n.classList.remove('lit'); lit.delete(id); } }, 500);

// ---------------------------------------------------------------- presenter panel

const tok = () => sessionStorage.getItem('presenter-token') || '';
async function admin(path, method = 'POST', body) {
  const r = await fetch(apiUrl('/api/admin' + path), { method, headers: { 'content-type': 'application/json', authorization: 'Bearer ' + tok(), 'x-presenter-name': $('pname').value || 'presenter' }, body: body ? JSON.stringify(body) : undefined });
  const j = await r.json().catch(() => ({}));
  $('msg').textContent = `${method} ${path} → ${r.status}\n${JSON.stringify(j, null, 1).slice(0, 700)}`;
  return { ok: r.ok, status: r.status, body: j };
}
function fillSelects() {
  const cat = getCatalog();
  $('reg-personality').replaceChildren(...cat.personalities.map((p) => { const o = el('option', null, `${p.name} · ${p.personality} ${p.species}`); o.value = p.personality; return o; }));
  $('grant-item').replaceChildren(...cat.items.map((i) => { const o = el('option', null, i.name); o.value = i.id; return o; }));
  const ids = state.creatures.map((c) => c.agent_id);
  for (const s of [$('sel-a'), $('sel-b')]) { const keep = s.value; s.replaceChildren(...ids.map((i) => { const o = el('option', null, `${nm(i)} (${i})`); o.value = i; return o; })); if (keep) s.value = keep; }
}
function wirePresenter() {
  $('token').value = tok();
  $('token').addEventListener('change', (e) => sessionStorage.setItem('presenter-token', e.target.value));
  $('reg-go').onclick = async () => {
    const r = await admin('/devices', 'POST', { agent_id: $('reg-id').value, personality: $('reg-personality').value, serial: $('reg-serial').value || undefined, virtual: $('reg-virtual').checked });
    $('reg-out').textContent = r.ok ? `device_token: ${r.body.device_token}\nowner_token: ${r.body.owner_token}\nserial: ${r.body.serial_number}\n(shown once)` : JSON.stringify(r.body);
    setTimeout(refresh, 300);
  };
  document.querySelectorAll('[data-act]').forEach((b) => b.onclick = async () => {
    const a = $('sel-a').value, bId = $('sel-b').value, act = b.dataset.act;
    if (act === 'activate') await admin(`/devices/${a}/activate`);
    if (act === 'reset') await admin(`/devices/${a}/reset`);
    if (act === 'grant') await admin(`/devices/${a}/grant`, 'POST', { item_id: $('grant-item').value });
    if (act === 'proximity') await admin('/proximity', 'POST', { a, b: bId });
    if (act === 'quest') await admin('/quests/trigger', 'POST', { a, b: bId, template: 'first-encounter', autoplay: true });
    if (act === 'ambient') await admin(`/devices/${a}/ambient`);
    setTimeout(refresh, 400);
  });
  $('cfg-go').onclick = () => admin('/config', 'POST', { cloud_enabled: $('cfg-cloud').checked, offline_mode: $('cfg-offline').checked, quiet_mode: $('cfg-quiet').checked, frequency: $('cfg-freq').value, cloud_decision_interval_s: +$('cfg-interval').value, max_inferences_per_device_per_hour: +$('cfg-cap').value });
  $('demo-go').onclick = () => admin('/demo/run');
  $('audit-go').onclick = async () => { const r = await admin('/audit', 'GET'); if (r.ok) $('audit').replaceChildren(...r.body.audit.map((a) => { const li = el('li'); li.append(el('time', null, time(a.ts)), el('span', a.ok ? 'ok' : 'bad', `${a.actor} ${a.action} ${a.target || ''} ${a.ok ? '' : '✗ ' + a.detail}`)); return li; })); };
}

// ---------------------------------------------------------------- shell

function toggle(id) { $(id).classList.toggle('hidden'); if (id === 'presenter' && !$(id).classList.contains('hidden')) { fillSelects(); const c = state.config; $('cfg-cloud').checked = c.cloud_enabled; $('cfg-offline').checked = c.offline_mode; $('cfg-quiet').checked = c.quiet_mode; $('cfg-freq').value = c.frequency; $('cfg-interval').value = c.cloud_decision_interval_s; $('cfg-cap').value = c.max_inferences_per_device_per_hour; } }
function fullscreen() { document.body.classList.toggle('fs'); if (!document.fullscreenElement) document.documentElement.requestFullscreen?.().catch(() => {}); else document.exitFullscreen?.(); }
addEventListener('keydown', (e) => { if (e.target.matches('input,select,textarea')) return; const k = e.key.toLowerCase(); if (k === 'f') fullscreen(); if (k === 'p') toggle('presenter'); if (k === 'a') toggle('arch'); });
document.addEventListener('fullscreenchange', () => { if (!document.fullscreenElement) document.body.classList.remove('fs'); });
$('btn-fs').onclick = fullscreen; $('btn-pres').onclick = () => toggle('presenter'); $('btn-arch').onclick = () => toggle('arch');

await loadAll();
buildArch();
await refresh();
wirePresenter();
connect();
setInterval(refresh, eventsConfig() ? 3000 : 4000);
animate();
