// getplaintext.org: copy buttons, the cipher field behind the page, and the site's own visit count (count.js).
//
// Rows of base64 ciphertext run across the page over a faint lattice. Where a
// row passes a section's stage, the pointer, a tap or one of the small pops
// that come and go, its glyphs scramble and resolve into the plaintext they
// stand for. Glyphs are 6×13 bitmaps from the public-domain X11 "fixed" font
// (regular and bold), drawn into RGBA buffers here and copied to two canvas 2D
// layers with putImageData: no WebGL, no fillText, and nothing reads a canvas
// back, so it draws the same with resistFingerprinting on.

// Each glyph is 13 rows of 6 bits, one base64 digit per row, in CHARS order.
const CHARS = ' !"#$%&\'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~·∙•∘×÷±≡≈∴∷∶◦⋅';
const FONT = 'AAAAAAAAAAAAAAAIIIIIIIAIAAAAUUUAAAAAAAAAAAUU+U+UUAAAAAIeoocKK8IAAAASqUEIQUqkAAAAAQooQomkaAAAAIIIAAAAAAAAAEIIQQQQQIIEAAQIIEEEEEIIQAAAIqcqIAAAAAAAAAAII+IIAAAAAAAAAAAAAMIQAAAAAAA+AAAAAAAAAAAAAAAIcIAAACCEEIQQggAAAAIUiiiiiUIAAAAIYoIIIII+AAAAciiCEIQg+AAAA+CEIcCCicAAAAEEMUUk+EEAAAA+ggsyCCicAAAAcigg8iiicAAAA+CEEIIQQQAAAAciiiciiicAAAAciiieCCicAAAAAAIcIAAIcIAAAAAIcIAAMIQAAACEIQgQIECAAAAAAA+AA+AAAAAAgQIECEIQgAAAAciiCEIIAIAAAAciimqqsgeAAAAIUiii+iiiAAAA8SSScSSS8AAAAcigggggicAAAA8SSSSSSS8AAAA+ggg8ggg+AAAA+ggg8ggggAAAAcigggmiicAAAAiiii+iiiiAAAAcIIIIIIIcAAAAOEEEEEEkYAAAAiikowokiiAAAAgggggggg+AAAAii2qqiiiiAAAAiyyqqmmiiAAAAciiiiiiicAAAA8iii8ggggAAAAciiiiiiqcCAAA8iii8okiiAAAAciggcCCicAAAA+IIIIIIIIAAAAiiiiiiiicAAAAiiiiUUUIIAAAAiiiiqqqqUAAAAiiUUIUUiiAAAAiiUUIIIIIAAAA+CEEIQQg+AAAcQQQQQQQQQcAAAggQQIEECCAAAcEEEEEEEEEcAAAIUiAAAAAAAAAAAAAAAAAAA+AAIEAAAAAAAAAAAAAAAcCeimaAAAAggg8iiii8AAAAAAAciggicAAAACCCeiiiieAAAAAAAci+gicAAAAMSQQ8QQQQAAAAAAAciiieCicAAgggsyiiiiAAAAAIAYIIIIcAAAAAEAMEEEEkkYAAgggkowokiAAAAYIIIIIIIcAAAAAAA0qqqqiAAAAAAAsyiiiiAAAAAAAciiiicAAAAAAA8iii8gggAAAAAeiiieCCCAAAAAsyggggAAAAAAAciYEicAAAAAQQ8QQQSMAAAAAAAiiiimaAAAAAAAiiiUUIAAAAAAAiiqqqUAAAAAAAiUIIUiAAAAAAAiiimaCicAAAAA+EIQg+AAAGIIIIwIIIIGAAAIIIIIIIIIAAAwIIIIGIIIIwAAASqkAAAAAAAAAAAAAAMAAAAAAAAAAAIcIAAAAAAAAAc+++cAAAAAAAAAIUIAAAAAAAAAAiUIUiAAAAAAIIA+AIIAAAAAAII+IIA+AAAAAAAA+A+A+AAAAAAASqkSqkAAAAAAAAAIAAiAAAAAAAAASAASAAAAAAAAAIAAIAAAAAAAciiicAAAAAAAAAAIAAAAAA';
const BOLD = 'AAAAAAAAAAAAAAAMMMMMMMAMAAAA222AAAAAAAAAAAee/e/eeAAAAAAMe8ePeMAAAAAb/eGMYe/2AAAAAAY88Y/2fAAAAMMMAAAAAAAAAGMMYYYYYMMGAAYMMGGGGGMMYAAAAAze/ezAAAAAAAAMM/MMAAAAAAAAAAAAAOMYAAAAAAA/AAAAAAAAAAAAAAAMeMAAADDGGMYYwwAAAAMezzzzzeMAAAAMc8MMMMM/AAAAezzDGMYw/AAAA/DGMeDDzeAAAAGGOeW2/GGAAAA/ww+7DDzeAAAAOYww+7zzeAAAA/DGGMMYYYAAAAezzzezzzeAAAAezz3fDDGcAAAAAMeMAAMeMAAAAAAMeMAAOMYAAADGMYwYMGDAAAAAAA/AA/AAAAAAwYMGDGMYwAAAAezzDGMMAMAAAAezz3//+wfAAAAMezzz/zzzAAAA+bbbebbb+AAAAezwwwwwzeAAAA+bbbbbbb+AAAA/www+www/AAAA/www+wwwwAAAAezwww3zzeAAAAzzzz/zzzzAAAAeMMMMMMMeAAAAPDDDDDDzeAAAAzz28482zzAAAAwwwwwwww/AAAAzz///zzzzAAAAz77//33zzAAAAezzzzzzzeAAAA+zzz+wwwwAAAAezzzzzz/eDAAA+zzz+82zzAAAAezwweDDzeAAAA/MMMMMMMMAAAAzzzzzzzzeAAAAzzzzeeeMMAAAAzzzz////zAAAAzzeeMeezzAAAAzzeeMMMMMAAAA/DGGMYYw/AAAeYYYYYYYYYeAAAwwYYMGGDDAAAeGGGGGGGGGeAAAMezAAAAAAAAAAAAAAAAAAA/AAYMAAAAAAAAAAAAAAAeDfz3bAAAAwww27zz72AAAAAAAezwwzeAAAADDDb3zz3bAAAAAAAez/wweAAAAObYY+YYYYAAAAAAAf22cwezeAAwww27zzzzAAAAMMAcMMMMeAAAAGGAOGGGG22cAAwww28482zAAAAcMMMMMMMeAAAAAAA+////zAAAAAAA27zzzzAAAAAAAezzzzeAAAAAAA27z72wwwAAAAAb3z3bDDDAAAAA27wwwwAAAAAAAezcGzeAAAAAYY+YYYbOAAAAAAAzzzz3bAAAAAAAzzzeeMAAAAAAAzz///SAAAAAAAzeMMezAAAAAAAzzz3bDzeAAAAA/GMYw/AAAOYYYM4MYYYOAAAMMMMMMMMMAAA4MMMYOYMMM4AAAa+kAAAAAAAAAAAAAMMAAAAAAAAAAAIcIAAAAAAAAAAMeeMAAAAAAAAAIUIAAAAAAAAAAzeMezAAAAAAMMA/AMMAAAAAMM//MMA//AAAAAAA+A+A+AAAAAAASqkSqkAAAAAAAAAIAAiAAAAAAAAASAASAAAAAAAAAIAAIAAAAAAAciiicAAAAAAAAAAMAAAAAA';

const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
const CW = 6; // glyph cell, in framebuffer pixels
const CH = 13;
const RH = 16; // row pitch
const MAX_PIXELS = 2048 * 1280;

const said = document.createElement('span');
said.className = 'sr';
said.setAttribute('role', 'status');
document.body.append(said);
for (const button of document.querySelectorAll('[data-copy]')) {
  button.addEventListener('click', () => {
    navigator.clipboard?.writeText(button.dataset.copy).then(() => {
      said.textContent = 'Copied to the clipboard';
      setTimeout(() => (said.textContent = ''), 1600);
      button.classList.add('copied');
      setTimeout(() => button.classList.remove('copied'), 1600);
    }, () => {});
  });
}

// The site's own visit count, only once the page has loaded and painted its largest content (or 3 seconds on), and at
// low priority, so counting never slows it down. Not on a page marked data-uncounted.
const loaded = new Promise((done) => (document.readyState === 'complete' ? done() : addEventListener('load', done, { once: true })));
const painted = new Promise((done) => {
  setTimeout(done, 3000);
  if (!window.PerformanceObserver?.supportedEntryTypes?.includes('largest-contentful-paint')) return done();
  new PerformanceObserver((_, o) => { o.disconnect(); done(); }).observe({ type: 'largest-contentful-paint', buffered: true });
});
if (!document.documentElement.hasAttribute('data-uncounted')) Promise.all([loaded, painted]).then(() => setTimeout(() => {
  document.head.append(Object.assign(document.createElement('script'), { type: 'module', src: '/count.js?v=1', fetchPriority: 'low' }));
}));

const sky = document.querySelector('.sky');
if (sky) {
  try {
    field(sky);
  } catch {
    sky.remove();
  }
}

function hash(x) {
  x = Math.imul(x ^ (x >>> 16), 0x7feb352d);
  x = Math.imul(x ^ (x >>> 15), 0x846ca68b);
  return (x ^ (x >>> 16)) >>> 0;
}

function decode(s) {
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = B64.indexOf(s[i]);
  return out;
}

function rgb(hex) {
  const v = parseInt(hex.trim().replace('#', ''), 16);
  return [(v >> 16) & 255, (v >> 8) & 255, v & 255];
}

function field(sky) {
  const regular = decode(FONT);
  const bold = decode(BOLD);
  const chars = [...CHARS];
  const at = new Map(chars.map((c, i) => [c, i]));
  const cipher = [...B64].map((c) => at.get(c));
  const scramble = [...B64 + '·∙•∘×÷±≡≈∴∷∶◦⋅'].map((c) => at.get(c));
  const dot = at.get('·');
  const ring = at.get('∘');
  const pad = at.get('=');

  const glow = document.createElement('canvas');
  const ink = document.createElement('canvas');
  glow.className = 'glow';
  ink.className = 'ink';
  const gctx = glow.getContext('2d');
  const ictx = ink.getContext('2d');
  if (!gctx || !ictx) throw new Error('no canvas 2d');
  sky.append(glow, ink);

  const fixed = getComputedStyle(sky).position === 'fixed';
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  const finePointer = matchMedia('(hover: hover) and (pointer: fine)').matches;
  const density = +(sky.dataset.density || 0.62);

  // Sections that say something: their rows carry their phrases, and their
  // .stage is where those rows resolve into plaintext.
  const sections = [...document.querySelectorAll('[data-say]')].map((el) => ({
    el,
    stage: el.querySelector('.stage'),
    // The glyphs are ASCII: é is drawn as e and ’ as '.
    say: el.dataset.say.normalize('NFD').replace(/[\u0300-\u036f]/g, '').replace(/’/g, "'").split('|'),
    y0: 0,
    y1: 0,
    s: null,
  }));
  const calms = [...document.querySelectorAll('[data-calm]')].map((el) => ({ el, r: null }));

  let W = 0, H = 0, D = 0, f = 1, fw = 0, fh = 0, gw = 0, gh = 0, skyTop = 0;
  let fb, gb, img, gimg;
  let cipherRGB, keyRGB, plainRGB, cipherA = 0.4, plainA = 0.9;

  function colors() {
    const css = getComputedStyle(sky);
    cipherRGB = rgb(css.getPropertyValue('--fx-cipher'));
    keyRGB = rgb(css.getPropertyValue('--fx-key'));
    plainRGB = rgb(css.getPropertyValue('--fx-plain'));
    cipherA = +css.getPropertyValue('--fx-cipher-alpha') || 0.4;
    plainA = +css.getPropertyValue('--fx-plain-alpha') || 0.9;
  }

  function layout() {
    const w = sky.clientWidth, h = sky.clientHeight;
    if (!w || !h) return;
    // A phone's address bar showing and hiding changes the height a little;
    // keep the canvas through that, but never leave it shorter than the sky.
    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    if (w === W && h <= H && H - h < 120 && dpr === D && fb) return;
    W = w;
    H = h;
    D = dpr;
    let k = Math.max(1, Math.round(1.5 * dpr));
    while (Math.ceil((w * dpr) / k) * Math.ceil((h * dpr) / k) > MAX_PIXELS) k++;
    fw = Math.ceil((w * dpr) / k);
    fh = Math.ceil((h * dpr) / k);
    f = dpr / k;
    ink.width = fw;
    ink.height = fh;
    ink.style.width = fw / f + 'px';
    ink.style.height = fh / f + 'px';
    gw = Math.ceil(fw / CW);
    gh = Math.ceil(fh / RH) + 1;
    glow.width = gw;
    glow.height = gh;
    glow.style.width = (gw * CW) / f + 'px';
    glow.style.height = (gh * RH) / f + 'px';
    img = new ImageData(fw, fh);
    gimg = new ImageData(gw, gh);
    fb = new Uint32Array(img.data.buffer);
    gb = new Uint32Array(gimg.data.buffer);
  }

  // Rectangles in world coordinates (framebuffer pixels from the top of the
  // document for a fixed sky, or from the top of the sky otherwise), so that
  // scrolling needs no layout reads.
  function measure() {
    const s = sky.getBoundingClientRect();
    const oy = fixed ? scrollY * f : 0;
    skyTop = s.top + scrollY;
    const rect = (el) => {
      const b = el.getBoundingClientRect();
      return [(b.left - s.left) * f, (b.top - s.top) * f + oy, (b.right - s.left) * f, (b.bottom - s.top) * f + oy];
    };
    for (const sec of sections) {
      const r = rect(sec.el);
      sec.y0 = r[1];
      sec.y1 = r[3];
      sec.s = sec.stage && sec.stage.offsetWidth ? rect(sec.stage) : null;
    }
    for (const c of calms) c.r = rect(c.el);
  }

  // What resolves the field: stages, the pointer, taps and small ambient
  // pops. Each is a function of a world point giving 0 (ciphertext) to 1.
  let cx0 = 0, cy0 = 0, px = 0, py = 0, pointerOn = false;
  const bursts = [];
  let nextPop = 0;

  // The pointer is kept in viewport coordinates and mapped into the world on
  // every frame, so the lens stays under it while the page scrolls.
  function onPointer(ev) {
    cx0 = ev.clientX;
    cy0 = ev.clientY;
    world();
  }
  function world() {
    px = cx0 * f;
    py = fixed ? (cy0 + scrollY) * f : (cy0 - (skyTop - scrollY)) * f;
  }
  if (!still) {
    if (finePointer) {
      addEventListener('pointermove', (ev) => {
        onPointer(ev);
        pointerOn = true;
      }, { passive: true });
      document.addEventListener('pointerleave', () => (pointerOn = false));
      addEventListener('blur', () => (pointerOn = false));
    }
    addEventListener('pointerdown', (ev) => {
      if (ev.button !== 0) return;
      onPointer(ev);
      bursts.push({ kind: 0, x: px, y: py, age: 0, r: 0 });
      if (bursts.length > 6) bursts.shift();
    }, { passive: true });
  }

  let t = still ? 41 : (hash(Date.now() | 0) % 600) / 10;

  function draw(dt) {
    if (!fb) return;
    // Whole framebuffer pixels: a fractional row offset would make every
    // glyph write a fractional index, which a typed array drops.
    const oy = fixed ? Math.round(scrollY * f) : 0;
    if (!fixed && skyTop - scrollY + H < 0) return;
    if (pointerOn) world();

    for (const b of bursts) b.age += dt;
    while (bursts.length && bursts[0].age > (bursts[0].kind ? 3.2 : 1.8)) bursts.shift();
    if (!still && t > nextPop) {
      nextPop = t + 0.7 + Math.random() * 0.9;
      // Somewhere off the text, so it doesn't flicker behind what you read.
      for (let i = 0; i < 6; i++) {
        const x = Math.random() * fw, y = oy + Math.random() * fh;
        if (calms.some((c) => c.r && x > c.r[0] - 40 && x < c.r[2] + 40 && y > c.r[1] - 40 && y < c.r[3] + 40)) continue;
        bursts.push({ kind: 1, x, y, age: 0, r: 26 + Math.random() * 50 });
        break;
      }
      if (bursts.length > 8) bursts.splice(bursts.findIndex((b) => b.kind), 1);
    }

    fb.fill(0);
    gb.fill(0);
    const ci = cipherRGB, ky = keyRGB, pl = plainRGB;
    const r0 = Math.floor(oy / RH), r1 = Math.ceil((oy + fh) / RH);
    const lenses = [];
    const quiet = [];
    for (let R = r0; R <= r1; R++) {
      const wy = R * RH, y = wy - oy, cy = wy + CH / 2;
      // Lenses and calm rectangles touching this row.
      lenses.length = 0;
      quiet.length = 0;
      let sec = null;
      for (const s of sections) {
        if (cy >= s.y0 && cy < s.y1) sec = s;
        if (s.s && cy > s.s[1] && cy < s.s[3]) lenses.push(s.s);
      }
      sec ||= sections[0];
      const staged = lenses.length > 0;
      for (const c of calms) if (c.r && cy > c.r[1] - 24 && cy < c.r[3] + 24) quiet.push(c.r);

      const h = hash(Math.imul(R, 0x9e3779b1) ^ 0x51ed27);
      const wave = (x) => {
        const L = Math.cos(x * 0.021 + cy * 0.013 + t * 0.35) + Math.cos(x * -0.011 + cy * 0.024 - t * 0.27) + Math.cos(x * 0.016 - cy * 0.019 + t * 0.21);
        return 0.5 + L / 6;
      };
      const calm = (x) => {
        let m = 1;
        for (const r of quiet) {
          const d = Math.max(r[0] - x, x - r[2], r[1] - cy, cy - r[3]);
          if (d < 24) m = Math.min(m, d <= 0 ? 0.06 : 0.06 + (0.94 * d) / 24);
        }
        return m;
      };
      const lens = (x) => {
        let v = 0;
        // A stage resolves an ellipse inside its box, slowly breathing.
        for (const s of lenses) {
          const rx = (s[2] - s[0]) * 0.5, ry = (s[3] - s[1]) * 0.5;
          const ex = (x - s[0] - rx) / rx, ey = (cy - s[1] - ry) / ry;
          const d = 1 - Math.sqrt(ex * ex + ey * ey) - 0.06 * Math.sin(t * 0.6 + ey * 3);
          if (d > 0) v = Math.max(v, Math.min(1, d * 4));
        }
        if (pointerOn) {
          const d = Math.hypot(x - px, (cy - py) * 1.1);
          if (d < 64) v = Math.max(v, Math.min(1, (64 - d) / 22));
        }
        for (const b of bursts) {
          const d = Math.hypot(x - b.x, cy - b.y);
          if (b.kind) {
            const a = b.age, r = b.r * Math.min(1, a / 0.5, (3.2 - a) / 0.6);
            if (d < r) v = Math.max(v, Math.min(1, (r - d) / 14));
          } else {
            const r = b.age * 300, fade = 1 - b.age / 1.8;
            const e = 1 - Math.abs(d - r) / 34;
            if (e > 0) v = Math.max(v, e * fade);
          }
        }
        return v;
      };
      const put = (g, gi, x, color) => {
        const base = gi * CH;
        for (let j = 0; j < CH; j++) {
          const yy = y + j;
          if (yy < 0 || yy >= fh) continue;
          const bits = g[base + j];
          if (!bits) continue;
          const row = yy * fw;
          for (let i = 0; i < 6; i++) {
            if (bits & (32 >> i)) {
              const xx = x + i;
              if (xx >= 0 && xx < fw) fb[row + xx] = color;
            }
          }
        }
      };
      const shine = (x, a) => {
        const gx = Math.floor((x + 3) / CW), gy = Math.floor((y + RH / 2) / RH);
        if (gx < 0 || gx >= gw || gy < 0 || gy >= gh) return;
        const i = gy * gw + gx;
        if (a > gb[i] >>> 24) gb[i] = (a << 24) | (ky[2] << 16) | (ky[1] << 8) | ky[0];
      };
      const pack = (c, a) => ((Math.max(0, Math.min(255, a * 255)) << 24) | (c[2] << 16) | (c[1] << 8) | c[0]) >>> 0;

      if (!staged && (h & 255) >= density * 256) {
        // A quiet row: points of a slanted lattice, (u + 3R) mod 7 = 0.
        if ((h >>> 8) % 3) continue;
        for (let u = ((-3 * R) % 7 + 7) % 7; u * CW < fw; u += 7) {
          const x = u * CW, w = wave(x), m = calm(x);
          put(regular, w > 0.62 ? ring : dot, x, pack(ci, cipherA * 0.55 * w * m));
        }
        continue;
      }

      const say = sec.say[(h >>> 8) % sec.say.length];
      const len = say.length, period = len + 4 + ((h >>> 16) & 7);
      const speed = (1.6 + ((h >>> 20) & 15) * 0.5) * ((h >>> 24) & 1 ? 1 : -1);
      const off = Math.round((t * speed + ((h >>> 4) & 1023)) * CW);
      const u0 = Math.floor(off / CW) - 1;
      for (let u = u0, end = u0 + Math.ceil(fw / CW) + 2; u <= end; u++) {
        const m = ((u % period) + period) % period;
        if (m >= len) continue;
        const k = Math.floor(u / period);
        if ((hash(h ^ Math.imul(k, 0x27d4eb2d)) & 3) === 0) continue;
        const x = u * CW - off, cx = x + 3;
        const q = calm(cx);
        const cell = hash(h + Math.imul(u, 0x85ebca6b));
        const v = lens(cx);
        const thr = 0.3 + ((cell >>> 24) / 255) * 0.4;
        if (v > thr + 0.15) {
          const c = say[m];
          if (c === ' ') continue;
          put(bold, at.get(c) ?? dot, x, pack(pl, plainA * q));
          shine(x, (60 * q) | 0);
        } else if (v > thr - 0.15) {
          put(regular, scramble[hash(cell + Math.floor(t * 14)) % scramble.length], x, pack(ky, 0.9 * q));
          shine(x, (110 * q) | 0);
        } else {
          const e = (cell & 31) === 0 ? Math.floor(t * 0.7 + ((cell >>> 8) & 255) / 255) : 0;
          const gi = m === len - 1 && (h >>> 28) & 1 ? pad : cipher[hash(cell + e) & 63];
          put(regular, gi, x, pack(ci, cipherA * (0.45 + 0.75 * wave(cx)) * q));
        }
      }
    }
    ictx.putImageData(img, 0, 0);
    gctx.putImageData(gimg, 0, 0);
  }

  colors();
  layout();
  measure();
  let pending = false;
  const redraw = () => {
    if (pending) return;
    pending = true;
    requestAnimationFrame(() => {
      pending = false;
      draw(0);
    });
  };
  addEventListener('resize', () => {
    layout();
    measure();
    if (still) redraw();
  });
  new ResizeObserver(() => {
    measure();
    if (still) redraw();
  }).observe(document.body);
  document.fonts?.ready.then(() => {
    measure();
    if (still) redraw();
  });
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => {
    colors();
    if (still) redraw();
  });

  if (still) {
    sky.classList.add('still');
    addEventListener('scroll', redraw, { passive: true });
    redraw();
    return;
  }

  let last = performance.now(), smooth = 1 / 60;
  function frame(now) {
    requestAnimationFrame(frame);
    const ms = now - last;
    if (ms > 0 && ms < 14) return; // hold 120 Hz screens to about 60 fps
    last = now;
    // Coarse timers (resistFingerprinting) report 0 for some frames and a big
    // step for the next; averaging them gives the real time per frame.
    smooth = smooth * 0.8 + Math.min(Math.max(ms, 0) / 1000, 1 / 15) * 0.2;
    t += smooth;
    draw(smooth);
  }
  requestAnimationFrame(frame);
}
