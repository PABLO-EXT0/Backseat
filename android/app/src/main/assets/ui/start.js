for (const f of ['60px League', '600 16px Figtree']) document.fonts.load(f);
mount('flight', $('#host'));
new ResizeObserver(() => size()).observe($('#host'));
let last = performance.now();
const loop = now => { requestAnimationFrame(loop); const dt = Math.min(.05, (now - last) / 1000); last = now; step(dt); };
requestAnimationFrame(loop);
N.ready();
