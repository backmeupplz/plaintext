// getplaintext.org landing page: the flip demo, the quantum-attack toggle, the
// tabs and the reveal on scroll. field.js does the cipher field and the copy
// buttons.
const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
const noise = (n) => Array.from(crypto.getRandomValues(new Uint8Array(n)), (b) => B64[b & 63]).join('');

// Scramble an element's text into `to`, settling left to right.
function scramble(el, to) {
  if (still) return void (el.textContent = to);
  const from = el.textContent, len = Math.max(from.length, to.length), t0 = performance.now();
  cancelAnimationFrame(el._raf);
  const step = (t) => {
    const k = Math.min(1, (t - t0) / 650);
    let s = '';
    for (let i = 0; i < len; i++) {
      const settled = i / len < k * 1.15 - 0.15;
      s += settled ? to[i] ?? '' : B64[(Math.random() * 64) | 0];
    }
    el.textContent = k < 1 ? s.slice(0, Math.round(from.length + (to.length - from.length) * k)) : to;
    if (k < 1) el._raf = requestAnimationFrame(step);
  };
  el._raf = requestAnimationFrame(step);
}

const demo = document.querySelector('.demo');
if (demo) {
  const buttons = [...demo.querySelectorAll('.flip button')];
  const slots = [...demo.querySelectorAll('[data-plain]')];
  let auto = !still, timer = 0;
  const show = (view) => {
    demo.dataset.view = view;
    for (const b of buttons) b.setAttribute('aria-pressed', String(b.dataset.view === view));
    for (const el of slots) {
      const plain = el.dataset.plain;
      scramble(el, view === 'you' ? plain : (el.dataset.prefix || '') + noise(Math.max(12, Math.round(plain.length * 1.4))));
    }
  };
  for (const b of buttons) b.addEventListener('click', () => { auto = false; clearTimeout(timer); show(b.dataset.view); });
  const tick = () => {
    if (!auto) return;
    show(demo.dataset.view === 'you' ? 'server' : 'you');
    timer = setTimeout(tick, demo.dataset.view === 'you' ? 2600 : 3400);
  };
  if (auto) timer = setTimeout(tick, 2200);
}

const attack = document.querySelector('.attack');
if (attack) {
  const halves = document.querySelector('.halves');
  const label = attack.querySelector('span');
  attack.addEventListener('click', () => {
    const on = halves.dataset.attack !== 'on';
    halves.dataset.attack = on ? 'on' : 'off';
    attack.setAttribute('aria-pressed', String(on));
    label.textContent = on ? attack.dataset.on : attack.dataset.off;
  });
}

for (const tabs of document.querySelectorAll('.tabs')) {
  const list = [...tabs.querySelectorAll('[role="tab"]')];
  const select = (tab, focus) => {
    for (const t of list) {
      const on = t === tab;
      t.setAttribute('aria-selected', String(on));
      t.tabIndex = on ? 0 : -1;
      document.getElementById(t.getAttribute('aria-controls')).hidden = !on;
    }
    if (focus) tab.focus();
  };
  list.forEach((tab, i) => {
    tab.addEventListener('click', () => select(tab));
    tab.addEventListener('keydown', (e) => {
      const d = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
      if (d) select(list[(i + d + list.length) % list.length], true);
    });
  });
  tabs.classList.add('js');
  select(list[0]);
}

if (!still && 'IntersectionObserver' in window) {
  document.documentElement.classList.add('js-reveal');
  const io = new IntersectionObserver((entries) => {
    for (const e of entries) if (e.isIntersecting) { e.target.classList.add('in'); io.unobserve(e.target); }
  }, { rootMargin: '0px 0px -8% 0px' });
  for (const el of document.querySelectorAll('[data-reveal]')) io.observe(el);
}
