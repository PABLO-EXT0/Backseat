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
  countdown();
}));
$('cancel').addEventListener('click', () => act($('cancel'), async () => { await invoke('stop_pairing'); hideCode(); }));
$('background').addEventListener('change', e => act(e.target, () => invoke('set_background', { on: e.target.checked })));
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

(async () => {
  try { await invoke('set_up'); } catch (e) { problem(String(e)); }
  await refresh();
  check(false);
  setInterval(() => { if (!busy && !document.hidden) refresh(); }, 2000);
  setInterval(countdown, 500);
})();
