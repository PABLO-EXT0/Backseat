/* Backseat: touches, keys, the wheel, the keyboard bar. flight.js paints the scene around the laptop's picture. The app does
   the link, the video (drawn by Android under this page, which leaves a hole for it), the mic and the clipboard. */
const $ = (q, e = document) => e.querySelector(q), TAU = Math.PI * 2, lerp = (a, b, k) => a + (b - a) * k, clamp = (v, a = 0, b = 1) => Math.max(a, Math.min(b, v));
const ease = (a, b, dt, s = 8) => lerp(a, b, 1 - Math.exp(-dt * s)), LOOKS = {}, buzz = n => N.buzz(n);
const I = { mic: 'M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM5.500 11a6.500 6.500 0 0 0 13 0M12 17.500V21', sound: 'M5 5h14v10H5zM2 19h20', phone: 'M8 2.500h8a1 1 0 0 1 1 1v17a1 1 0 0 1-1 1H8a1 1 0 0 1-1-1v-17a1 1 0 0 1 1-1zM11 18.500h2', keys: 'M3 7h18v10H3zM7 10.500h.01M11 10.500h.01M15 10.500h.01M8 14h8', read: 'M10.500 4a6.500 6.500 0 1 1 0 13 6.500 6.500 0 0 1 0-13zM15.500 15.500L21 21M8 10.500h5M10.500 8v5', full: 'M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5', out: 'M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5', x: 'M6 6l12 12M18 6L6 18', plane: 'M12 3c1 0 1.500 1 1.500 2.500V10l7 4v2l-7-2v4l2 1.500V21l-3.500-1-3.500 1v-1.500l2-1.500v-4l-7 2v-2l7-4V5.500C10.500 4 11 3 12 3z', lock: 'M8 11V7a4 4 0 0 1 8 0v4M6 11h12v9H6z', logout: 'M10 4H5v16h5M9 12h11M16 8l4 4-4 4', sleep: 'M20 14.500A8.500 8.500 0 0 1 9.500 4a8.500 8.500 0 1 0 10.500 10.500z' };
const icon = k => `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${I[k]}"/></svg>`;
const N = window.Native, D = { w: 800, h: 500 }, laptop = { w: 1920, h: 1200 }; // D is the laptop's screen in drawing units
const cur = { x: 400, y: 250 }, pend = { dx: 0, dy: 0, sx: 0, sy: 0 };
const st = { heard: 0, link: 'off', name: '', clip: '', why: '', ime: 0, imeSeen: false, delay: 0, hold: 0, holding: false, mic: false, sound: false, level: 0, away: false, login: false, kb: false, read: false, full: false, wheel: 'ws', page: 0, tx: .5, ty: .55, touch: false, tapT: 9, t: 0, joined: 9, joinT: 0 };
const mods = { Super: 0, Ctrl: 0, Alt: 0, Shift: 0 }; // 0 up, 1 for the next key, 2 held
const view = { z: 1, x: 0, y: 0 }, V = { x: 0, y: 0, w: 1, h: 1 }; // V is the window on the laptop's picture
let look = null, root, cv, c, W = 390, H = 800, L = false, R = {}, tipT = 0, drum = 0, notch = 0, drumV = 0, box = '', placed = '';

/* ---- where the picture is and which part shows ---- */
const fitZ = () => Math.min(1, V.h / (V.w * D.h / D.w)), px = () => V.w / D.w * view.z; // z 1 = laptop as wide as the window
let cover = 0; // how much of the picture the keyboard lies over: the picture keeps its size and can be moved up from under it
function pan(x, y) { const w = V.w / px(), h = (V.h - cover) / px(); view.x = w >= D.w ? (D.w - w) / 2 : clamp(x, 0, D.w - w); view.y = h >= D.h ? (D.h - V.h / px()) / 2 + cover / px() / 2 : clamp(y, 0, D.h - h); }
function zoom(z, ax = cur.x, ay = cur.y) { const o = px(), sx = (ax - view.x) * o, sy = (ay - view.y) * o; view.z = clamp(z, fitZ(), 7); pan(ax - sx / px(), ay - sy / px()); }
function follow() { const w = V.w / px(), h = (V.h - cover) / px(), m = .14, { x, y } = cur; pan(clamp(view.x, x - w * (1 - m), x - w * m), clamp(view.y, y - h * (1 - m), y - h * m)); }
let cam = null;
function glide(change) { const a = { ...view }; change(); if (still) return; cam = { a, b: { ...view }, t: 0 }; Object.assign(view, a); }
function glideStep(dt) { if (!cam) return; cam.t = Math.min(1, cam.t + dt / .3); const k = 1 - (1 - cam.t) ** 3; for (const q in view) view[q] = lerp(cam.a[q], cam.b[q], k); if (cam.t === 1) cam = null; }
const spot = (el, e) => { const r = el.getBoundingClientRect(); return [(e.clientX - r.left) / r.width, (e.clientY - r.top) / r.height]; };

/* ---- what goes to the laptop ---- */
const send = m => { if (st.link === 'on') N.send(JSON.stringify(m)); };
const MOD = { Shift: 1, Ctrl: 2, Alt: 4, Super: 8 };
const mask = least => Object.keys(mods).reduce((a, m) => mods[m] >= least ? a | MOD[m] : a, 0);
let heldSent = 0;
function holdMods(m = mask(2)) { if (m !== heldSent) { heldSent = m; send({ t: 'modifiers', mods: m }); } }
function spend() { for (const m in mods) if (mods[m] === 1) mods[m] = 0; holdMods(); modsUp(); }
function flush() {
  if (pend.dx || pend.dy) { send({ t: 'move', dx: pend.dx, dy: pend.dy }); pend.dx = pend.dy = 0; }
  if (pend.sx || pend.sy) { send({ t: 'scroll', dx: pend.sx, dy: pend.sy }); pend.sx = pend.sy = 0; }
}
function point(x, y) { flush(); cur.x = clamp(x, 0, D.w); cur.y = clamp(y, 0, D.h); send({ t: 'point', x: cur.x / D.w, y: cur.y / D.h }); }
function move(dx, dy) { cur.x = clamp(cur.x + dx, 0, D.w); cur.y = clamp(cur.y + dy, 0, D.h); pend.dx += dx * laptop.w / D.w; pend.dy += dy * laptop.h / D.h; }
const scrollBy = dy => { pend.sy += dy / 40; }; // dy in picture units, 40 to a wheel notch
const button = (b, down) => { flush(); send({ t: 'button', button: b, down }); };
function click(b = 'left') { holdMods(mask(1)); button(b, true); button(b, false); spend(); st.tapT = 0; buzz(8); }
function typeKey(key) { flush(); send({ t: 'key', key, mods: mask(1) }); spend(); }
function typeText(text) { flush(); send({ t: 'text', text }); }
const act = action => send({ t: 'action', action });

function tip(t, bad) { const e = $('.tip', root); e.textContent = t; e.classList.add('up'); tipT = 2.200; FX.tip(bad); }
function sync() {
  const on = st.link === 'on', s = root.dataset; s.link = st.link; root.classList.toggle('land', L); root.classList.toggle('kb', st.kb); root.classList.toggle('read', st.read);
  const slow = on && st.delay > 350, away = on && st.away; s.away = away;
  $('.st b', root).textContent = on ? (slow ? 'Slow link' : away ? 'Away from home' : 'Home Wi-Fi') : 'Backseat';
  $('.st span', root).textContent = on ? (slow ? `${st.delay} ms behind` : away ? 'via your server' : `straight to ${st.name || 'the laptop'}`) : st.link === 'join' ? 'opening your laptop' : st.link === 'lost' ? 'link lost, trying again' : st.link === 'unpaired' ? 'not paired yet' : 'your laptop, from here';
  $('.open', root).hidden = !(st.link === 'off' || st.link === 'join'); $('.bye', root).hidden = !(on || st.link === 'lost' || st.link === 'join'); $('.pair', root).hidden = st.link !== 'unpaired';
  for (const q of ['.pad', '.scr', '.keys', '.wheel', '.dock']) $(q, root).toggleAttribute('inert', !on); $('.drawer', root).toggleAttribute('inert', !st.kb);
  for (const b of root.querySelectorAll('[data-k]')) { const k = b.dataset.k, p = k === 'keys' ? st.kb : k === 'full' ? L : !!st[k]; b.setAttribute('aria-pressed', p); if (k === 'full') b.innerHTML = icon(L ? 'out' : 'full') + `<em>${L ? 'Leave' : 'Full'}</em>`; if (k === 'mic') $('em', b).textContent = st.mic ? 'Mic is on' : 'Mic'; if (k === 'sound') speakerFace(b); }
  const login = on && st.login; $('.login', root).hidden = !login; if (login) for (const q of ['.pad', '.scr', '.keys', '.wheel', '.dock']) $(q, root).toggleAttribute('inert', true);
  if (!login) { $('#pass', root).value = ''; $('#unlock', root).disabled = false; }
  $('.clip', root).textContent = st.clip || 'the last thing copied there';
  modsUp(); wheelText(); FX.sync();
}
/* the speaker button shows where the laptop's sound plays now */
function speakerFace(b) {
  const at = st.sound ? 'Phone' : 'Laptop';
  b.setAttribute('aria-label', `Speaker: ${at.toLowerCase()}. Tap to play on the ${st.sound ? 'laptop' : 'phone'}`);
  if (b.dataset.at === at) return;
  b.dataset.at = at;
  $('svg path', b).setAttribute('d', I[st.sound ? 'phone' : 'sound']); $('em', b).textContent = at;
  if (!still) for (const part of [$('svg', b), $('em', b)]) part.animate([{ opacity: 0, translate: `0 ${st.sound ? 10 : -10}px` }, { opacity: 1, translate: '0 0' }], { duration: 320, easing: 'cubic-bezier(.2,.9,.3,1.3)' });
}
function modsUp() { for (const b of root.querySelectorAll('[data-m]')) { b.dataset.on = mods[b.dataset.m]; b.setAttribute('aria-pressed', !!mods[b.dataset.m]); } root.classList.toggle('caps', !!mods.Shift); }
function wheelText() { $('.wheel b', root).textContent = st.wheel === 'ws' ? '⇅' : '↕'; $('.wheel small', root).textContent = st.wheel === 'ws' ? 'Work\nspace' : 'Scroll'; }
/* lets go of everything: used when the link drops or closes */
function drop() { for (const m in mods) mods[m] = 0; heldSent = 0; pend.dx = pend.dy = pend.sx = pend.sy = 0; Object.assign(st, { read: false, mic: false, sound: false, clip: '' }); if (st.kb) keyboard(false); keysShow(false); }
function keyboard(open) { st.kb = open; st.imeSeen = false; if (!open) { st.ime = 0; $('#paste', root).blur(); } N.keyboard(open); FX.keyboard(open); }
function bye() { drop(); st.full = false; N.full(false); N.close(); }
function press(k) {
  if (k === 'mic') { buzz(15); N.mic(!st.mic); return; }
  if (k === 'sound') { buzz(15); tip(st.sound ? 'Sound is back on your laptop' : 'Sound now plays on this phone'); N.sound(!st.sound); return; }
  if (k === 'keys') { keyboard(!st.kb); size(); return; }
  if (k === 'full') { st.full = !st.full; st.read = false; N.full(st.full); }
  if (k === 'read') { st.read = !st.read; if (st.read) { size(); glide(() => zoomWindow(null)); send({ t: 'window_at' }); return; } }
  const from = { ...view }; view.z = 1; size(); if (!st.read) { view.z = L ? fitZ() : 1; pan(view.x, view.y); }
  if (k === 'read') { const to = { ...view }; Object.assign(view, from); glide(() => Object.assign(view, to)); }
}
/* Read: the window under the pointer, as large as it can be. Until the laptop says where it is, a close look around the pointer. */
function zoomWindow(win) {
  if (!st.read) return;
  if (!win) { view.z = clamp(2.2, fitZ(), 7); pan(cur.x - V.w / px() / 2, cur.y - V.h / px() / 3); return; }
  const x = win.x * D.w, y = win.y * D.h, w = win.width * D.w; view.z = clamp(D.w / (w + 12), 1.600, 7);
  pan(w * px() > V.w ? cur.x - V.w / px() / 2 : x - 6, Math.min(y - 6, cur.y - 30));
}
/* ---- keys ---- */
const NAMES = { Esc: 'escape', Tab: 'tab', Enter: 'enter', Backspace: 'backspace', Del: 'delete', Home: 'home', Left: 'left', Up: 'up', Down: 'down', Right: 'right', PgUp: 'page_up', PgDn: 'page_down', PrtSc: 'print', Ins: 'insert' };
function key(k) { buzz(8); typeKey(NAMES[k] || k.toLowerCase()); }
function sendBox() { const i = $('#paste', root); if (!i.value) return tip('Type something first'); typeText(i.value); i.value = ''; tip('Typed on the laptop'); }
let modT = {}; function mod(m) { buzz(10); const n = performance.now(); mods[m] = mods[m] === 1 && n - modT[m] < 400 ? 2 : mods[m] ? 0 : 1; modT[m] = n; if (mods[m] === 2) tip(m + ' stays down. Tap it to let go'); holdMods(); modsUp(); FX.mod($(`[data-m=${m}]`, st.kb ? $('.pages', root) : $('.keys', root))); }
function unlock() {
  const i = $('#pass', root); if (!i.value) return tip('Type your password first');
  send({ t: 'unlock', password: i.value }); i.value = ''; i.blur(); $('#unlock', root).disabled = true; tip('Typing it on the laptop'); buzz(15);
}
function action(a) {
  if (a === 'paste') { const t = N.clipboardRead(); if (!t) return tip('Your phone has nothing copied'); typeText(t); tip('Typed where the laptop’s cursor is'); }
  else if (a === 'grab') { if (!st.clip) return tip('Copy something on the laptop first'); N.clipboardWrite(st.clip); tip('Copied to your phone'); }
  else if (a === 'send') sendBox(); else if (a === 'lock') { act('lock'); FX.lockLaptop(); keysShow(false); }
  else if (a === 'logout') { act('log_out'); tip('Logging out'); } else if (a === 'sleep') { act('sleep'); tip('Putting the laptop to sleep'); }
  else act({ play: 'play_pause', vd: 'volume_down', vu: 'volume_up' }[a]);
}

/* ---- the finer pointer under the picture ---- */
function touchpad(el) {
  const ps = new Map(); let far = 0, t0 = 0, last = 0, armed = false, dragging = false; const at = e => { [st.tx, st.ty] = spot(el, e).map(v => clamp(v)); };
  el.onpointerdown = e => { cam = null; el.setPointerCapture(e.pointerId); ps.set(e.pointerId, [e.clientX, e.clientY]); far = 0; t0 = performance.now(); armed = ps.size === 1 && t0 - last < 300; st.touch = true; at(e); };
  el.onpointermove = e => { const o = ps.get(e.pointerId); if (!o) return; at(e); const dx = e.clientX - o[0], dy = e.clientY - o[1]; ps.set(e.pointerId, [e.clientX, e.clientY]); far += Math.hypot(dx, dy); const f = 2 / Math.sqrt(view.z) * (1 + Math.min(1, Math.hypot(dx, dy) / 16));
    if (armed && !dragging && far >= 7) { dragging = true; holdMods(mask(1)); button('left', true); buzz(15); }
    if (ps.size > 1) scrollBy(-dy * 1.500); else { move(dx * f, dy * f); follow(); } };
  el.onpointerup = el.onpointercancel = e => { if (!ps.delete(e.pointerId)) return; st.touch = ps.size > 0; if (dragging) { dragging = false; button('left', false); spend(); return; } if (far < 7 && performance.now() - t0 < 350 && e.type === 'pointerup') { click(); last = performance.now(); } };
}
/* ---- touching the picture: tap, double tap, hold for right click, pinch, drag ---- */
function glass(el) {
  const ps = new Map(); let far = 0, held = 0, was = false, last = 0, lx = 0, ly = 0, gap = 0, many = false, armed = false, dragging = false, from = null;
  const desky = ([u, v]) => [view.x + u * V.w / px(), view.y + v * V.h / px()], mid = () => { const a = [...ps.values()]; return [a.reduce((s, p) => s + p[0], 0) / a.length, a.reduce((s, p) => s + p[1], 0) / a.length]; }, wide = () => { const a = [...ps.values()]; return a.length > 1 ? Math.hypot((a[0][0] - a[1][0]) * V.w, (a[0][1] - a[1][1]) * V.h) : 0; };
  el.onpointerdown = e => { cam = null; el.setPointerCapture(e.pointerId); ps.set(e.pointerId, spot(el, e)); gap = wide(); if (ps.size > 1) { many = true; clearTimeout(held); FX.unpress(); return; } many = was = false; far = 0; lx = e.clientX; ly = e.clientY; from = desky(spot(el, e)); armed = performance.now() - last < 330; if (!armed) { FX.press(e); held = setTimeout(() => { was = true; point(...from); click('right'); buzz(20); FX.unpress(); FX.tap(e, '#f3cf63', 60); }, 480); } };
  el.onpointermove = e => { if (!ps.has(e.pointerId)) return; const a = mid(); ps.set(e.pointerId, spot(el, e)); const b = mid(), dx = (b[0] - a[0]) * V.w / px(), dy = (b[1] - a[1]) * V.h / px(); far = Math.max(far, Math.hypot(e.clientX - lx, e.clientY - ly)); if (far > 9) { clearTimeout(held); FX.unpress(); } if (was || far <= 9 && !many) return;
    if (many) { const g = wide(); if (gap && g) zoom(view.z * g / gap, ...desky(b)); gap = g; if (view.z <= fitZ() * 1.020) { scrollBy(-dy); return; } }
    else if (armed) { if (!dragging) { dragging = true; point(...from); holdMods(mask(1)); button('left', true); buzz(15); } point(...desky(spot(el, e))); return; }
    if (view.z > fitZ() * 1.020 || cover) pan(view.x - dx, view.y - dy); else if (!many) scrollBy(-dy); };
  el.onpointerup = el.onpointercancel = e => { if (!ps.has(e.pointerId)) return; ps.delete(e.pointerId); clearTimeout(held); FX.unpress(); gap = wide(); if (dragging) { dragging = false; button('left', false); spend(); last = 0; return; } if (many || was || far > 9 || e.type !== 'pointerup') return; const n = performance.now();
    // A second tap lands where the first did, so the laptop sees a double click.
    if (armed) { click(); last = 0; FX.tap(e, '#f3cf63', 48); } else { point(...desky(spot(el, e))); click(); last = n; FX.tap(e); } };
  el.oncontextmenu = e => e.preventDefault();
}
/* ---- the wheel: every notch is one workspace ---- */
function roll(d) { drum += d; const n = Math.round(drum / 34); while (n !== notch) { const s = Math.sign(n - notch); notch += s; FX.notch(s); if (st.wheel === 'ws') { act(s > 0 ? 'workspace_previous' : 'workspace_next'); buzz(12); } else { scrollBy(-s * 40); buzz(4); } } }
function wheel(el) {
  let y = null, far = 0; el.onpointerdown = e => { el.setPointerCapture(e.pointerId); y = e.clientY; far = 0; };
  el.onpointermove = e => { if (y === null) return; const d = e.clientY - y; y = e.clientY; far += Math.abs(d); roll(d); };
  el.onpointerup = el.onpointercancel = () => { if (y === null) return; y = null; if (far < 6) { st.wheel = st.wheel === 'ws' ? 'scroll' : 'ws'; tip(st.wheel === 'ws' ? 'The wheel moves between workspaces' : 'The wheel scrolls the page'); wheelText(); FX.flip(); } };
}
/* ---- building the page ---- */
const K = (k, t = k) => k in mods ? `<button type="button" data-m="${k}">${t}</button>` : `<button type="button" data-key="${k}">${t}</button>`;
const MAIN = ['Super', 'Ctrl', 'Alt', 'Shift', 'Esc', 'Tab', 's', 'e', 'w', 'b', ' ', 'Enter'].map(k => K(k, k === ' ' ? 'Space' : k.length === 1 ? k.toUpperCase() : k)).join('');
/* Swiped to from the shortcut keys. Log out and Sleep are held, not tapped: one loses unsaved work, and a sleeping laptop can't be woken from here. */
const POWER = [['lock', 'Lock'], ['logout', 'Log out', true], ['sleep', 'Sleep', true]].map(([a, n, hold]) => `<button type="button" data-a="${a}"${hold ? ` data-hold="${n}"` : ''}>${icon(a)}<em>${n}</em></button>`).join('');
const HOLD_MS = 900;
/* which side of the shortcut keys is showing */
function keysShow(power) { const k = $('.keys', root); k.scrollTo({ left: power ? 0 : k.clientWidth, behavior: 'instant' }); }
function holdToPress(el) {
  let timer = 0, done = false;
  const stop = () => { clearTimeout(timer); el.classList.remove('filling'); };
  el.onpointerdown = () => { done = false; if (st.link !== 'on') return; el.classList.add('filling'); timer = setTimeout(() => { done = true; stop(); buzz(30); action(el.dataset.a); keysShow(false); }, HOLD_MS); };
  el.onpointerup = el.onpointercancel = el.onpointerleave = stop;
  // A tap, or a lift too soon, only says what to do.
  el.onclick = e => { e.stopPropagation(); if (!done) tip('Hold to ' + el.dataset.hold.toLowerCase()); done = false; };
  el.oncontextmenu = e => e.preventDefault();
}
const PAGES = [
  ['Super', 'Ctrl', 'Alt', 'Shift', 'Esc', 'Tab', 'Del', 'Home', 'Left', 'Up', 'Down', 'Right', 'PgUp', 'PgDn'].map(k => K(k, { Left: '←', Up: '↑', Down: '↓', Right: '→' }[k] || k)).join(''),
  `<div class="say"><input id="paste" autocomplete="off" enterkeyhint="send" placeholder="Type here, then send" aria-label="Text for the laptop"><button type="button" data-a="send">Send</button></div><button type="button" class="big" data-a="paste">Paste from phone<small>what your phone has copied</small></button><button type="button" class="big" data-a="grab">Copy from laptop<small class="clip"></small></button>`,
  ['F1', 'F2', 'F3', 'F4', 'F5', 'F6', 'F7', 'F8', 'F9', 'F10', 'F11', 'F12', 'PrtSc', 'Ins'].map(k => K(k)).join(''),
  `<button type="button" data-a="play">Play, pause</button><button type="button" data-a="vd">Quieter</button><button type="button" data-a="vu">Louder</button><button type="button" data-a="lock">Lock laptop</button>`];
function mount(name, host) {
  look = LOOKS[name]; root = document.createElement('div'); root.className = 'look ' + name;
  root.innerHTML = `<canvas aria-hidden="true"></canvas><div class="st" role="status"><b></b><span></span></div><button type="button" class="bye">Close</button><div class="pad" tabindex="0" role="application" aria-label="Touchpad. Drag to move the pointer, tap to click"></div><div class="scr" tabindex="0" role="application" aria-label="Laptop screen. Tap to click, hold for right click, pinch to zoom"></div><button type="button" class="open" aria-label="Connect to the laptop">${icon('plane')}<span>${look.hint}</span></button><div class="wheel" tabindex="0" role="slider" aria-label="Wheel. Turn it to change workspace, tap it to scroll instead" aria-valuemin="1" aria-valuemax="5" aria-valuenow="1"><i></i><div><b></b><small></small></div></div><div class="keys"><div class="power" aria-label="Power">${POWER}</div><div class="main">${MAIN}</div></div><div class="dock">${[['sound', 'Laptop'], ['read', 'Read'], ['mic', 'Mic'], ['keys', 'Keyboard'], ['full', 'Full']].map(([k, n]) => `<button type="button" data-k="${k}">${icon(k)}<em>${n}</em></button>`).join('')}</div><section class="drawer" aria-label="Keyboard"><div class="pages">${PAGES.map((p, i) => `<div class="p${i}">${p}</div>`).join('')}</div><nav><i class="pill"></i>${['Keys', 'Copy and paste', 'F keys', 'Laptop'].map((n, i) => `<button type="button" data-p="${i}">${n}</button>`).join('')}<button type="button" data-k="keys" aria-label="Close keyboard">${icon('x')}</button></nav></section><div class="pair" hidden><h2>Pair with your laptop</h2><p>On the laptop, open Backseat and press <b>Pair a phone</b>. The code works for two minutes.</p><button type="button" data-pair="scan">Scan the code</button><button type="button" data-pair="paste">Paste the link I copied</button></div><div class="pair login" hidden><h2>Your laptop is at the login screen</h2><p>Type your laptop password. It goes to the login screen and is not kept.</p><input id="pass" type="password" autocomplete="off" enterkeyhint="go" placeholder="Password" aria-label="Laptop password"><button type="button" id="unlock">Unlock</button></div><div class="tip" role="status"></div>`;
  host.replaceChildren(root); cv = $('canvas', root); c = cv.getContext('2d'); touchpad($('.pad', root)); glass($('.scr', root)); wheel($('.wheel', root)); root.querySelectorAll('[data-hold]').forEach(holdToPress); $('.bye', root).onclick = bye;
  // One tap: the ring runs round by itself and the phone connects.
  $('.open', root).onclick = () => { if (st.link === 'off') st.holding = true; };
  root.addEventListener('click', e => { const b = e.target.closest('button'), d = b?.dataset; if (!d) return; if (d.m) mod(d.m); else if (d.key) key(d.key); else if (d.k) press(d.k); else if (d.a) action(d.a); else if (d.pair) d.pair === 'scan' ? N.scan() : N.pairText(N.clipboardRead()); else if (d.p) { const p = $('.pages', root); p.scrollTo({ left: p.clientWidth * d.p, behavior: 'smooth' }); } });
  const p = $('.pages', root); p.onscroll = () => page(Math.round(p.scrollLeft / p.clientWidth)); // A tap on a button must not take the cursor out of the box, or the keyboard closes.
  root.addEventListener('mousedown', e => { if (e.target.id !== 'paste' && e.target.id !== 'pass') e.preventDefault(); });
  const pw = $('#pass', root); pw.onpointerdown = () => N.box(true); pw.onblur = () => N.box(false); pw.onkeydown = e => { if (e.key === 'Enter') unlock(); }; $('#unlock', root).onclick = unlock;
  const pi = $('#paste', root); pi.onkeydown = e => { if (e.key === 'Enter') sendBox(); };
  // The phone's keyboard types straight to the laptop, except while this box has it.
  pi.onpointerdown = () => N.box(true); pi.onblur = () => N.box(false); page(0); size(); keysShow(false); FX.mount();
}
function page(n) { st.page = n; if (n !== 1) $('#paste', root).blur(); root.querySelectorAll('[data-p]').forEach((b, i) => b.setAttribute('aria-current', i === n)); FX.page(n); }
function size() {
  if (!root) return; cam = null; const keysWide = $('.keys', root).clientWidth, onPower = $('.keys', root).scrollLeft < keysWide / 2 && keysWide > 0; const h = root.parentElement; W = h.clientWidth; H = h.clientHeight; L = W > H; if (L && !st.full) st.read = false;
  Object.assign(root.style, { width: W + 'px', height: H + 'px' }); const d = Math.min(3, devicePixelRatio || 1); cv.width = W * d; cv.height = H * d; c.setTransform(d, 0, 0, d, 0, 0);
  const put = (q, x, y, w, hh) => Object.assign($(q, root).style, { left: x + 'px', top: y + 'px', width: w + 'px', height: hh + 'px' });
  const ime = st.kb ? st.ime : 0;
  if (L) { const bar = 58 + 38, side = clamp((W - H * D.w / D.h) / 2, 84, 112), pw = W - side * 2; Object.assign(V, { x: side, y: 0, w: pw, h: H }); cover = st.kb ? Math.min(H - 60, ime + bar) : 0; R = { side, pad: null, ox: W / 2, oy: H * .52 };
    put('.pad', 0, 0, 0, 0); put('.keys', 0, 0, side, H); put('.wheel', W - side + 9, 10, side - 18, H - 224); put('.dock', W - side, H - 206, side, 206); put('.drawer', 0, H - ime - 58, W, 58); }
  else { const top = 52, dock = 92, kh = 110, fit = W * D.h / D.w, bar = 106 + 38, vh = st.read ? H - top - dock - kh : fit; Object.assign(V, { x: 0, y: top, w: W, h: vh }); cover = st.kb ? Math.max(0, top + vh - H + ime + bar) : 0; const py = top + fit, ph = H - dock - kh - py; R = { pad: [0, py, W, ph], deck: H - dock - kh, ox: (W - 40) / 2, oy: py + ph * .45 };
    put('.pad', 0, py, W - 84, ph); put('.keys', 0, H - dock - kh, W, kh); put('.wheel', W - 78, py + 12, 66, ph - 24); put('.dock', 0, H - dock, W, dock); put('.drawer', 0, H - ime - bar, W, bar); }
  put('.scr', V.x, V.y, V.w, V.h); put('.open', R.ox - 43, R.oy - 43, 86, 86); if (view.z < fitZ()) view.z = fitZ(); if (!st.read && !st.kb && view.z <= 1) view.z = L ? fitZ() : 1; pan(view.x, view.y); sync();
  // A turn of the phone changes the width, and the keys stay on the side they were on.
  if ($('.keys', root).clientWidth !== keysWide) keysShow(onPower);
}
function step(dt) {
  if (!look) return; st.t += dt; st.tapT += dt; st.joined += dt;
  if (st.holding) { st.hold += dt / .25; if (st.hold >= 1) { st.holding = false; st.hold = 0; buzz(20); N.connect(); } } else st.hold = Math.max(0, st.hold - dt * 2.500);
  if (st.link === 'join') st.joinT += dt;
  st.level = ease(st.level, st.mic ? st.heard : 0, dt, 18); if (tipT > 0 && (tipT -= dt) <= 0) $('.tip', root).classList.remove('up');
  $('.wheel i', root).style.backgroundPositionY = drum + 'px'; flush(); glideStep(dt);
  c.clearRect(0, 0, W, H); look.back(dt, st.t); picture(st.t); look.front?.(dt, st.t); place(); FX.frame(dt);
}
/* Tells the app where to draw the laptop: the part of the window the picture covers, and which part of the laptop's screen that is. */
function place() {
  let a = [0, 0, 0, 0, 0, 0, 0, 0];
  if (st.link === 'on') { const k = px(), ix = V.x - view.x * k, iy = V.y - view.y * k, x0 = Math.max(V.x, ix), y0 = Math.max(V.y, iy), x1 = Math.min(V.x + V.w, ix + D.w * k), y1 = Math.min(V.y + V.h, iy + D.h * k);
    if (x1 > x0 && y1 > y0) a = [x0, y0, x1 - x0, y1 - y0, (x0 - ix) / (D.w * k), (y0 - iy) / (D.h * k), (x1 - x0) / (D.w * k), (y1 - y0) / (D.h * k)]; }
  const key = a.join(); if (key !== placed) { placed = key; N.picture(...a); }
  if (a[2]) c.clearRect(a[0], a[1], a[2], a[3]);
}
function picture(t) {
  c.save(); c.beginPath(); c.rect(V.x, V.y, V.w, V.h); c.clip(); c.fillStyle = '#08070a'; c.fillRect(V.x, V.y, V.w, V.h);
  if (st.link === 'join') look.join(t, st.joinT);
  else if (st.link !== 'on') look.idle(t); c.restore();
}
/* ---- what the app tells the page ---- */
window.BS = {
  state(m) {
    const was = st.link, mic = st.mic, sound = st.sound; if (m.width) { laptop.w = m.width; laptop.h = m.height; D.h = D.w * m.height / m.width; }
    if (m.login !== undefined) st.login = m.login; if (m.link !== undefined) st.link = m.link; if (m.mic !== undefined) st.mic = m.mic; if (m.sound !== undefined) st.sound = m.sound; if (m.away !== undefined) st.away = m.away;
    if (st.link !== was) { if (st.link === 'join') st.joinT = 0; if (st.link === 'on') { st.joined = 0; heldSent = 0; holdMods(); buzz(25); } if (was === 'on') drop(); if (st.link === 'off' || st.link === 'unpaired') { if (st.full) { st.full = false; N.full(false); } } }
    size(); if (st.link !== was) FX.link(was, st.link); if (st.mic !== mic) FX.mic(st.mic); if (st.sound !== sound) FX.sound(st.sound); if (m.why) tip(m.why, st.link !== 'on' && was !== 'unpaired');
  },
  delay(ms) { st.delay = ms; sync(); },
  unlocked(m) { if (m.problem) { $('#unlock', root).disabled = false; tip(m.problem, true); } else { tip('Sent. If the laptop stays at the login screen, try again'); setTimeout(() => { $('#unlock', root).disabled = false; }, 6000); } },
  ime(h) { if (!st.kb) return; if (h > 0) st.imeSeen = true; else if (st.imeSeen) { keyboard(false); size(); return; } st.ime = h; size(); if (h > 0) follow(); },
  typed(text) { if (text.length === 1 && mask(1)) typeKey(text.toLowerCase()); else typeText(text); },
  press(name) { typeKey(name); },
  clip(text) { st.clip = text; sync(); },
  window(w) { glide(() => zoomWindow(w)); },
  level(v) { st.heard = v; },
  name(n) { st.name = n; sync(); },
  tip(t) { tip(t); },
  release() { for (const m in mods) mods[m] = 0; holdMods(); modsUp(); },
  back() { if (st.kb) { keyboard(false); size(); } else if (st.full) press('full'); else if (st.read) press('read'); else return false; return true; },
};
/* pens */
const blob = (x, y, w, h, r, f) => { c.beginPath(); c.roundRect(x, y, w, h, r); if (f) { c.fillStyle = f; c.fill(); } }, disc = (x, y, r, f) => { c.beginPath(); c.arc(x, y, Math.max(0, r), 0, TAU); c.fillStyle = f; c.fill(); };
const glow = (x, y, r, col, a) => { if (a <= .01) return; const g = c.createRadialGradient(x, y, 0, x, y, r); g.addColorStop(0, col); g.addColorStop(1, 'transparent'); c.save(); c.globalAlpha = Math.min(1, a); c.globalCompositeOperation = 'lighter'; c.fillStyle = g; c.fillRect(x - r, y - r, r * 2, r * 2); c.restore(); };
const ring = (x, y, r, k, col, w = 6) => { if (k <= 0) return; c.beginPath(); c.arc(x, y, r, -Math.PI / 2, -Math.PI / 2 + TAU * Math.min(1, k)); c.strokeStyle = col; c.lineWidth = w; c.lineCap = 'round'; c.stroke(); };
const down = (stops, y0, y1) => { const g = c.createLinearGradient(0, y0, 0, y1); stops.forEach((s, i) => g.addColorStop(i / (stops.length - 1), s)); return g; };
const poster = (a, b) => { c.textAlign = 'center'; c.fillStyle = '#fff0d8'; c.font = `${V.w * .15}px League, Impact, sans-serif`; c.fillText(a, V.x + V.w / 2, V.y + V.h * .52); c.fillStyle = '#e8c9a8'; c.font = '600 16px Figtree, sans-serif'; c.fillText(b, V.x + V.w / 2, V.y + V.h * .52 + 30); c.textAlign = 'left'; };
