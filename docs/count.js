// getplaintext.org's own count of where visits come from and how far they get (privacy page, DESIGN "Counting
// visits"). No cookie and no id: the visit lives in sessionStorage, so it ends with the tab, and each step it reaches
// goes once to the server with only its source, landing page, campaign, device class and country, where it adds one
// to that day's count. Nothing at all from a browser that asks not to be tracked, or from a bot. The web app adds its
// sign-up steps. field.js loads this once the page has loaded.
const KEY = 'plaintext-visit';
const COUNT = 'https://vault.getplaintext.org/v1/count';
const ua = navigator.userAgent;
const load = () => { try { return JSON.parse(sessionStorage.getItem(KEY)); } catch { return null; } };
const save = (v) => { try { sessionStorage.setItem(KEY, JSON.stringify(v)); } catch {} };
let from = '';
try { from = new URL(document.referrer).hostname; } catch {}
let visit = load();
// A page of this site opened in a new tab has no visit of its own: counting it would be a second visit, from nowhere.
// (In the same tab, one left before this loaded on the page before, it starts the visit here, without a source.)
if (from === location.hostname) from = '';
const off = location.origin !== 'https://getplaintext.org' || navigator.globalPrivacyControl || navigator.doNotTrack === '1'
  || navigator.webdriver || /\bbot\b|bot\/|crawl|spider|slurp|headless|lighthouse/i.test(ua)
  || (!visit?.dims && document.referrer.startsWith(location.origin) && history.length === 1);
let ready = Promise.resolve();

if (!off && !visit?.dims) {
  const q = new URLSearchParams(location.search);
  const touch = navigator.maxTouchPoints > 1;
  const landing = (document.documentElement.dataset.landing ?? location.pathname).toLowerCase();
  visit = {
    dims: {
      source: [q.get('utm_source'), q.get('ref'), from].map((s) => s?.toLowerCase().replace(/^www\./, '')).find((s) => /^[a-z0-9._-]{1,64}$/.test(s ?? '')) ?? '',
      landing: /^\/[a-z0-9/._-]{0,63}$/.test(landing) ? landing : '/other',
      campaign: [q.get('c'), q.get('utm_campaign')].find((c) => /^[\w-]{1,64}$/.test(c ?? '')) ?? '',
      device: /iPad|Tablet/.test(ua) || (/Macintosh/.test(ua) && touch) || (/Android/.test(ua) && !/Mobile/.test(ua)) ? 'tablet'
        : /Mobi|iPhone|Android/.test(ua) ? 'phone' : 'desktop',
      country: '',
    },
    sent: [],
  };
  save(visit);
  // The country Cloudflare, which serves this site, places the visitor in: the page asks it and sends only the code on.
  ready = fetch('/cdn-cgi/trace', { priority: 'low', signal: AbortSignal.timeout?.(3000) }).then((r) => r.text()).then((t) => {
    visit.dims.country = /^loc=([A-Z0-9]{2})$/m.exec(t)?.[1] ?? '';
    save(visit);
  }).catch(() => {});
}

// Once a visit: the stored copy decides, since the web app (or this page, back from the cache) may have added steps.
// A click goes at once, with the country only if it's known by then, since the page is about to go.
const count = (step, now) => (now ? Promise.resolve() : ready).then(() => {
  visit = load() ?? visit;
  if (off || !visit?.dims || visit.sent.includes(step)) return;
  visit.sent.push(step);
  save(visit);
  navigator.sendBeacon(COUNT, JSON.stringify({ step, ...visit.dims }));
});

if (!off && visit?.dims) {
  const { source, campaign, device } = visit.dims;
  count('view');
  const page = location.pathname.match(/^\/(?:fr\/)?(docs|privacy|terms)\//)?.[1];
  if (page) count(page);

  // Engaged: 10 seconds in view, or half the page scrolled.
  let left = 1e4, since = -1, timer = 0;
  const watch = () => {
    const shown = document.visibilityState === 'visible';
    if (shown && since < 0) { since = performance.now(); timer = setTimeout(() => count('engaged'), left); }
    if (!shown && since >= 0) { clearTimeout(timer); left -= performance.now() - since; since = -1; }
  };
  document.addEventListener('visibilitychange', watch);
  watch();
  addEventListener('scroll', function half() {
    if (scrollY + innerHeight < document.documentElement.scrollHeight / 2) return;
    count('engaged');
    removeEventListener('scroll', half);
  }, { passive: true });

  const pricing = document.getElementById('pricing');
  if (pricing && 'IntersectionObserver' in window) {
    const io = new IntersectionObserver((e) => { if (e.some((x) => x.isIntersecting)) { count('pricing'); io.disconnect(); } });
    io.observe(pricing);
  }

  // Each way to get Plaintext is its own step: a download card's own button by the card's platform, copying the
  // install or server command by what it installs, and any other link by where it goes.
  const CARDS = { ios: 'appstore', mac: 'mac', android: 'play', windows: 'windows', linux: 'linux', cli: 'cli', server: 'selfhost', web: 'webapp' };
  const HOSTS = { 'apps.apple.com': device === 'desktop' ? 'mac' : 'appstore', 'play.google.com': 'play', 'chromewebstore.google.com': 'chrome',
    'microsoftedge.microsoft.com': 'edge', 'addons.mozilla.org': 'firefox' };
  document.addEventListener('click', (e) => {
    const el = e.target.closest?.('a[href], [data-copy]');
    const u = el?.href && new URL(el.href, location.href), here = u?.origin === location.origin;
    const step = !el ? null
      : !u ? (/^docker /.test(el.dataset.copy) ? 'selfhost' : /\/install\b/.test(el.dataset.copy) ? 'cli' : null)
      : (el.matches('[data-go]') ? CARDS[el.closest('[data-os]')?.dataset.os] : null) ?? HOSTS[u.hostname]
        ?? (here && u.pathname === '/app/' ? 'webapp' : here && u.pathname.startsWith('/docs/self-hosting/') ? 'selfhost' : null);
    // The view goes first if it's still waiting for the country, so no click counts without its view.
    if (step) { count('view', true); count(step, true); }
  });

  // The stores' own campaign tokens, so their consoles count installs per source too: never more than the source and
  // campaign this visit already counts with.
  for (const a of document.querySelectorAll('a[href^="https://apps.apple.com/"], a[href^="https://play.google.com/"]')) {
    const u = new URL(a.href);
    if (u.hostname === 'apps.apple.com') {
      const mac = a.closest('[data-os]') ? a.closest('[data-os="mac"]') : device === 'desktop';
      u.searchParams.set('pt', '120004372');
      u.searchParams.set('ct', (campaign || source || 'site').slice(0, 40));
      u.searchParams.set('mt', mac ? '12' : '8');
    } else {
      u.searchParams.set('referrer', new URLSearchParams({ utm_source: source || 'getplaintext.org', utm_medium: 'site', utm_campaign: campaign || 'none' }).toString());
    }
    a.href = u;
  }
}
