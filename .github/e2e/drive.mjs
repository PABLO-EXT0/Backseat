// Drives the installed debug app over DevTools and adb, and checks what matters:
// it connects, the keyboard lies over the picture without moving anything, typing
// reaches the laptop, full screen can be dragged up, and the mic appears.
import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import assert from 'node:assert/strict';

const APP = 'space.vortexmc.backseat.debug';
const { LINK, OUT, TYPED, HOST } = process.env;
const adb = (...args) => execFileSync('adb', args, { maxBuffer: 64e6 });
const sh = command => adb('shell', command).toString();
const sleep = ms => new Promise(r => setTimeout(r, ms));
const shot = name => writeFileSync(`${OUT}/${name}.png`, adb('exec-out', 'screencap', '-p'));

sh(`am start -n ${APP}/space.vortexmc.backseat.MainActivity`);
await sleep(8000);
const pid = sh(`pidof ${APP}`).trim();
assert(pid, 'the app is not running');
adb('forward', 'tcp:9222', `localabstract:webview_devtools_remote_${pid}`);
const [page] = await (await fetch('http://127.0.0.1:9222/json/list')).json();
const socket = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((ok, no) => { socket.onopen = ok; socket.onerror = no; });
let id = 0;
const waiting = new Map();
socket.onmessage = e => { const m = JSON.parse(e.data); waiting.get(m.id)?.(m); };
socket.onclose = () => { console.error('the page closed: did the app or the emulator die?'); process.exit(1); };
async function js(expression) {
  const n = ++id;
  const reply = await new Promise((r, no) => { setTimeout(() => no(new Error(`the page did not answer: ${expression}`)), 30_000).unref(); waiting.set(n, r); socket.send(JSON.stringify({ id: n, method: 'Runtime.evaluate', params: { expression, returnByValue: true } })); });
  assert(!reply.result.exceptionDetails, `page error in ${expression}: ${JSON.stringify(reply.result.exceptionDetails)}`);
  return reply.result.result.value;
}
async function until(expression, what, seconds = 30) {
  for (let i = 0; i < seconds * 4; i++) { if (await js(expression)) return; await sleep(250); }
  shot(`failed-${what.replaceAll(' ', '-')}`);
  console.log('page state:', await js(`JSON.stringify(st)`));
  assert.fail(`timed out: ${what}`);
}
const click = selector => js(`document.querySelector(${JSON.stringify(selector)}).click()`);
const layout = () => js(`JSON.stringify([V.x, V.y, V.w, V.h, W, H])`);
const keyboardShown = () => /mInputShown=true/.test(sh('dumpsys input_method'));

shot('01-unpaired');
await js(`Native.pairText(${JSON.stringify(LINK)})`);
await until(`st.link === 'off'`, 'pairing');
await js(`Native.unlock()`);
// The phone's own PIN prompt. Its screen cannot be captured, so follow which window has the focus.
const focus = () => sh('dumpsys window | grep mCurrentFocus || true').trim();
const prompted = () => /BiometricPrompt/.test(focus());
for (let i = 0; i < 40 && !prompted(); i++) await sleep(500);
assert(prompted(), `the PIN prompt never appeared: ${focus()}`);
for (let attempt = 1; attempt <= 3 && prompted(); attempt++) {
  await sleep(3000);
  sh('input text 1111');
  await sleep(1000);
  sh('input keyevent 66');
  await sleep(4000);
  console.log(`PIN attempt ${attempt}, now focused: ${focus()}`);
}
assert(!prompted(), 'the PIN prompt did not take the PIN');
console.log('after the PIN:', await js(`JSON.stringify(st)`));
await until(`st.link === 'on'`, 'connecting', 40);
await sleep(4000);
shot('03-connected');

const before = await layout();
await click('.dock [data-k=keys]');
await until(`st.ime > 100`, 'keyboard opening');
await sleep(1500);
assert(keyboardShown(), 'the phone keyboard is not shown');
assert.equal(await layout(), before, 'opening the keyboard moved or resized something');
shot('04-keyboard');

// Real taps on the on-screen keyboard: the top row of letters, then Enter from the app.
const [, width, height] = sh('wm size').match(/(\d+)x(\d+)/).map(Number);
const { ime, dpr } = JSON.parse(await js(`JSON.stringify({ ime: st.ime, dpr: devicePixelRatio })`));
const top = height - ime * dpr;
for (const column of [0, 2, 4]) { sh(`input tap ${Math.round(width * (column + 0.5) / 10)} ${Math.round(top + ime * dpr * 0.26)}`); await sleep(400); }
shot('05-typed');
await js(`BS.press('enter')`);
await sleep(1500);
const typed = readFileSync(TYPED, 'utf8');
console.log('typed on the laptop:', JSON.stringify(typed));
assert(typed.trim().length >= 2, 'taps on the phone keyboard did not reach the laptop');

await click('.drawer [data-k=keys]');
await until(`!st.kb`, 'keyboard closing');
await click('.dock [data-k=full]');
await until(`L`, 'full screen');
await sleep(3000);
shot('06-full');
const wide = await layout();
await click('.dock [data-k=keys]');
await until(`st.ime > 50`, 'keyboard in full screen');
await sleep(1500);
assert.equal(await layout(), wide, 'the keyboard moved or resized something in full screen');
shot('07-full-keyboard');
const [, long, short] = [0, Math.max(width, height), Math.min(width, height)];
const y0 = await js(`view.y`);
sh(`input swipe ${long / 2} ${Math.round(short * 0.3)} ${long / 2} ${Math.round(short * 0.02)} 600`);
await sleep(1500);
shot('08-full-keyboard-dragged');
console.log('picture moved from', y0, 'to', await js(`view.y`));
assert((await js(`view.y`)) > y0 || (await js(`view.y`)) > 0, 'the picture could not be dragged up');

await click('.drawer [data-k=keys]');
await click('.dock [data-k=mic]');
await until(`st.mic`, 'mic turning on');
await sleep(1500);
const sources = execFileSync('pactl', ['list', 'short', 'sources']).toString();
console.log(sources);
assert(/backseat|phone/i.test(sources), 'the laptop has no microphone from the phone');
shot('09-mic');
await click('.dock [data-k=mic]');
await until(`!st.mic`, 'mic turning off');

// The lock: leave with the mic on, turn it off from the notification, and nothing may stay connected.
const connections = () => execFileSync(HOST, ['status']).toString().trim();
await click('.dock [data-k=mic]');
await until(`st.mic`, 'mic turning on again');
sh('input keyevent 3');
await sleep(2000);
assert(/mic/i.test(connections()), 'the mic should stay on with its notification');
sh('cmd statusbar expand-notifications');
await sleep(2000);
shot('10-notification');
sh('uiautomator dump /sdcard/ui.xml');
const found = sh('cat /sdcard/ui.xml').match(/text="Turn mic off"[^>]*?bounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/i);
assert(found, 'no "Turn mic off" button in the notifications');
const [x1, y1, x2, y2] = found.slice(1).map(Number);
sh(`input tap ${(x1 + x2) >> 1} ${(y1 + y2) >> 1}`);
await sleep(4000);
assert.equal(connections(), '', 'something stayed connected after the mic was turned off while away');
// Back within five minutes it reconnects by itself; after more, it stays locked.
const back = () => sh(`monkey -p ${APP} -c android.intent.category.LAUNCHER 1`);
back();
await until(`st.link === 'on'`, 'reconnecting on the way back', 40);
sh('input keyevent 3');
await sleep(5 * 60_000 + 15_000);
assert.equal(connections(), '', 'something stayed connected while away');
back();
await sleep(8000);
shot('11-back-after-5-minutes');
assert.equal(await js(`st.link`), 'off', 'the app did not lock after five minutes away');
assert.equal(connections(), '', 'the app connected again without the fingerprint');
console.log('all checks passed');
socket.onclose = null;
socket.close();
