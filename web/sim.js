import { apiUrl } from '/lib/api.js';
import { loadAll, compose, draw, drawSprite, text, textWidth, getCatalog } from '/lib/sprites.js';
import { pose, awakeningStage, eggSprite, AWAKENING_MS } from '/lib/anim.js';

const $ = (id) => document.getElementById(id);
const el = (tag, cls, t) => { const e = document.createElement(tag); if (cls) e.className = cls; if (t != null) e.textContent = t; return e; };
const BUTTONS = ['back', 'left', 'middle', 'right']; // the four physical buttons double as quest symbols
let soundOn = false;
let actx = null;

function beep(tone) {
  if (!soundOn) return;
  actx = actx || new AudioContext();
  const seq = { chirp: [880], hello: [523, 659, 784], success: [659, 784, 988], celebrate: [523, 659, 784, 1047, 784, 1047], error: [220] }[tone] || [440];
  seq.forEach((f, i) => { const o = actx.createOscillator(), g = actx.createGain(); o.frequency.value = f; o.type = 'square'; g.gain.value = 0.04; o.connect(g); g.connect(actx.destination); o.start(actx.currentTime + i * 0.12); o.stop(actx.currentTime + i * 0.12 + 0.1); });
}

function wrap(s, cols) {
  const out = []; let line = '';
  for (const w of s.split(' ')) { if ((line + ' ' + w).trim().length > cols) { out.push(line); line = w; } else line = (line + ' ' + w).trim(); }
  if (line) out.push(line);
  return out;
}

class Badge {
  constructor(creds, root) {
    this.id = creds.agent_id; this.token = creds.device_token; this.root = root;
    this.lastSeq = 0; this.offset = 0; this.st = null; this.equipped = {}; this.activity = null; this.directiveUntil = 0;
    this.awakening = null; this.celebration = null; this.message = null; this.exprOverride = null; this.ledOverride = null;
    this.policy = { cloud_enabled: true, offline_mode: false, quiet_mode: false, local_min_s: 15, local_max_s: 45, power: { dim_after_s: 60, sleep_after_s: 180 } };
    this.nextLocal = 0; this.lastInput = Date.now(); this.beatStep = 0;
    this.build();
  }
  build() {
    const r = this.root;
    this.title = el('h3', null, this.id);
    this.canvas = el('canvas', 'screen'); this.canvas.width = 128; this.canvas.height = 64;
    this.leds = el('div', 'leds'); this.ledEls = [0, 1, 2].map(() => { const d = el('div', 'led'); this.leds.append(d); return d; });
    const btns = el('div', 'btns');
    BUTTONS.forEach((b) => { const x = el('button', null, b.toUpperCase()); x.onclick = () => this.press(b); btns.append(x); });
    this.statusL = el('span', null, 'connecting'); this.statusR = el('span', null, '');
    const status = el('div', 'status'); status.append(this.statusL, this.statusR);
    this.logEl = el('div', 'log mono');
    r.append(this.title, this.canvas, this.leds, btns, status, this.logEl);
    this.ctx = this.canvas.getContext('2d');
  }
  log(s) { const d = el('div', null, `${new Date().toLocaleTimeString([], { hour12: false })} ${s}`); this.logEl.prepend(d); while (this.logEl.children.length > 40) this.logEl.lastChild.remove(); }
  h(extra = {}) { return { 'x-device-token': this.token, 'content-type': 'application/json', ...extra }; }
  async api(path, method = 'GET', body) {
    const r = await fetch(apiUrl(`/api/device/${this.id}${path}`), { method, headers: this.h(), body: body ? JSON.stringify(body) : undefined });
    const j = await r.json().catch(() => ({}));
    if (!r.ok) throw new Error(j.error || r.status);
    return j;
  }
  now() { return Date.now() + this.offset; }

  async start() {
    await this.refreshState();
    this.title.textContent = `${this.st.name} · ${this.st.serial_number}`;
    this.nextLocal = Date.now() + 5000;
    setInterval(() => this.pollCommands().catch((e) => this.statusL.textContent = 'offline: ' + e.message), 1000);
    setInterval(() => this.refreshState().catch(() => {}), 2500);
    this.frame();
  }
  async refreshState() {
    this.st = await this.api('/state');
    this.offset = this.st.server_time - Date.now();
    if (!this.awakening) this.equipped = this.st.equipped;
    this.statusL.textContent = this.st.awakened ? 'online' : 'not hatched';
  }

  // ---- commands from the backend (validated, versioned, acknowledged)
  async pollCommands() {
    const r = await this.api(`/commands?after=${this.lastSeq}`);
    this.offset = r.server_time - Date.now();
    this.policy = { ...this.policy, ...r.policy };
    for (const cmd of r.commands) {
      this.log(`cmd #${cmd.seq} ${cmd.actions.map((a) => a.type).join('+')}`);
      for (const a of cmd.actions) this.exec(a, cmd);
      this.lastSeq = Math.max(this.lastSeq, cmd.seq);
      this.api('/ack', 'POST', { seq: cmd.seq }).catch(() => {});
    }
  }
  exec(a, cmd) {
    const nowMs = Date.now();
    switch (a.type) {
      case 'PLAY_AWAKENING': this.awakening = { t0: nowMs, ...a }; this.wake(); beep('hello'); break;
      case 'EQUIP_ITEM': if (a.item_id) this.equipped[a.slot] = a.item_id; else delete this.equipped[a.slot]; this.wake(); break;
      case 'START_ACTIVITY': {
        const def = getCatalog().activities.find((x) => x.id === a.activity);
        this.activity = { id: a.activity, t0: nowMs, until: nowMs + a.duration_s * 1000, def, prop: a.prop, directive: true };
        this.directiveUntil = this.activity.until; break;
      }
      case 'CELEBRATE': { const start = a.start_at - this.offset; this.celebration = { start, until: start + a.duration_ms, message: a.message }; this.wake(); break; }
      case 'DISPLAY_MESSAGE': this.message = { text: a.text, until: nowMs + a.duration_ms }; this.wake(); break;
      case 'DISPLAY_EXPRESSION': this.exprOverride = { e: a.expression, until: nowMs + 3000 }; break;
      case 'PLAY_SOUND': beep(a.tone); break;
      case 'SET_LED': this.ledOverride = { r: a.r, g: a.g, b: a.b, until: nowMs + 4000 }; break;
      case 'SET_POLICY': this.policy = { ...this.policy, cloud_enabled: a.cloud_enabled, offline_mode: a.offline_mode, quiet_mode: a.quiet_mode, local_min_s: a.local_min_s, local_max_s: a.local_max_s }; break;
    }
  }

  // ---- input
  wake() { this.lastInput = Date.now(); }
  async press(b) {
    this.wake(); beep('chirp');
    try {
      if (!this.st.awakened && !this.awakening) { await this.api('/activate', 'POST'); this.log('pressed MIDDLE: activate'); return; }
      const q = (this.st.quests || [])[0];
      if (q && q.state === 'proposed' && q.my_decision === 'pending') {
        if (b === 'middle') await this.api(`/quest/${q.quest_id}/decide`, 'POST', { accept: true, reason: 'I pressed join' });
        if (b === 'back') await this.api(`/quest/${q.quest_id}/decide`, 'POST', { accept: false, reason: 'I pressed decline' });
        return this.refreshState();
      }
      if (q && q.state === 'active') {
        if (q.template === 'beat-match') await this.api(`/quest/${q.quest_id}/submit`, 'POST', { step: this.beatStep++, tap_ms: Math.round(this.now()) });
        else {
          const step = q.next_step; const mine = q.clue.find((c) => c[0] === step);
          if (mine) { const r = await this.api(`/quest/${q.quest_id}/submit`, 'POST', { step, symbol: b }); this.log(r.accepted_step ? `step ${step + 1} ✓` : `step ${step + 1} ✗ restart`); beep(r.accepted_step ? 'success' : 'error'); }
        }
        return this.refreshState();
      }
      if (b === 'middle') { await this.api('/events', 'POST', this.envelope('BUTTON_PRESSED', { button: b })); this.message = { text: 'HELLO!', until: Date.now() + 2000 }; return; }
      if (b === 'left' || b === 'right') {
        const inv = this.st.inventory; if (!inv.length) return;
        const cur = Object.values(this.equipped); const idx = inv.indexOf(cur[0]);
        const next = inv[(idx + (b === 'right' ? 1 : -1) + inv.length) % inv.length];
        await this.api('/equip', 'POST', { item_id: next });
        const it = getCatalog().itemById[next]; this.message = { text: it ? it.name : next, until: Date.now() + 2000 }; this.log(`human equipped ${next}`);
      }
      if (b === 'back') this.message = { text: `${this.st.friends.length} FRIENDS`, until: Date.now() + 2000 };
    } catch (e) { this.log('error: ' + e.message); beep('error'); }
  }
  envelope(type, payload) { return { schema_version: 1, event_id: crypto.randomUUID().slice(0, 18), device_id: this.id, event_type: type, timestamp: Math.round(this.now()), payload }; }

  // ---- local autonomy (no network, no model)
  maybeLocalActivity() {
    const now = Date.now(); const pol = this.policy;
    if (!this.st || !this.st.awakened || this.awakening || (this.celebration && now < this.celebration.until + 500)) return;
    if (this.activity && now < this.activity.until) return;
    if (now < this.nextLocal || pol.quiet_mode) return;
    const cat = getCatalog(); const prof = cat.personalities.find((p) => p.personality === this.st.personality);
    const owns = this.st.inventory.length;
    const options = cat.activities.filter((a) => a.cloud_selectable && !(a.id === 'wave_at_nearby') && !(a.id === 'wait_for_friend' && !this.st.friends.length) && !(a.id === 'try_on_accessory' && owns < 2) && !(a.id === 'admire_collectible' && !this.st.inventory.some((i) => /genesis/.test(i))) && !(a.id === 'remember_encounter' && !this.st.friends.length));
    const total = options.reduce((s, a) => s + ((prof && prof.activity_weights[a.id]) || 1), 0);
    let roll = Math.random() * total; let pick = options[0];
    for (const a of options) { roll -= (prof && prof.activity_weights[a.id]) || 1; if (roll <= 0) { pick = a; break; } }
    const dur = Math.round(pick.min_s + Math.random() * (pick.max_s - pick.min_s));
    this.activity = { id: pick.id, t0: now, until: now + dur * 1000, def: pick, prop: pick.prop, directive: false };
    const j = (pol.jitter_pct || 20) / 100; const delay = (pol.local_min_s + Math.random() * (pol.local_max_s - pol.local_min_s)) * (1 + (Math.random() * 2 - 1) * j);
    this.nextLocal = now + delay * 1000;
    this.log(`local activity: ${pick.id} (${dur}s)`);
    this.api('/events', 'POST', this.envelope('ACTIVITY_STARTED', { activity: pick.id, duration_s: dur })).catch(() => {});
  }

  // ---- rendering (one frame never waits on the network)
  frame() {
    const now = Date.now();
    const idle = (now - this.lastInput) / 1000;
    const pw = this.policy.power || { dim_after_s: 60, sleep_after_s: 180 };
    const busy = this.awakening || (this.celebration && now < this.celebration.until) || (this.message && now < this.message.until);
    const mode = busy ? 'active' : idle > pw.sleep_after_s ? 'off' : idle > pw.dim_after_s ? 'dim' : 'active';
    this.maybeLocalActivity();
    this.render(now, mode);
    this.canvas.style.opacity = mode === 'dim' ? '0.45' : '1';
    this.statusR.textContent = `${mode === 'active' ? '10' : mode === 'dim' ? '3' : '1'} fps · ${this.activity && now < this.activity.until ? this.activity.id + (this.activity.directive ? ' (Strands/presenter)' : ' (local)') : 'idle'}`;
    setTimeout(() => this.frame(), mode === 'active' ? 100 : mode === 'dim' ? 330 : 1000);
  }
  setLeds(now) {
    let c = [30, 30, 30];
    if (this.ledOverride && now < this.ledOverride.until) c = [this.ledOverride.r, this.ledOverride.g, this.ledOverride.b];
    else if (this.celebration && now >= this.celebration.start && now < this.celebration.until) c = [0, 1, 2].map((i) => `hsl(${(now / 6 + i * 120) % 360},100%,55%)`);
    else if (this.awakening) c = [255, 210, 63];
    this.ledEls.forEach((d, i) => { const v = Array.isArray(c) ? c[i] ?? c[0] : c; d.style.background = typeof v === 'string' ? v : `rgb(${c[0]},${c[1]},${c[2]})`; });
  }
  render(now, mode) {
    const ctx = this.ctx; ctx.fillStyle = '#000'; ctx.fillRect(0, 0, 128, 64); this.setLeds(now);
    if (mode === 'off') { if (now % 2000 < 100) ctx.fillStyle = '#fff', ctx.fillRect(63, 31, 2, 2); return; }
    const st = this.st; if (!st) return;
    const body = '#ffffff';
    if (!st.awakened && !this.awakening) { drawSprite(ctx, 'egg/egg-0', 48, 10, 1, '#fff', '#000'); text(ctx, 'PRESS MIDDLE', 28, 52, 1); return; }
    if (this.awakening) return this.renderAwakening(now);
    if (this.celebration && now >= this.celebration.start - 2000 && now < this.celebration.until) return this.renderCelebration(now);
    const q = (st.quests || [])[0];
    if (q) return this.renderQuest(q, now);
    const a = this.activity && now < this.activity.until ? this.activity : null;
    const p = pose(a ? a.id : 'idle', now - (a ? a.t0 : now), a ? a.def : null);
    const expr = this.exprOverride && now < this.exprOverride.until ? this.exprOverride.e : p.expression;
    const layers = compose(st.species, this.equipped, p.frame, expr, p.prop, p.fx);
    draw(ctx, layers, 48 + p.dx, 20 + p.dy, 1, { mode: 'oled', body, flip: p.flip });
    text(ctx, st.name, 1, 1, 1);
    const sr = st.serial_number; text(ctx, sr, 127 - textWidth(sr, 1), 1, 1);
    if (this.message && now < this.message.until) this.bubble(ctx, this.message.text);
    else if (a && a.speech) this.bubble(ctx, a.speech);
    text(ctx, (a ? a.id : 'idle').replaceAll('_', ' '), 1, 57, 1);
  }
  bubble(ctx, s) {
    const lines = wrap(s.toUpperCase(), 20).slice(0, 3);
    const h = lines.length * 8 + 2; ctx.fillStyle = '#000'; ctx.fillRect(0, 10, 128, h); ctx.strokeStyle = '#fff'; ctx.strokeRect(0.5, 10.5, 127, h - 1);
    lines.forEach((l, i) => text(ctx, l, 4, 13 + i * 8, 1));
  }
  renderAwakening(now) {
    const ctx = this.ctx; const aw = this.awakening; const ms = now - aw.t0;
    if (ms >= AWAKENING_MS) { this.awakening = null; this.equipped = this.st.equipped; this.refreshState(); return; }
    const stage = awakeningStage(ms); const st = stage && stage.id;
    const first = aw.expression || 'happy';
    const shown = {}; // the accessory is only revealed at the end
    const body = '#fff';
    if (st === 'egg' || st === 'movement' || st === 'cracking') {
      const shake = st === 'egg' ? 0 : st === 'movement' ? ((ms / 70) % 2 < 1 ? -1 : 1) : ((ms / 40) % 2 < 1 ? -2 : 2);
      drawSprite(ctx, eggSprite(ms), 48 + shake, 16, 1);
      text(ctx, st === 'cracking' ? 'CRACK...' : st === 'movement' ? '...' : '', 4, 54, 1);
    } else if (st === 'emergence') {
      const k = (ms - 7200) / 1800; const y = 44 - 28 * k;
      if (ms - 7200 < 150) { ctx.fillStyle = '#fff'; ctx.fillRect(0, 0, 128, 64); }
      drawSprite(ctx, 'egg/shell', 48, 32);
      draw(ctx, compose(aw.species, shown, Math.floor(ms / 150), 'happy', null, null), 48, y, 1, { mode: 'oled', body });
      ctx.fillStyle = '#000'; ctx.fillRect(40, 55, 48, 9); drawSprite(ctx, 'egg/shell', 48, 32);
    } else if (st === 'expression') {
      draw(ctx, compose(aw.species, shown, Math.floor(ms / 300), first, null, 'sparkle'), 48, 16, 1, { mode: 'oled', body });
    } else if (st === 'greeting') {
      draw(ctx, compose(aw.species, shown, Math.floor(ms / 300), first, null, null), 4, 16, 1, { mode: 'oled', body });
      const typed = aw.greeting.slice(0, Math.floor(((ms - 11000) / 3000) * aw.greeting.length) + 1);
      wrap(typed.toUpperCase(), 14).slice(0, 6).forEach((l, i) => text(ctx, l, 42, 4 + i * 9, 1));
    } else if (st === 'serial') {
      const s = aw.serial; text(ctx, s, 64 - textWidth(s, 2) / 2, 18, 2);
      text(ctx, 'GENESIS 2026', 64 - textWidth('GENESIS 2026', 1) / 2, 40, 1);
      text(ctx, 'RE:INVENT', 64 - textWidth('RE:INVENT', 1) / 2, 50, 1);
    } else if (st === 'accessory') {
      const outfit = aw.starter_item ? { [getCatalog().itemById[aw.starter_item].slot]: aw.starter_item } : {};
      draw(ctx, compose(aw.species, outfit, Math.floor(ms / 250), 'wink', null, ms % 600 < 300 ? 'sparkle' : null), 48, 14, 1, { mode: 'oled', body });
      const it = getCatalog().itemById[aw.starter_item];
      if (it) { const l = wrap(('NEW ' + it.name).toUpperCase(), 21).slice(0, 2); l.forEach((s, i) => text(ctx, s, 64 - textWidth(s, 1) / 2, 48 + i * 8, 1)); }
    }
  }
  renderCelebration(now) {
    const ctx = this.ctx; const c = this.celebration; const ms = now - c.start;
    if (ms < 0) { text(ctx, 'GET READY', 40, 24, 1); text(ctx, String(Math.ceil(-ms / 1000)), 61, 38, 2); return; }
    const flash = Math.floor(ms / 300) % 2;
    const p = pose('dance', ms, { motion: 'bounce', expression: 'celebrating', fx: flash ? 'heart' : 'sparkle' });
    draw(ctx, compose(this.st.species, this.equipped, p.frame, p.expression, null, p.fx), 48, 18 + p.dy, 1, { mode: 'oled', body: '#fff' });
    if (flash) text(ctx, '* * *', 50, 2, 1);
    wrap(c.message.toUpperCase(), 21).slice(0, 2).forEach((l, i) => text(ctx, l, 64 - textWidth(l, 1) / 2, 50 + i * 8, 1));
  }
  renderQuest(q, now) {
    const ctx = this.ctx; const lines = [];
    lines.push(q.title.toUpperCase().slice(0, 21));
    if (q.state === 'proposed') {
      if (q.my_decision === 'pending') { lines.push('INVITATION!'); lines.push('MIDDLE = JOIN'); lines.push('BACK = NO THANKS'); }
      else lines.push('WAITING FOR PARTNER');
    } else if (q.template === 'beat-match') { lines.push('TAP ANY BUTTON'); lines.push('TOGETHER 4 TIMES'); lines.push(`BEAT ${q.next_step}/${q.steps}`); }
    else {
      const mine = q.clue.find((c) => c[0] === q.next_step);
      lines.push(`STEP ${q.next_step + 1}/${q.steps}`);
      if (mine) { lines.push('PRESS:'); lines.push(mine[1].toUpperCase()); } else lines.push('WAIT FOR YOUR FRIEND');
      lines.push('MY CLUES: ' + q.clue.map((c) => c[1][0].toUpperCase()).join(' '));
    }
    ctx.fillStyle = '#000'; ctx.fillRect(0, 0, 128, 64); ctx.strokeStyle = '#fff'; ctx.strokeRect(0.5, 0.5, 127, 63);
    lines.slice(0, 6).forEach((l, i) => text(ctx, l, 6, 6 + i * 9, l === lines[lines.length - 1] && l.length < 8 ? 2 : 1));
  }
}

// ---------------------------------------------------------------- page

const tok = () => sessionStorage.getItem('presenter-token') || '';
const stored = () => JSON.parse(localStorage.getItem('sim-badges') || '[]');
const badges = [];

async function addBadge(creds) {
  const root = el('div', 'badge'); $('badges').append(root);
  const b = new Badge(creds, root); badges.push(b);
  try { await b.start(); } catch (e) { root.append(el('p', 'bad', `${creds.agent_id}: ${e.message} (reset server data? remove with the browser storage)`)); }
}

async function init() {
  await loadAll();
  $('token').value = tok();
  $('token').onchange = (e) => sessionStorage.setItem('presenter-token', e.target.value);
  $('new-personality').replaceChildren(...getCatalog().personalities.map((p) => { const o = el('option', null, `${p.name} · ${p.personality} ${p.species}`); o.value = p.personality; return o; }));
  $('sound').onclick = () => { soundOn = !soundOn; $('sound').textContent = 'Sound: ' + (soundOn ? 'on' : 'off'); beep('hello'); };
  $('add').onclick = async () => {
    const r = await fetch(apiUrl('/api/admin/devices'), { method: 'POST', headers: { 'content-type': 'application/json', authorization: 'Bearer ' + tok() }, body: JSON.stringify({ agent_id: $('new-id').value, personality: $('new-personality').value, virtual: false }) });
    const j = await r.json(); $('msg').textContent = r.ok ? `registered ${j.agent_id} ${j.serial_number}` : JSON.stringify(j);
    if (r.ok) { const list = stored(); list.push({ agent_id: j.agent_id, device_token: j.device_token }); localStorage.setItem('sim-badges', JSON.stringify(list)); addBadge(list[list.length - 1]); }
  };
  $('bump').onclick = async () => {
    if (badges.length < 2) return;
    const [a, b] = badges; await a.api('/events', 'POST', a.envelope('PROXIMITY_SEEN', { other_id: b.id })).then((r) => $('msg').textContent = JSON.stringify(r)).catch((e) => $('msg').textContent = e.message);
  };
  for (const c of stored()) await addBadge(c);
}
init();
