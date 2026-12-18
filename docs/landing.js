// getplaintext.org landing page: the download button for this device, the flip
// demo, the quantum-attack toggle, the tabs and the reveal on scroll. field.js does the cipher field and the copy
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

// Point every [data-get] button at the first card in #download made for this
// device that has a live [data-go] link. Cards marked data-test send people to
// the card, which explains the choice, rather than straight to a file.
function platform() {
  // The reduced user-agent strings browsers send still name the OS family.
  if (/iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1)) return ['ios', 'web'];
  if (/Android/.test(ua)) return ['android', 'web'];
  if (/Macintosh/.test(ua)) return ['mac', 'extension', 'web'];
  if (/Windows/.test(ua)) return ['extension', 'windows', 'web'];
  if (/CrOS/.test(ua)) return ['extension', 'android', 'web'];
  // Chrome on a big Android tablet asks for desktop sites with a Linux user agent.
  if (/Linux/.test(ua)) return navigator.maxTouchPoints > 1 && matchMedia('(pointer: coarse)').matches ? ['android', 'linux', 'web'] : ['extension', 'linux', 'web'];
  return ['web'];
}
// A card's link for this browser: one without data-browser fits any browser,
// so the extension card can hold one link per store. Edge also installs from
// the Chrome Web Store.
const ua = navigator.userAgent;
const browsers = /Edg\//.test(ua) ? ['edge', 'chrome'] : /Firefox\//.test(ua) ? ['firefox'] : /Chrome\//.test(ua) ? ['chrome'] : [];
const go = (card) => {
  const links = [...(card?.querySelectorAll('[data-go]') ?? [])];
  return browsers.map((b) => links.find((a) => a.dataset.browser === b)).find(Boolean) ?? links.find((a) => !a.dataset.browser);
};
const card = platform().map((os) => document.querySelector(`.get[data-os="${os}"]`)).find(go);
if (card) {
  card.classList.add('here');
  for (const b of document.querySelectorAll('[data-get]')) {
    b.href = 'test' in card.dataset ? `#${card.id}` : go(card).href;
    b.querySelector('.get-label').textContent = card.dataset.label;
    b.querySelector('.get-sub').textContent = card.dataset.sub;
  }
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
  if (auto) timer = setTimeout(tick, 4500);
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

// A campaign code on the link to this page (`?c=`, or `utm_campaign=` as Radiant's links carry it) goes on to the web
// app, whose sign-up passes it to the server's count of new accounts per code, which keeps it with the account (privacy page).
const query = new URLSearchParams(location.search), campaign = [query.get('c'), query.get('utm_campaign')].find((c) => /^[\w-]{1,64}$/.test(c ?? ''));
if (campaign) for (const a of document.querySelectorAll('a[href="/app/"]')) a.search = `?c=${encodeURIComponent(campaign)}`;
