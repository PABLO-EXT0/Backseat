'use strict';
const invoke = window.__TAURI__.core.invoke;
const $ = id => document.getElementById(id);
let phonesShown = '', paired = null, until = 0, lasts = 120, busy = false;

const problem = text => { $('problem').textContent = text || ''; $('problem').hidden = !text; };

// One change at a time, with its button greyed out until it is done.
async function act(button, work) {
  if (busy) return;
  busy = true; button.disabled = true; button.classList.add('working'); problem('');
  try { await work(); } catch (e) { problem(String(e)); }
  busy = false; button.disabled = false; button.classList.remove('working');
  await refresh();
}

function status(o) {
  if (!o.state) return o.background ? 'Not running. Close this window and open it again.' : 'Off. Turn on “Run in the background” to use your phone.';
  const c = o.state.connected;
  if (!c.length) return 'Ready for your phone';
  const name = c[0].name;
  if (c.some(x => x.role === 'mic')) return `${name} is connected, its mic is on`;
  if (c.some(x => x.role === 'sound')) return `${name} is connected, the sound plays there`;
  return `${name} is using this laptop`;
}

function phones(list, connected) {
  const now = JSON.stringify([list, connected.map(c => c.name)]);
  if (now === phonesShown) return;
  phonesShown = now;
  $('phones').replaceChildren(...list.map(phone => {
    const item = document.createElement('li'), name = document.createElement('span'), remove = document.createElement('button');
    name.textContent = phone.name;
    if (connected.some(c => c.name === phone.name)) {
      const on = document.createElement('small');
      on.textContent = 'Connected now';
      name.append(on);
    }
    remove.type = 'button';
    remove.textContent = 'Remove';
    // A second press, so a phone is not removed by a slip.
    remove.addEventListener('click', () => {
      if (remove.textContent === 'Remove') { remove.textContent = 'Press again'; setTimeout(() => { remove.textContent = 'Remove'; }, 4000); return; }
      act(remove, async () => {
        item.classList.add('leaving');
        try { await invoke('remove', { fingerprint: phone.fingerprint }); } catch (e) { item.classList.remove('leaving'); throw e; }
      });
    });
    item.append(name, remove);
    return item;
  }));
  $('none').hidden = list.length > 0;
}

function hideCode() {
  until = 0; paired = null;
  $('code').hidden = true; $('pair').hidden = false;
  $('home').classList.remove('coding');
  $('qr').removeAttribute('src'); $('link').textContent = '';
}

async function refresh() {
  let o;
  try { o = await invoke('overview'); } catch (e) { problem(String(e)); return; }
  const said = status(o);
  if ($('status').textContent !== said) {
    $('status').textContent = said;
    $('status').animate([{ opacity: 0, translate: '0 10px' }, { opacity: 1, translate: '0 0' }], 350);
  }
  const connected = o.state?.connected ?? [];
  $('scene').classList.toggle('off', !o.state);
  $('scene').classList.toggle('connected', connected.length > 0);
  $('scene').classList.toggle('mic', connected.some(c => c.role === 'mic'));
  $('version').textContent = `Version ${o.version}`;
  $('background').checked = o.background;
  $('sound').hidden = !o.missing.length;
  $('firewall').hidden = !o.firewall;
  $('unlock').hidden = o.unlock === 'on';
  $('unlock').textContent = o.unlock === 'old' ? 'Set it up again' : 'Set it up';
  $('unlockOff').hidden = o.unlock === 'off';
  $('unlockLine').textContent = o.unlock === 'on' && !o.background
    ? 'Not working while “Run in the background” is off.'
    : o.unlock === 'on'
    ? 'On. After a restart, open Backseat on your phone and type your password.'
    : 'Type your password on your phone while the login screen is up. Your laptop asks for it once, here, to set this up.';
  $('pair').disabled = !o.state;
  if (!o.state) return;
  phones(o.state.phones, o.state.connected);
  // A new phone in the list means the code was used.
  if (paired && o.state.phones.some(p => !paired.has(p.fingerprint))) hideCode();
}

function countdown() {
  if (!until) return;
  const left = Math.ceil((until - Date.now()) / 1000);
  if (left <= 0) return hideCode();
  $('time').value = left / lasts;
  $('left').textContent = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, '0')} left`;
}

$('pair').addEventListener('click', () => act($('pair'), async () => {
  const state = (await invoke('overview')).state;
  const code = await invoke('pair');
  paired = new Set(state.phones.map(p => p.fingerprint));
  lasts = code.seconds; until = Date.now() + lasts * 1000;
  $('qr').src = code.picture; $('link').textContent = code.link;
  $('code').hidden = false; $('pair').hidden = true;
  $('home').classList.add('coding');
  countdown();
}));
$('cancel').addEventListener('click', () => act($('cancel'), async () => { await invoke('stop_pairing'); hideCode(); }));
$('background').addEventListener('change', e => act(e.target, () => invoke('set_background', { on: e.target.checked })));
$('unlock').addEventListener('click', () => act($('unlock'), () => invoke('set_unlock', { on: true })));
$('unlockOff').addEventListener('click', () => act($('unlockOff'), () => invoke('set_unlock', { on: false })));
$('allow').addEventListener('click', () => act($('allow'), () => invoke('allow_firewall')));
$('addSound').addEventListener('click', () => act($('addSound'), () => invoke('install_sound')));
$('install').addEventListener('click', () => act($('install'), () => invoke('update_install')));

async function check(asked) {
  try {
    const version = await invoke('update_check');
    $('update').hidden = !version;
    if (version) $('newVersion').textContent = `Backseat ${version}`;
    else if (asked) $('check').textContent = 'Up to date';
  } catch (e) { if (asked) problem(String(e)); }
}
$('check').addEventListener('click', () => act($('check'), () => check(true)));

// ---- Use it away from home ----

let awayHost = null, sshPort = null, removing = false, editing = false;
const STEPS = {
  setup: [['connect', 'Signing in'], ['check', 'Looking at the server'], ['copy', 'Copying the relay'], ['install', 'Starting it'], ['verify', 'Trying it from here']],
  remove: [['connect', 'Signing in'], ['check', 'Looking at the server'], ['remove', 'Taking the relay away']],
};

// Nothing scrolls: a view taller than the window is drawn a bit smaller.
function fit() {
  const view = document.querySelector('.view:not([hidden])');
  view.style.zoom = 1;
  const tall = view.scrollHeight;
  if (tall > innerHeight) view.style.zoom = innerHeight / tall;
}
addEventListener('resize', fit);
new MutationObserver(fit).observe(document.body, { subtree: true, childList: true, attributes: true, attributeFilter: ['hidden'] });

function show(id) {
  for (const view of document.querySelectorAll('.view')) view.hidden = view.id !== id;
  const view = $(id);
  view.animate([{ opacity: 0, translate: id === 'away' ? '70px 0' : '-70px 0' }, { opacity: 1, translate: '0 0' }], { duration: 420, easing: 'cubic-bezier(.2,.9,.25,1.15)' });
  fit();
}

// The servers Underpass knows. Picking one fills in its address; typing still works.
let known = [];

function markPicked() {
  for (const pick of $('picks').children) pick.setAttribute('aria-pressed', pick.dataset.host === $('host').value.trim());
}

function drawKnown() {
  $('picks').replaceChildren(...known.map(({ name, host }, at) => {
    const pick = document.createElement('button');
    pick.type = 'button';
    pick.dataset.host = host;
    pick.style.animationDelay = `${at * 70}ms`;
    const title = document.createElement('b'), address = document.createElement('small');
    title.textContent = name;
    address.textContent = host;
    pick.append(title, address);
    pick.addEventListener('click', () => {
      $('host').value = host;
      markPicked();
      ($('user').value ? $('password') : $('user')).focus();
    });
    return pick;
  }));
  markPicked();
}
$('host').addEventListener('input', markPicked);

function drawAway() {
  const form = !awayHost || editing || removing;
  $('isOn').hidden = form;
  $('server').hidden = !form;
  $('intro').hidden = !!awayHost;
  $('go').textContent = removing ? 'Remove from the server' : 'Set it up';
  $('forget').hidden = !removing;
  $('keep').hidden = !(removing || editing);
  $('known').hidden = removing || !known.length;
  markPicked();
  $('awayLine').textContent = awayHost ? `On, through ${awayHost}` : 'Off. Your phone works on your home Wi-Fi.';
  fit();
}

async function loadAway() {
  try {
    const status = await invoke('away_status');
    awayHost = status.host; sshPort = status.ssh_port;
  } catch (e) { wrong(e); }
  if (awayHost) { $('onHost').textContent = awayHost; if (!$('host').value) $('host').value = awayHost; }
  if (sshPort) $('port').value = sshPort;
  try { known = await invoke('away_servers') ?? []; } catch { known = []; }
  drawKnown();
  drawAway();
}

function wrong(error) {
  $('why').textContent = error ? error.message ?? String(error) : '';
  $('wrong').hidden = !error;
  $('newIdentity').hidden = !error?.changed;
}

function step(name) {
  let now = false;
  for (const item of [...$('steps').children].reverse()) {
    if (item.dataset.step === name) { item.className = 'now'; now = true; }
    else item.className = now ? 'done' : '';
  }
}

// The form gives way to the steps while the server is being worked on.
async function working(kind, work) {
  if (busy) return false;
  busy = true; wrong(null);
  $('steps').replaceChildren(...STEPS[kind].map(([name, text]) => {
    const item = document.createElement('li');
    item.dataset.step = name;
    item.textContent = text;
    return item;
  }));
  $('server').hidden = true; $('intro').hidden = true; $('isOn').hidden = true;
  $('steps').hidden = false; $('back').disabled = true;
  let done = false;
  try { await work(); done = true; } catch (e) { wrong(e); }
  $('steps').hidden = true; $('back').disabled = false;
  busy = false;
  return done;
}

const typed = () => ({ host: $('host').value.trim(), port: Number($('port').value) || 0, user: $('user').value.trim(), password: $('password').value });

$('server').addEventListener('submit', async event => {
  event.preventDefault();
  const server = typed(), taking = removing;
  let note = null;
  const done = await working(taking ? 'remove' : 'setup', async () => {
    if (taking) await invoke('away_remove', { server });
    else note = await invoke('away_set_up', { server });
  });
  if (done) {
    $('password').value = '';
    removing = editing = false;
    $('note').textContent = note || ''; $('note').hidden = !note;
    $('onLine').textContent = note ? 'The relay is set up.' : 'Your phone can reach this laptop from anywhere.';
    if (taking) $('host').value = '';
  }
  await loadAway();
});
$('openAway').addEventListener('click', async () => { removing = editing = false; wrong(null); show('away'); await loadAway(); });
$('back').addEventListener('click', () => { $('password').value = ''; show('home'); });
$('change').addEventListener('click', () => { editing = true; wrong(null); drawAway(); });
$('ask').addEventListener('click', () => { removing = true; wrong(null); drawAway(); });
$('keep').addEventListener('click', () => { removing = editing = false; $('password').value = ''; wrong(null); drawAway(); });
$('forget').addEventListener('click', () => act($('forget'), async () => {
  await invoke('away_forget');
  removing = false; $('host').value = ''; $('password').value = ''; wrong(null);
  await loadAway();
}));
$('newIdentity').addEventListener('click', () => act($('newIdentity'), async () => {
  await invoke('away_forget_identity', { host: typed().host, port: typed().port });
  wrong(null);
}));
window.__TAURI__.event.listen('away-step', event => step(event.payload));

(async () => {
  loadAway();
  try { await invoke('set_up'); } catch (e) { problem(String(e)); }
  await refresh();
  check(false);
  setInterval(() => { if (!busy && !document.hidden) refresh(); }, 2000);
  setInterval(countdown, 500);
})();
