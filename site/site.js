// The moving parts of the Siphon site. No libraries, no requests to anyone else.
// The page reads fine without this file; it only adds the pictures that move and the demos.
(() => {
'use strict';

const $ = id => document.getElementById(id);
const still = matchMedia('(prefers-reduced-motion: reduce)');
const clamp = (v, a = 0, b = 1) => Math.min(b, Math.max(a, v));
const lerp = (a, b, k) => a + (b - a) * k;
const smooth = k => { k = clamp(k); return k * k * (3 - 2 * k); };
const motion = { off: false, watch: [] };                                         // the pause button stops everything that moves by itself
const hash = (i, s = 0) => { const x = Math.sin(i * 127.1 + s * 311.7 + 7.3) * 43758.5453; return x - Math.floor(x); };

// The film's made-up videos: picture, title, size, length.
const VIDEOS = [
  ['surf', 'Inside the Wave', '664 MB', '12:08'], ['neon', 'Night Walk Through the Neon Quarter', '412 MB', '34:51'],
  ['aurora', 'Northern Lights in Real Time', '430 MB', '28:16'], ['fox', 'Arctic Fox Hunting in Deep Snow', '358 MB', '9:42'],
  ['hummingbird', 'Hummingbird at 1000 Frames a Second', '327 MB', '6:20'], ['volcano', 'A Night at the Volcano', '1.1 GB', '52:03'],
  ['ramen', 'Midnight Ramen, No Talking', '286 MB', '14:37'], ['astronaut', 'Red Planet: A Short Film', '1.2 GB', '18:55'],
  ['coast', 'The Coast Road From Above', '640 MB', '21:10'], ['jellyfish', 'Jellyfish, 4 Hours, No Music', '3.2 GB', '4:00:00'],
  ['skate', 'One Bowl, One Evening', '174 MB', '4:48'], ['monster', 'I Made a Fluffy Guy in 3D', '143 MB', '8:31'],
  ['canyon', 'Inside the Slot Canyon', '467 MB', '16:09'], ['concert', 'Full Concert, Front to Back', '2.4 GB', '1:47:22'],
  ['whale', 'Swimming Next to a Giant', '892 MB', '24:40'], ['car', 'Old Car, Empty Pass, First Light', '518 MB', '19:27'],
  ['lantern', 'Ten Thousand Lanterns', '391 MB', '11:54'], ['forest', 'Fog Comes In | Forest Sounds', '1.4 GB', '1:02:15'],
  ['climber', 'No Rope, Long Way Down', '805 MB', '31:06'], ['balloons', 'Above the Clouds by Balloon', '733 MB', '22:48'],
  ['cat', 'My Cat Listens to Jazz', '96 MB', '3:12'], ['planet', 'What the Rings Really Look Like', '556 MB', '15:33'],
  ['dunes', 'Crossing the Dunes at First Light', '978 MB', '26:59'], ['espresso', 'The Perfect Espresso, Slowly', '205 MB', '5:41'],
  ['vinyl', 'Side A, the Whole Record', '118 MB', '23:07'],
];
const src = n => `img/wall/${n}.webp`;

/* ================= first screen: the siphon ================= */
{
  const hero = $('top'), cv = $('flow'), cx = cv.getContext('2d'), app = $('app'), rows = $('rows'), sum = $('appSum'), text = hero.querySelector('.hero-text');
  const SW = 480, SH = 270, STRIPS = 16, START = 40;
  const sprites = VIDEOS.map(() => null);                                         // same order as VIDEOS; a picture that is missing is left out
  let W = 0, H = 0, dpr = 1, G = null, glass = null, back = null, shadow = null;
  let t = 0, last = 0, run = false, seen = true, landed = START, opened = 0, raf = 0;

  // Rounded pictures, ready to be cut into strips.
  const rounded = (w, h, r, paint) => { const c = document.createElement('canvas'); c.width = w; c.height = h; const x = c.getContext('2d'); x.beginPath(); x.roundRect(1, 1, w - 2, h - 2, r); x.clip(); paint(x); return c; };
  const load = (n, i) => new Promise(ok => { const im = new Image(); im.onload = () => { sprites[i] = rounded(SW, SH, 34, x => x.drawImage(im, 0, 0, SW, SH)); ok(); late(); }; im.onerror = ok; im.src = src(n); setTimeout(ok, 4000); });

  // Where everything sits: the tube is an arch over the headline, its outlet over the app's first row.
  function measure() {
    const r = hero.getBoundingClientRect(), a = app.getBoundingClientRect(), th = rows.querySelector('.thumb').getBoundingClientRect(), tx = text.getBoundingClientRect();
    W = r.width; H = r.height; const wide = matchMedia('(min-width: 1081px)').matches, small = W < 720;
    const slot = { x: th.left - r.left + th.width / 2, y: a.top - r.top + app.clientTop + rows.offsetTop + rows.firstElementChild.offsetHeight / 2, w: th.width, h: th.height };
    const T = wide ? clamp(W * .05, 54, 84) : small ? 44 : 58, top = a.top - r.top;
    const xl = wide ? tx.left - r.left - 76 : small ? Math.max(50, W * .15) : W * .17, xr = slot.x, yE = top - (small ? 20 : 26);
    const yt = wide ? Math.max(112 + T / 2, (tx.top - r.top) - T / 2 - 36) : tx.bottom - r.top + (small ? 34 : 40) + T / 2;
    const R = Math.min(wide ? 130 : 86, (xr - xl) / 2, yE - yt - 10), yl = wide ? Math.min(H * .53, yE - 60) : lerp(yt + R, yE, .55);
    const up = yl - yt - R, arc = Math.PI * R / 2, over = Math.max(0, xr - xl - 2 * R), down = yE - yt - R;
    G = { wide, small, T, xl, xr, yt, yl, yE, R, up, arc, over, down, len: up + 2 * arc + over + down, slot, inner: T * .76, app: [a.left - r.left, top, a.width, a.height, 13] };
    G.L = G.inner * 16 / 9; G.v = wide ? 165 : 105; G.dt = G.L * 1.26 / G.v;
    G.fall = (G.L + 14) / G.v; G.settle = .55;                                    // seconds from the outlet to the list
    dpr = Math.min(devicePixelRatio || 1, W > 1500 ? 1.5 : 2); cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr);
    G.floor = tx.bottom - r.top; G.grow = wide ? Math.max(230, G.floor - yl + 90) : 230; leads.clear(); tube();
  }

  // The way through the tube, s pixels past its mouth: x, y, direction.
  function along(s) {
    const g = G; if (s < g.up) return [g.xl, g.yl - s, -Math.PI / 2]; s -= g.up;
    if (s < g.arc) { const a = s / g.R; return [g.xl + g.R - g.R * Math.cos(a), g.yt + g.R - g.R * Math.sin(a), a - Math.PI / 2]; } s -= g.arc;
    if (s < g.over) return [g.xl + g.R + s, g.yt, 0]; s -= g.over;
    if (s < g.arc) { const a = s / g.R; return [g.xr - g.R + g.R * Math.sin(a), g.yt + g.R - g.R * Math.cos(a), a]; } s -= g.arc;
    return [g.xr, g.yt + g.R + s, Math.PI / 2];
  }

  // The way of picture i from where it lies to the mouth, measured backwards from the mouth.
  const leads = new Map();
  function lead(i) {
    let l = leads.get(i); if (l) return l; const g = G;
    // (some lie further to the right, but only where there is room for them under the words)
    const Wi = Math.min(W, 1800), room = g.wide && H - g.floor > 170, reach = g.xl + (room ? Wi * .25 : g.wide ? 16 : 44), h = hash(i, 1), x0 = lerp(Math.max(-g.L * .3, g.xl - 560), reach, room ? h ** 1.35 : h), side = clamp((x0 - g.xl) / Wi / .22), big = lerp(1.5, g.wide ? lerp(2.5, 1.8, side) : 2, hash(i, 4));
    const y0 = Math.max(lerp(g.yl + (g.wide ? 130 : 70), H + (g.wide ? 46 : -40), hash(i, 2) ** .8), side > .05 && room ? g.floor + 34 + g.inner * big * (H > 900 ? 1.25 : .95) : 0);
    // they lie as they fell, but already turned a little towards the mouth
    const to = Math.atan2(lerp(g.yl + 60, y0 - 90, side) - y0, g.xl - x0), tilt = lerp(-.1, to < 0 ? to : -Math.PI / 2, lerp(.35, .9, clamp((x0 + 40) / g.xl))) + lerp(-.3, .3, hash(i, 3));
    const d = Math.hypot(g.xl - x0, g.yl - y0), p = [[x0, y0], [x0 + Math.cos(tilt) * d * .36, y0 + Math.sin(tilt) * d * .36], [g.xl - (g.wide ? 100 : 26) * Math.sqrt(side), lerp(g.yl + Math.min(d, 640) * .5, y0 + 30, Math.sqrt(side))], [g.xl, g.yl]], N = 48, pts = [];
    for (let k = 0; k <= N; k++) { const u = 1 - k / N, a = (1 - u) ** 3, b = 3 * u * (1 - u) ** 2, c = 3 * u * u * (1 - u), e = u ** 3; pts.push([a * p[0][0] + b * p[1][0] + c * p[2][0] + e * p[3][0], a * p[0][1] + b * p[1][1] + c * p[2][1] + e * p[3][1]]); }
    let len = 0; const at = [0]; for (let k = 1; k <= N; k++) { len += Math.hypot(pts[k][0] - pts[k - 1][0], pts[k][1] - pts[k - 1][1]); at.push(len); }
    l = { pts, at, len, tilt, big }; leads.set(i, l); if (leads.size > 60) leads.delete(leads.keys().next().value); return l;
  }
  function before(l, d) {                                                        // d pixels before the mouth
    if (d >= l.len) { const e = l.pts[l.pts.length - 1], m = d - l.len; return [e[0] - Math.cos(l.tilt) * m, e[1] - Math.sin(l.tilt) * m, l.tilt]; }
    let k = 1; while (l.at[k] < d) k++; const a = l.pts[k - 1], b = l.pts[k], q = (d - l.at[k - 1]) / (l.at[k] - l.at[k - 1] || 1);
    return [lerp(a[0], b[0], q), lerp(a[1], b[1], q), Math.atan2(a[1] - b[1], a[0] - b[0])];
  }

  const put = (img, u, du, x, y, a, len, wid) => { const c = Math.cos(a) * dpr, s = Math.sin(a) * dpr; cx.setTransform(c, s, -s, c, x * dpr, y * dpr); const a0 = Math.max(0, u), a1 = Math.min(1, u + du); cx.drawImage(img, a0 * img.width, 0, (a1 - a0) * img.width, img.height, -len / 2 + (a0 - u) / du * len, -wid / 2, len * (a1 - a0) / du, wid); };

  // Picture i, tau seconds after its front edge passed the mouth.
  function picture(i, tau) {
    const img = sprites[i % sprites.length]; if (!img) return; const g = G, l = lead(i), out = g.len / g.v;
    let s = tau < 0 ? -l.len * (1 - Math.exp(tau * g.v / l.len)) : tau * g.v, grown = 1, land = 0;
    if (tau < 0) { grown = 1 - (1 - clamp((tau + g.wait) / .55)) ** 3; s -= g.L * l.big * (1 - grown) / 2; }      // new ones grow out of the paper
    if (tau > out + g.fall) { land = (tau - out - g.fall) / g.settle; s = (out + g.fall) * g.v + 40 * smooth(land); }
    if (grown < .04 || land >= 1) return;
    const size = d => d >= 0 ? 1 : lerp(1, l.big, smooth(-d / g.grow)) * grown, pose = d => d >= 0 ? along(d) : before(l, -d);
    const bob = tau < 0 ? Math.sin(t * .9 + i * 2.1) * 4 * smooth(-s / 200) : 0;
    if (s < -4) {                                                                // its shadow on the paper
      const k = size(s), m = pose(s - g.L * k / 2), q = 1.34, deep = smooth(-s / 160);
      cx.globalAlpha = deep * .5; put(shadow, 0, 1, m[0] + 8 * k, m[1] + 16 * k + bob, m[2], g.L * k * q, g.inner * k * 1.6); cx.globalAlpha = 1;
    }
    const a = pose(s), z = pose(s - g.L);
    if (s - g.L >= 0 && !land && a[2] === z[2]) { const m = pose(s - g.L / 2); put(img, 0, 1, m[0], m[1], m[2], g.L, g.inner); return; }
    let d = s, turn = a[2]; const n = s < 40 || land ? 40 : STRIPS;                 // finer while it is large, or turning
    for (let k = 0; k < n; k++) {
      const z = size(d), ds = g.L / n * z, p = pose(d - ds / 2); d -= ds;
      let x = p[0], y = p[1] + bob, an = p[2], len = ds, wid = g.inner * z;
      if (land) { const e = smooth(land * 1.5 - .5 * k / n), f = (n - k - .5) / n - .5; x = lerp(x, g.slot.x + f * g.slot.w, e); y = lerp(y, g.slot.y, e); an = lerp(an, 0, e); len = lerp(len, g.slot.w / n, e); wid = lerp(wid, g.slot.h, e); }
      const more = 1 + (1.2 + Math.abs(an - turn) * wid * .62) / len; turn = an;                  // wider where it bends, so no gaps open
      put(img, 1 - (k + .5) / n - .5 * more / n, more / n, x, y, an, len * more, wid);
    }
  }

  // Glass, drawn once: what is behind the pictures, and what shines in front of them.
  function tube() {
    const g = G, make = () => { const c = document.createElement('canvas'); c.width = cv.width; c.height = cv.height; const x = c.getContext('2d'); x.scale(dpr, dpr); x.lineCap = 'butt'; return [c, x]; };
    const way = (x, o = 0) => { const R = Math.max(1, g.R + o); x.beginPath(); x.moveTo(g.xl - o, g.yl); x.lineTo(g.xl - o, g.yt + g.R); x.arc(g.xl + g.R, g.yt + g.R, R, Math.PI, -Math.PI / 2); x.lineTo(g.xr - g.R, g.yt - o); x.arc(g.xr - g.R, g.yt + g.R, R, -Math.PI / 2, 0); x.lineTo(g.xr + o, g.yE); };
    let x; [back, x] = make();
    x.save(); x.shadowColor = 'rgb(70 34 14 / 30%)'; x.shadowBlur = 34 * dpr; x.shadowOffsetX = 14 * dpr; x.shadowOffsetY = 26 * dpr; way(x); x.lineWidth = g.T - 6; x.strokeStyle = '#000'; x.stroke(); x.restore();
    x.globalCompositeOperation = 'destination-out'; way(x); x.lineWidth = g.T; x.stroke(); x.globalCompositeOperation = 'source-over';
    way(x); x.lineWidth = g.T; x.strokeStyle = '#e4ded8'; x.stroke(); way(x, -g.T * .06); x.lineWidth = g.T * .74; x.strokeStyle = '#efebe7'; x.stroke(); way(x, -g.T * .1); x.lineWidth = g.T * .4; x.strokeStyle = '#f7f5f2'; x.stroke();

    [glass, x] = make();
    way(x); x.lineWidth = g.T; x.strokeStyle = 'rgb(58 32 20 / 62%)'; x.stroke();
    x.globalCompositeOperation = 'destination-out'; x.strokeStyle = '#000';
    const cuts = 14; for (let k = 1; k <= cuts; k++) { way(x); x.lineWidth = g.T * (1 - .34 * Math.pow(k / cuts, 1.4)) - 1.5; x.globalAlpha = .26; x.stroke(); }
    way(x); x.globalAlpha = 1; x.lineWidth = g.T * .64; x.stroke(); x.globalCompositeOperation = 'source-over';
    const shine = (o, w, from, to, al) => { const l = x.createLinearGradient(g.xl, 0, g.xr, 0), f = v => `rgb(255 255 255 / ${v})`; l.addColorStop(0, f(from)); l.addColorStop(.62, f(from)); l.addColorStop(1, f(to)); for (const [m, a] of [[2.6, .16], [1.7, .22], [1, .6]]) { way(x, o); x.globalAlpha = al * a; x.lineWidth = w * m; x.strokeStyle = l; x.stroke(); } x.globalAlpha = 1; };
    shine(g.T * .29, g.T * .085, 1, 0, 1.25); shine(-g.T * .29, g.T * .085, 0, 1, 1.25); shine(-g.T * .33, g.T * .03, .9, 0, .9); shine(g.T * .35, g.T * .03, 0, .9, .8);
    // copper collars at both ends
    for (const [cxx, y] of [[g.xl, g.yl], [g.xr, g.yE]]) {
      const w = g.T + g.T * .22, h = g.T * .3, l = x.createLinearGradient(cxx - w / 2, 0, cxx + w / 2, 0);
      [[0, '#8a4a2c'], [.16, '#d89a77'], [.3, '#ffdcc4'], [.42, '#dd9f7b'], [.8, '#b26a46'], [1, '#6f3a22']].forEach(([a, c]) => l.addColorStop(a, c));
      x.save(); x.shadowColor = 'rgb(50 20 6 / 40%)'; x.shadowBlur = 10 * dpr; x.shadowOffsetY = 5 * dpr; x.fillStyle = l; x.beginPath(); x.roundRect(cxx - w / 2, y - h * .72, w, h, h * .28); x.fill(); x.restore();
      x.fillStyle = 'rgb(60 24 8 / 28%)'; x.fillRect(cxx - w / 2, y - h * .72 + h * .62, w, 1.4);
    }
  }

  /* the list in the app window */
  const live = [];                                                                // rows still downloading
  function row(i, state) {
    const v = VIDEOS[i % VIDEOS.length], el = document.createElement('div'); el.className = 'row' + (state ? ' ' + state : '');
    el.innerHTML = `<span class="thumb"><img src="${src(v[0])}" alt=""></span><div class="row-text"><div class="row-title">${v[1]}</div><div class="row-sub"></div><div class="track"><i></i></div></div>`;
    el.sub = el.querySelector('.row-sub'); el.fill = el.querySelector('i'); el.v = v; el.i = i; return el;
  }
  const say = () => { sum.textContent = `3 running · ${Math.max(0, landed - 3)} done`; };
  const finish = el => { el.classList.add('done'); el.sub.textContent = `1080p MP4 · ${el.v[2]}`; };
  function progress(el) {
    const age = t - el.born, of = 3 * G.dt, k = clamp(age / of), speed = 8 + 9 * hash(el.i, 6);
    el.fill.style.transform = `scaleX(${.02 + .98 * k})`; el.sub.textContent = `1080p MP4 · ${speed.toFixed(1)} MB/s · ${Math.ceil((1 - k) * 9)}s left`;
    if (k >= 1) finish(el); return k < 1;
  }
  function open(i) {                                                             // room at the top for the next picture
    const el = row(i, 'empty'); rows.prepend(el); while (rows.children.length > 8) rows.lastElementChild.remove();
    if (!still.matches && rows.animate) rows.animate([{ transform: `translateY(-${el.offsetHeight}px)` }, { transform: 'none' }], { duration: 420, easing: 'cubic-bezier(.2,.8,.2,1)' });
    opened = i;
  }
  function arrive(i) { const el = [...rows.children].find(e => e.i === i); if (el) { el.classList.remove('empty'); el.born = t; live.push(el); } landed = i; say(); }

  function draw() {
    cx.setTransform(1, 0, 0, 1, 0, 0); cx.globalAlpha = 1; cx.clearRect(0, 0, cv.width, cv.height); cx.drawImage(back, 0, 0);
    const g = G, end = g.len / g.v + g.fall + g.settle, first = Math.floor((t - end) / g.dt), lastI = Math.ceil((t + g.wait) / g.dt); cx.imageSmoothingQuality = 'medium';
    let i = lastI; const all = until => { for (; i >= Math.max(1, first) && t - i * g.dt < until; i--) picture(i, t - i * g.dt); };
    // on small screens the pile reaches the app window: draw it first, then cut the window out, so it lies behind
    if (!g.wide) { all(g.L / g.v); cx.setTransform(dpr, 0, 0, dpr, 0, 0); cx.globalCompositeOperation = 'destination-out'; cx.beginPath(); cx.roundRect(...g.app); cx.fill(); cx.globalCompositeOperation = 'source-over'; }
    all(1e9);
    cx.setTransform(1, 0, 0, 1, 0, 0); cx.drawImage(glass, 0, 0);
  }
  function list() {
    const g = G, end = g.len / g.v + g.fall, o = Math.floor((t - end + .1) / g.dt), a = Math.floor((t - end - g.settle) / g.dt);
    while (opened < o) open(opened + 1); while (landed < a) arrive(landed + 1);
    for (let k = live.length - 1; k >= 0; k--) if (!progress(live[k])) live.splice(k, 1);
  }
  function frame(now) { raf = 0; if (!run) return; const d = Math.min(.05, (now - last) / 1000 || 0); last = now; t += d; list(); draw(); raf = requestAnimationFrame(frame); }
  function go() { const want = ready && seen && !motion.off && !still.matches && !document.hidden; if (want && !raf) { run = true; last = performance.now(); raf = requestAnimationFrame(frame); } if (!want) { run = false; cancelAnimationFrame(raf); raf = 0; } }

  // Set the scene for moment t: a list that is already going.
  function set() {
    G.wait = 8.5; const end = G.len / G.v + G.fall; rows.replaceChildren(); live.length = 0;
    landed = opened = START; t = START * G.dt + end + G.settle + .32 * G.dt;
    for (let k = 0; k < 8; k++) { const el = row(START - k); rows.append(el); el.born = t - (k + .32) * G.dt; if (progress(el)) live.push(el); } say();
  }
  let ready = false, wait = 0;
  for (let k = 0; k < 8; k++) rows.append(row(START - k, 'done')); [...rows.children].forEach(finish); say();
  const again = () => { const keep = G && G.dt, age = keep ? t / G.dt : 0; measure(); G.wait = 8.5; if (keep) { set(); } draw(); };
  let waited = false;
  const late = () => { if (!waited) return; if (!ready) begin(); else if (!raf) draw(); };                          // a picture that took longer than the others
  function begin() {
    if (!sprites.some(Boolean)) return;
    shadow = document.createElement('canvas'); shadow.width = 160; shadow.height = 110; const x = shadow.getContext('2d'); x.shadowColor = 'rgb(60 28 10)'; x.shadowBlur = 20; x.shadowOffsetX = 400; x.fillStyle = '#000'; x.beginPath(); x.roundRect(-400 + 22, 22, 116, 66, 10); x.fill();
    measure(); set(); draw(); ready = true; go();
    new ResizeObserver(() => { clearTimeout(wait); wait = setTimeout(() => { const r = hero.getBoundingClientRect(); if (Math.abs(r.width - W) > .5 || Math.abs(r.height - H) > .5) again(); }, 60); }).observe(hero);
  }
  Promise.all([...VIDEOS.map((v, i) => load(v[0], i)), document.fonts ? document.fonts.ready : 0]).then(() => { waited = true; begin(); });
  new IntersectionObserver(e => { seen = e[0].isIntersecting; go(); }).observe(hero);
  document.addEventListener('visibilitychange', go); still.addEventListener('change', go);
  motion.watch.push(go); $('pause').onclick = e => { motion.off = !motion.off; e.currentTarget.setAttribute('aria-pressed', motion.off); motion.watch.forEach(f => f()); };
}

/* ================= the film ================= */
{
  const v = $('video'), box = $('player'), play = $('play');
  // Phones get the film that was made for them, unless it is already playing.
  if (matchMedia('(max-width: 720px) and (orientation: portrait)').matches) { box.classList.add('tall'); v.poster = 'film/cover-tall.webp'; v.src = 'film/siphon-film-tall.mp4'; }
  const offer = words => { v.controls = false; play.hidden = false; play.querySelector('span').textContent = words; };
  play.onclick = () => {
    if (v.error) v.load(); play.hidden = true; v.controls = true; v.focus({ preventScroll: true }); v.play().catch(() => {});
    const r = box.getBoundingClientRect(); if (r.top < 84 || r.bottom > innerHeight) box.scrollIntoView({ block: 'center' });
  };
  v.onplay = () => { play.hidden = true; v.controls = true; };
  v.onerror = () => offer('Try again');
  v.onended = () => { if (document.fullscreenElement) document.exitFullscreen(); offer('Play again'); v.load(); };
}

/* ================= links ================= */
$('links').innerHTML = ['https://www.youtube.com/watch?v=…', 'https://www.instagram.com/reel/…', 'https://www.tiktok.com/@slowfood/video/…', 'https://vimeo.com/…', 'https://www.reddit.com/r/aerial/comments/…', 'https://soundcloud.com/side-a/whole-record', 'https://www.twitch.tv/videos/…'].map(s => `<li>${s}</li>`).join('');

/* ================= a channel to tick ================= */
{
  const wall = $('wall'), add = $('add'), note = $('wallNote'), hello = note.textContent, first = new Set([1, 4, 9, 14, 15]);
  wall.innerHTML = VIDEOS.slice(0, 24).map(([n, name, , len], i) => `<label title="${name}"><input type="checkbox" id="w${i}" aria-label="${name}"${first.has(i) ? ' checked' : ''}><img src="${src(n)}" alt="" loading="lazy" width="480" height="270"><time>${len}</time></label>`).join('');
  const boxes = [...wall.querySelectorAll('input')], picked = () => boxes.filter(b => b.checked);
  let busy = false, ticking = [], goal = null, told = 0;
  const count = () => { clearTimeout(told); const n = picked().length; add.textContent = n ? `Add ${n}` : 'Add'; add.setAttribute('aria-disabled', !n || busy); };
  const stop = () => { ticking.forEach(clearTimeout); ticking = []; };
  const every = on => {                                                          // one after the other, so you see them tick
    if (busy) return; stop(); goal = on; const list = boxes.filter(b => b.checked !== on), end = list.length - 1;
    if (still.matches) list.forEach(b => { b.checked = on; }); else ticking = list.map((b, k) => setTimeout(() => { b.checked = on; if (k === end) ticking = []; count(); }, k * 14)); count();
  };
  wall.onchange = count; $('all').onclick = () => every(true); $('none').onclick = () => every(false);
  add.onclick = async () => {
    if (busy) return; if (ticking.length) { stop(); boxes.forEach(b => { b.checked = goal; }); }
    const list = picked(), n = list.length; if (!n) return count(); busy = true; count(); const to = add.getBoundingClientRect(), jobs = [];
    if (!still.matches) list.forEach((b, k) => { const el = b.parentElement, r = el.getBoundingClientRect(), dx = to.left + to.width / 2 - r.left - r.width / 2, dy = to.top + to.height / 2 - r.top - r.height / 2; el.style.zIndex = 4;
      jobs.push(el.animate([{ transform: 'none' }, { transform: `translate(${dx * .25}px, ${dy * .1 - 30}px) rotate(${dx > 0 ? 8 : -8}deg) scale(.8)`, offset: .4 }, { transform: `translate(${dx}px, ${dy}px) rotate(${dx > 0 ? 40 : -40}deg) scale(.04)`, opacity: .6 }], { duration: 640, delay: k * 34, easing: 'cubic-bezier(.5,0,.8,.4)', fill: 'forwards' })); });
    await Promise.all(jobs.map(j => j.finished.catch(() => {})));
    note.textContent = `Added ${n} ${n === 1 ? 'video' : 'videos'} as 1080p MP4. In Siphon, ${n === 1 ? 'it' : 'they'} would be downloading now.`;
    list.forEach(b => { b.checked = false; });
    await new Promise(ok => setTimeout(ok, still.matches ? 0 : 500));
    jobs.forEach((j, k) => { const el = list[k].parentElement; j.cancel(); el.style.zIndex = ''; el.animate([{ opacity: 0, transform: 'scale(.9)' }, { opacity: 1, transform: 'none' }], { duration: 320, delay: k * 14, fill: 'backwards' }); });
    busy = false; count(); add.textContent = `Added ${n}`; told = setTimeout(count, 3000);
  };
  wall.addEventListener('change', () => { if (note.textContent !== hello && picked().length) note.textContent = hello; }); count();
}

/* ================= one video, any quality ================= */
{
  const cv = $('pic'), cx = cv.getContext('2d'), im = new Image(), tiny = document.createElement('canvas'), tx = tiny.getContext('2d');
  const Q = [['360p', 34], ['480p', 52], ['720p', 84], ['1080p', 150], ['1440p', 280], ['4K', 620], ['8K', 1344], ['Audio', 60], ['Thumbnail', 1344]], F = { video: ['MP4', 'MKV', 'WebM'], Audio: ['MP3', 'M4A'], Thumbnail: ['JPG'] };
  let q = '720p', f = 'MP4', cols = 84, dark = 0, raf = 0;
  const kind = () => F[q] ? q : 'video';
  function paint() {
    if (!im.naturalWidth) return; const W = cv.width, H = cv.height, w = Math.max(8, Math.round(cols)), h = Math.max(5, Math.round(w * H / W));
    cx.globalAlpha = 1; if (w >= 1300) { cx.imageSmoothingEnabled = true; cx.drawImage(im, 0, 0, W, H); } else {
      // halve step by step, so every block is the true average of what it covers
      let s = im, sw = im.naturalWidth, sh = im.naturalHeight; tiny.width = W; tiny.height = H; tx.imageSmoothingQuality = 'high';
      while (sw > w * 2) { const a = Math.max(w, sw >> 1), b = Math.max(h, sh >> 1); tx.drawImage(s, 0, 0, sw, sh, 0, 0, a, b); s = tiny; sw = a; sh = b; }
      tx.drawImage(s, 0, 0, sw, sh, 0, 0, w, h); cx.imageSmoothingEnabled = false; cx.drawImage(tiny, 0, 0, w, h, 0, 0, W, H);
    }
    if (dark > .01) {
      cx.fillStyle = `rgb(14 9 7 / ${dark * .84})`; cx.fillRect(0, 0, W, H); cx.fillStyle = '#e6ab88'; const n = 72, step = W / n;
      for (let i = 0; i < n; i++) { const a = (.18 + .82 * Math.abs(Math.sin(i * .37) * Math.sin(i * .113 + .6)) * (.55 + .45 * hash(i, 9))) * Math.sin(Math.PI * (i + .5) / n) ** .5, b = H * .52 * a * dark; cx.globalAlpha = dark; cx.beginPath(); cx.roundRect(i * step + step * .22, H * .44 - b / 2, step * .56, Math.max(4, b), step * .28); cx.fill(); } cx.globalAlpha = 1;
    }
  }
  function move() {
    cancelAnimationFrame(raf); const a = cols, b = Q.find(x => x[0] === q)[1], d0 = dark, d1 = q === 'Audio' ? 1 : 0, s = performance.now(), T = still.matches ? 1 : 460;
    const step = now => { const k = clamp((now - s) / T), e = 1 - (1 - k) ** 3; cols = Math.exp(lerp(Math.log(a), Math.log(b), e)); if (k === 1) cols = b; dark = lerp(d0, d1, e); paint(); if (k < 1) raf = requestAnimationFrame(step); }; raf = requestAnimationFrame(step);
  }
  const press = (box, list, now, pick) => { if (box.dataset.for !== list.join()) { box.dataset.for = list.join(); box.innerHTML = list.map(x => `<button type="button">${x}</button>`).join(''); } for (const b of box.children) { b.setAttribute('aria-pressed', b.textContent === now); b.onclick = () => pick(b.textContent); } };
  function show() {
    press($('quality'), Q.map(x => x[0]), q, x => { q = x; if (!F[kind()].includes(f)) f = F[kind()][0]; show(); move(); });
    press($('format'), F[kind()], f, x => { f = x; show(); });
    $('picLabel').textContent = q === 'Audio' ? f : q === 'Thumbnail' ? 'JPG' : q; $('picked').textContent = q === 'Thumbnail' ? 'Just the thumbnail, as JPG' : q === 'Audio' ? `Just the sound, as ${f}` : `${q} ${f}`;
    document.querySelector('.hint').hidden = kind() !== 'video';
  }
  im.onload = paint; im.src = 'img/hummingbird.webp'; show();
}

/* ================= 1,000+ in dots ================= */
{
  const cv = $('dots'), cx = cv.getContext('2d'), word = $('count'), mouse = { x: -1e4, y: -1e4 }; let P = [], W = 0, H = 0, dpr = 1, raf = 0, seen = false, hot = 0;
  const TONES = ['#b9552f', '#cf6b42', '#dd8259', '#e89a73', '#f4b795', '#ffd9c0'];
  function build() {
    const w = cv.clientWidth; if (!w || w === W) return; W = w; H = cv.clientHeight; dpr = Math.min(devicePixelRatio || 1, 2); cv.width = W * dpr; cv.height = H * dpr;
    const c = document.createElement('canvas'); c.width = W; c.height = H; const x = c.getContext('2d', { willReadFrequently: true }); let fs = H; x.font = `800 ${fs}px Inter, sans-serif`; fs *= Math.min(W * .93 / x.measureText('1,000+').width, 1.12); x.font = `800 ${fs}px Inter, sans-serif`; x.textAlign = 'center'; x.fillText('1,000+', W / 2, H * .47 + fs * .36);
    const d = x.getImageData(0, 0, W, H).data, step = Math.max(3, W / 300); P = [];
    for (let y = 0, r = 0; y < H; y += step * .87, r++) for (let u = r % 2 ? step / 2 : 0; u < W; u += step) if (d[((y | 0) * W + (u | 0)) * 4 + 3] > 120) { const i = P.length, a = hash(i, 1) * 6.283, m = step * .5 * hash(i, 2), px = u + Math.cos(a) * m, py = y + Math.sin(a) * m; P.push({ x: px, y: py, hx: px, hy: py, vx: 0, vy: 0, r: step * lerp(.3, .62, hash(i, 3)), c: TONES[Math.min(5, Math.floor(lerp(0, 4.4, y / H) + hash(i, 4) * 2.2))], p: hash(i, 5) * 6.283 }); }
    P.sort((a, b) => a.c < b.c ? -1 : 1); paint(0);
  }
  function paint(time) {
    cx.setTransform(dpr, 0, 0, dpr, 0, 0); cx.clearRect(0, 0, W, H); let c = '';
    for (const p of P) { const r = p.r * (1 + .28 * Math.sin(time / 700 + p.p)); if (p.c !== c) { if (c) cx.fill(); c = p.c; cx.fillStyle = c; cx.beginPath(); } cx.moveTo(p.x + r, p.y); cx.arc(p.x, p.y, r, 0, 6.283); } if (c) cx.fill();
  }
  function frame(now) {
    raf = 0; const R = Math.max(50, W * .075);
    for (const p of P) { const dx = p.x - mouse.x, dy = p.y - mouse.y, d = dx * dx + dy * dy; if (d < R * R) { const m = Math.sqrt(d) || 1, f = (1 - m / R) * 2.6; p.vx += dx / m * f; p.vy += dy / m * f; } p.vx = (p.vx + (p.hx - p.x) * .035) * .86; p.vy = (p.vy + (p.hy - p.y) * .035) * .86; p.x += p.vx; p.y += p.vy; }
    paint(now); go();
  }
  const go = () => { if (seen && !motion.off && !still.matches && !document.hidden && !raf) raf = requestAnimationFrame(frame); }; motion.watch.push(go);
  const start = () => { word.classList.add('drawn'); build(); if (!P.length) { word.classList.remove('drawn'); return; } new ResizeObserver(() => build()).observe(cv); new IntersectionObserver(e => { seen = e[0].isIntersecting; go(); }).observe(cv); };
  (document.fonts ? document.fonts.load('800 100px Inter', '1,000+') : Promise.resolve()).then(start, start);
  cv.addEventListener('pointermove', e => { const r = cv.getBoundingClientRect(); mouse.x = e.clientX - r.left; mouse.y = e.clientY - r.top; }); cv.addEventListener('pointerleave', () => { mouse.x = mouse.y = -1e4; });
  document.addEventListener('visibilitychange', go);
  $('names').innerHTML = ['YouTube', 'Instagram', 'TikTok', 'X', 'Facebook', 'Reddit', 'Vimeo', 'Twitch', 'SoundCloud', 'Dailymotion', 'Bandcamp', 'Rumble', 'Bilibili', 'TED', 'Streamable', 'Tumblr', 'Mixcloud', 'Pinterest', 'Imgur', 'Kick', 'Bluesky', 'Coub', 'Loom', 'Flickr', 'Newgrounds', '9GAG', 'LinkedIn', 'Weibo', 'Niconico', 'BBC', 'CNN', 'Bloomberg', 'Audiomack', 'Khan Academy', 'Internet Archive', 'and many more.'].map(s => `<li>${s}</li>`).join('');
}

/* ================= downloading ================= */
{
  // After a click on a download button, go to what Windows will ask next.
  const started = $('started');
  for (const a of document.querySelectorAll('[data-get]')) a.addEventListener('click', () => { started.textContent = 'Your download is starting. Here is what comes next.'; setTimeout(() => { started.scrollIntoView(); started.focus({ preventScroll: true }); }, 350); });
  const windows = /Windows/i.test(navigator.userAgent);
  if (!windows) {
    // A phone or a Mac cannot run Siphon: offer to send the page along instead of a file that will not open.
    const b = $('share'), page = { title: 'Siphon', text: 'Siphon: download videos in bulk, for Windows', url: location.href.split('#')[0] };
    b.hidden = false; document.querySelector('.hero [data-get]').hidden = true; $('fine').textContent = 'Free and open source. Siphon runs on Windows 10 and 11, not on this device.';
    b.onclick = async () => { try { if (navigator.share) await navigator.share(page); else { await navigator.clipboard.writeText(page.url); b.textContent = 'Link copied'; } } catch { /* they changed their mind */ } };
  }
}
})();
