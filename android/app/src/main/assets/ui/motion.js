/* What makes it move: presses that spring back, pieces that board one by one, the window shade, the way into and out of
   the laptop, marks where a finger lands. It only draws: nothing here sends, unlocks or waits on anything, and nothing
   here touches the laptop's picture, which Android draws under this page. */
const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
const FX = (() => {
  const SPRING = getComputedStyle(document.documentElement).getPropertyValue('--spring').trim() || 'ease-out';
  const ease3 = k => 1 - (1 - k) ** 3;
  let marks = [], hold = null, reveal = 1, shade = 1, shadeGoal = 0, jolt = 0, landed = 0, rumble = 0, wasL = false, said = '', ready = false;
  const all = q => [...root.querySelectorAll(q)];
  /* `translate` and `scale` add to the transform an element already has, so nothing is thrown out of place */
  const move = (e, frames, ms = 560, delay = 0, easing = SPRING) => { if (e && !still) e.animate(frames, { duration: ms, delay, easing, fill: 'backwards' }); };
  const pop = (els, from, gap = 22, start = 0) => els.forEach((e, i) => move(e, [{ translate: from, scale: .7, opacity: 0 }, { translate: '0 0', scale: 1, opacity: 1 }], 620, start + i * gap));
  function board() {
    move($('.st', root), [{ translate: '0 -40px', opacity: 0 }, { translate: '0 0', opacity: 1 }]);
    if (L) { pop(all('.keys button'), '-60px 0'); pop(all('.dock button'), '60px 0', 40, 80); pop([$('.wheel', root)], '60px 0', 0, 60); }
    else { pop(all('.keys button'), '0 46px', 24, 150); pop(all('.dock button'), '0 70px', 45, 260); pop([$('.wheel', root)], '80px 0', 0, 220); }
    drop(360);
  }
  const drop = (delay = 0) => move($('.open', root), [{ translate: '0 -150px', scale: .4, opacity: 0 }, { translate: '0 0', scale: 1, opacity: 1 }], 800, delay);
  /* a few gold dashes thrown out of a point */
  function sparks(x, y, n = 8, far = 30, col = '#f3cf63') {
    if (still) return;
    for (let i = 0; i < n; i++) {
      const s = document.createElement('i'), a = 360 / n * i + Math.random() * 30; s.className = 'spark'; Object.assign(s.style, { left: x + 'px', top: y + 'px', background: col }); root.append(s);
      s.animate([{ transform: `rotate(${a}deg) translateY(-8px) scaleY(.4)`, opacity: 1 }, { transform: `rotate(${a}deg) translateY(-${far}px)`, opacity: 1, offset: .5 }, { transform: `rotate(${a}deg) translateY(-${far * 1.500}px) scaleY(.2)`, opacity: 0 }], { duration: 420, easing: 'cubic-bezier(.1,.8,.3,1)' }).onfinish = () => s.remove();
    }
  }
  const middle = e => { const r = e.getBoundingClientRect(), o = root.getBoundingClientRect(); return [r.left - o.left + r.width / 2, r.top - o.top + r.height / 2]; };
  /* a card that shows for a moment in the middle and goes: boarding pass, padlock */
  function card(cls, html) {
    if (still) return;
    const d = document.createElement('div'); d.className = 'flash ' + cls; d.innerHTML = html; d.setAttribute('aria-hidden', 'true'); root.append(d);
    d.animate([{ translate: '-50% -50%', scale: 1.700, rotate: '-14deg', opacity: 0 }, { translate: '-50% -50%', scale: 1, rotate: '-4deg', opacity: 1, offset: .22 }, { translate: '-50% -50%', scale: 1, rotate: '-4deg', opacity: 1, offset: .72 }, { translate: '-50% -180%', scale: .7, rotate: '8deg', opacity: 0 }], { duration: 1300, easing: 'ease-in-out' }).onfinish = () => d.remove();
  }

  function mount() {
    // A key goes down under the finger at once and springs back, even from the quickest tap.
    const down = new Map();
    root.addEventListener('pointerdown', e => {
      const b = e.target.closest('button'); if (!b || b.classList.contains('open')) return; b.classList.add('down'); down.set(e.pointerId, [b, performance.now()]);
      if (b.closest('.keys,.pages') && !b.closest('[inert]')) move(b, [{ filter: 'brightness(1.6)' }, { filter: 'brightness(1)' }], 380, 0, 'ease-out');
    });
    const up = e => { const d = down.get(e.pointerId); if (!d) return; down.delete(e.pointerId); setTimeout(() => d[0].classList.remove('down'), Math.max(0, 90 - (performance.now() - d[1]))); };
    addEventListener('pointerup', up); addEventListener('pointercancel', up);
    root.addEventListener('click', e => { const b = e.target.closest('.keys [data-key],.pages [data-key],.pages [data-a],[data-pair]'); if (b) sparks(...middle(b), 7, 34); });
    wasL = L; if (still) shade = 0; else board(); ready = true;
  }
  /* the app says the link changed */
  function link(was, now) {
    if (now === 'on') {
      reveal = still ? 1 : 0; shadeGoal = 0; look.arrive();
      pop(all('.keys button'), '0 16px', 18); pop(all('.dock button'), '0 22px', 40, 90);
    } else if (now === 'off' && (was === 'on' || was === 'lost')) { // landing: the shade comes down and opens again
      shadeGoal = 1; landed = 2.200; setTimeout(() => { shadeGoal = 0; }, 750); drop(500);
    } else if (now === 'off' && was === 'unpaired') { card('pass', '<small>Boarding pass</small><b>Paired</b><small>Seat 1A · your laptop</small>'); drop(900); }
    else if (now === 'off' && was === 'join') { jolt = .5; drop(); }
    else if (now === 'lost') { jolt = 1; }
    else if (now === 'unpaired') {
      const p = $('.pair', root); move(p, [{ translate: '0 90px', scale: .85, opacity: 0 }, { translate: '0 0', scale: 1, opacity: 1 }], 700, 200);
      pop([...p.children], '0 24px', 80, 320);
    }
    if (now === 'on' || now === 'join' || now === 'lost') move($('.bye', root), [{ scale: was === 'off' ? .2 : 1 }, { scale: 1 }]);
  }
  /* sync() ran: swap the status line with a little roll, and lay the pieces out again after a turn of the phone */
  function sync() {
    const s = $('.st', root), t = s.textContent.replace(/\d+ ms/, '');
    if (t !== said) { said = t; move(s, [{ translate: '0 12px', opacity: 0 }, { translate: '0 0', opacity: 1 }], 500); }
    pill(); if (ready && L !== wasL) { wasL = L; board(); }
  }
  function pill() {
    const b = $('[data-p][aria-current=true]', root), p = $('.drawer .pill', root); if (!b || !b.offsetWidth) return;
    Object.assign(p.style, { width: b.offsetWidth + 'px', translate: b.offsetLeft + 'px 0' });
  }
  function page(n) { pill(); if (st.kb) pop(all(`.pages .p${n} button`), '0 18px', 14); }
  function keyboard(open) { if (open) { pop(all(`.pages .p${st.page} button`), '0 30px', 16, 60); requestAnimationFrame(pill); } }
  function tip(bad) {
    const e = $('.tip', root); move(e, [{ scale: .6 }, { scale: 1 }]);
    if (bad) move(e, [0, -12, 10, -7, 4, 0].map(x => ({ translate: x + 'px 0' })), 450, 180, 'ease-out');
  }
  function mic(on) { const b = $('.dock [data-k=mic]', root); if (on) sparks(...middle(b), 12, 48, '#ff7a4d'); move(b, [{ scale: on ? 1.250 : .85 }, { scale: 1 }], 600); }
  function mod(b) { if (mods[b.dataset.m]) sparks(...middle(b), 6, 30, '#fff'); }
  function notch(s) { move($('.wheel b', root), [{ translate: `0 ${s * 14}px`, scale: 1.250 }, { translate: '0 0', scale: 1 }], 380); move($('.wheel', root), [{ filter: 'brightness(1.7)' }, { filter: 'brightness(1)' }], 260, 0, 'ease-out'); }
  function flip() { move($('.wheel div', root), [{ scale: '1 0' }, { scale: '1 1' }], 520); }
  function lockLaptop() { card('padlock', '<svg viewBox="0 0 24 24"><path class="shackle" d="M8 11V7a4 4 0 0 1 8 0v4"/><path d="M6 11h12v9H6zM12 14.500v2"/></svg><b>Locking the laptop</b>'); }
  /* where a finger lands on the laptop's picture */
  const at = e => { const o = root.getBoundingClientRect(); return [e.clientX - o.left, e.clientY - o.top]; };
  const tap = (e, col = '#fff3e2', r = 34) => { if (still || st.link !== 'on') return; const [x, y] = at(e); marks.push({ x, y, col, r, t: 0 }); if (marks.length > 6) marks.shift(); };
  const press = e => { if (still || st.link !== 'on') return; const [x, y] = at(e); hold = { x, y, t: 0 }; };
  const unpress = () => { hold = null; };

  /* every frame, after the picture has its place */
  function frame(dt) {
    landed = Math.max(0, landed - dt);
    shade = ease(shade, shadeGoal, dt, shadeGoal ? 9 : st.t < .25 ? 0 : 5);
    // The engines shake the cabin while the key is held, and turbulence does when the link drops. Only the drawing moves.
    jolt = st.link === 'lost' ? Math.max(.12, jolt - dt) : Math.max(0, jolt - dt * 1.600);
    const shake = still ? 0 : st.hold * st.hold * 3.500 + jolt * 5 * (st.link === 'lost' ? .5 + .5 * Math.sin(st.t * 2.300) : 1);
    cv.style.translate = shake > .05 ? `${(Math.random() - .5) * shake}px ${(Math.random() - .5) * shake}px` : '';
    const step3 = st.holding ? Math.floor(st.hold * 3) : 0; if (step3 > rumble) buzz(6 + step3 * 5); rumble = step3;
    $('.open', root).style.scale = still ? '' : String(1 - st.hold * .12);
    if (st.link !== 'on') { marks = []; hold = null; return; }
    if (reveal < 1) { // the way in: a round window opens on the laptop
      reveal = Math.min(1, reveal + dt / .55);
      const x = V.x + V.w / 2, y = V.y + V.h / 2, r = ease3(reveal) * Math.hypot(V.w, V.h) / 2;
      c.save(); c.beginPath(); c.rect(V.x, V.y, V.w, V.h); c.clip(); c.beginPath(); c.rect(V.x, V.y, V.w, V.h); c.arc(x, y, r, 0, TAU, true); c.fillStyle = '#0b171c'; c.fill('evenodd');
      c.beginPath(); c.arc(x, y, r, 0, TAU); c.strokeStyle = '#f3cf63'; c.lineWidth = 5 * (1 - reveal) + 1; c.stroke(); c.restore();
    }
    if (hold) { hold.t += dt; if (hold.t > .12) { c.lineCap = 'round'; ring(hold.x, hold.y, 40, 1, '#0007', 8); ring(hold.x, hold.y, 40, (hold.t - .12) / .36, '#f3cf63', 5); } }
    marks = marks.filter(m => (m.t += dt) < .42);
    for (const m of marks) { const k = m.t / .42; c.globalAlpha = 1 - k; c.beginPath(); c.arc(m.x, m.y, 7 + ease3(k) * m.r, 0, TAU); c.lineWidth = 6; c.strokeStyle = '#0008'; c.stroke(); c.lineWidth = 3; c.strokeStyle = m.col; c.stroke(); c.globalAlpha = 1; }
  }
  function sound(on) { const b = $('.dock [data-k=sound]', root); if (on) sparks(...middle(b), 12, 48, '#f3cf63'); move(b, [{ scale: on ? 1.250 : .85 }, { scale: 1 }], 600); }
  return { mount, link, sync, page, keyboard, tip, mic, sound, mod, notch, flip, lockLaptop, tap, press, unpress, frame, get shade() { return shade; }, get landed() { return landed > 0; } };
})();
