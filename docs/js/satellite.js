// Satellite mode: NOAA's own pictures from the GOES satellites, over the whole screen.
//
// The pictures come straight from NOAA's STAR image service, newest scan first.
// They are asked for by region name; which region fits a place, and where in the
// picture that place is, is worked out here (data/satellite.json holds each
// region's edges as the satellite's scan angles).

import * as U from './units.js';

const CDN = 'https://cdn.star.nesdis.noaa.gov';
const FRAMES = 12;
/** NOAA's caption strip under a picture: 22 to 28 pixels at the sizes used here. */
const CAPTION = 28;
/** The satellites' places over the equator. */
const LON = { GOES19: -75, GOES18: -137 };

export const KINDS = [
  ['GEOCOLOR', 'True color', 'Like the view from space. At night, clouds turn gray and blue over a map of city lights.'],
  ['02', 'Raw visible', 'One camera channel, exactly as the satellite sees it.'],
  ['03', 'Near-infrared', 'NIR: light just past red. Plants shine bright in it, water is black, and burn scars and flooded land stand out.'],
  ['NDVI', 'Plant health', 'NDVI: green where plants are thriving, tan where there’s bare or dry ground. Clouds are gray. Worked out on your device from the red and near-infrared cameras, so it’s a guide, not a measurement.'],
  ['13', 'Infrared', 'Heat, day and night. The brightest colors are the coldest, tallest storm clouds.'],
  ['09', 'Water vapor', 'Moisture high in the sky, which shows how the air is moving.'],
  ['GLM', 'Lightning', 'Flashes seen from space, over the clouds.'],
];

/** Kinds that need sunlight. */
const DAYLIGHT = ['02', '03', 'NDVI'];
/** Storm close-ups have no lightning picture, and their cameras' pictures can't be paired by time. */
const NOT_STORMS = ['GLM', 'NDVI'];

let views = null;
export async function satelliteViews() {
  views ??= fetch('data/satellite.json').then((r) => { if (!r.ok) throw new Error(`HTTP ${r.status}`); return r.json(); }).catch((e) => { views = null; throw e; });
  return views;
}

/** Where a place is on the satellite's fixed scan (radians east and north), or null when it's over the horizon. */
export function scanAngles(lat, lon, satLon) {
  const a = 6378137, b = 6356752.31414, H = 42164160, rad = Math.PI / 180;
  const e2 = 1 - (b / a) ** 2;
  const c = Math.atan((b / a) ** 2 * Math.tan(lat * rad));
  const r = b / Math.sqrt(1 - e2 * Math.cos(c) ** 2);
  const d = (lon - satLon) * rad;
  const x = H - r * Math.cos(c) * Math.cos(d), y = r * Math.cos(c) * Math.sin(d), z = r * Math.sin(c);
  if (H * (H - x) < y * y + (a / b) ** 2 * z * z) return null;
  return [Math.asin(y / Math.hypot(x, y, z)), Math.atan(z / x)];
}

/** A place in a view's picture, 0 to 1 from the top left, or null outside it. */
export function placeInView(view, spot) {
  if (!view.box || !spot) return null;
  const s = scanAngles(spot.lat, spot.lon, LON[view.sat]);
  if (!s) return null;
  const [x0, y0, x1, y1] = view.box;
  const u = (s[0] - x0) / (x1 - x0), v = (s[1] - y0) / (y1 - y0);
  return u > 0 && u < 1 && v > 0 && v < 1 ? [u, v] : null;
}

/** The region with the place nearest its middle. */
export function bestView(list, spot) {
  const us = list.find((v) => v.id === 'us');
  if (!spot) return us;
  if (spot.lat > 51 && spot.lon < -129) return list.find((v) => v.id === 'ak');
  const off = (v) => { const p = placeInView(v, spot); return p ? Math.max(Math.abs(p[0] - 0.5), Math.abs(p[1] - 0.48)) : 9; };
  const near = list.filter((v) => v.group === 'Regions').sort((a, b) => off(a) - off(b))[0];
  return off(near) < 9 ? near : us;
}

const two = (n, w = 2) => String(n).padStart(w, '0');
/** NOAA's name for a scan time: year, day of the year, hour, minute (UTC). */
export function stamp(sec) {
  const d = new Date(sec * 1000);
  const day = Math.floor((d - Date.UTC(d.getUTCFullYear(), 0, 0)) / 864e5);
  return `${d.getUTCFullYear()}${two(day, 3)}${two(d.getUTCHours())}${two(d.getUTCMinutes())}`;
}

/** A picture's address. No time: the newest one. */
export function pictureUrl(view, kind, sec = null, scale = 1) {
  const [tool, dir] = kind === 'GLM' ? ['GLM', 'EXTENT3'] : ['ABI', kind];
  const size = `${view.w * scale}x${view.h * scale}`;
  const name = sec === null ? size : `${stamp(sec)}_${view.sat}-${tool}-${view.tag}-${dir}-${size}`;
  return `${CDN}/${view.sat}/${tool}/${view.path}/${dir}/${name}.jpg`;
}

/** The scan times at or before `sec`, newest first. */
export function scanTimes(view, sec, n) {
  const step = view.every * 60, first = Math.floor((sec - view.at * 60) / step) * step + view.at * 60;
  return Array.from({ length: n }, (_, i) => first - i * step);
}

/** How high the sun is, in degrees, to about a degree. */
export function sunHeight(sec, lat, lon) {
  const rad = Math.PI / 180, d = sec / 86400 - 10957.5;
  const g = (357.529 + 0.98560028 * d) * rad;
  const l = (280.459 + 0.98564736 * d + 1.915 * Math.sin(g) + 0.02 * Math.sin(2 * g)) * rad;
  const tilt = 23.44 * rad, dec = Math.asin(Math.sin(tilt) * Math.sin(l));
  const ra = Math.atan2(Math.cos(tilt) * Math.sin(l), Math.cos(l)) / rad;
  const hour = (280.46062 + 360.98564737 * d + lon - ra) * rad;
  return Math.asin(Math.sin(lat * rad) * Math.sin(dec) + Math.cos(lat * rad) * Math.cos(dec) * Math.cos(hour)) / rad;
}

/** The scan in the last day with the sun highest over a place: about its last noon. */
export function lastDaylight(view, sec, [lat, lon]) {
  const times = scanTimes(view, sec, Math.ceil(1440 / view.every));
  return times.reduce((a, b) => (sunHeight(b, lat, lon) > sunHeight(a, lat, lon) ? b : a));
}

// NDVI's colors: from water and bare ground to thick green.
const GREENS = [[0, 158, 136, 108], [0.12, 205, 182, 132], [0.25, 214, 208, 118], [0.4, 132, 186, 72], [0.55, 52, 142, 46], [0.75, 10, 86, 30]];

/** Colors plant health into `red`, from the red and near-infrared pictures' pixels (RGBA). */
export function paintNdvi(red, nir) {
  for (let i = 0; i < red.length; i += 4) {
    // The outlines NOAA draws are yellow on one picture and white on the other.
    if (nir[i] - nir[i + 2] > 50 || red[i] - red[i + 2] > 50) { red[i] = red[i + 1] = red[i + 2] = 235; continue; }
    // The pictures store the square root of the light.
    const r = (red[i] / 255) ** 2, n = (nir[i] / 255) ** 2, v = (n - r) / (n + r + 1e-6);
    let c;
    if (n < 0.03) c = [14, 26, 46];                                   // water or night
    else if (v < 0.08 && r > 0.14) { const g = 90 + 165 * Math.sqrt(r); c = [g, g, g]; } // cloud or snow
    else {
      let k = 1;
      while (k < GREENS.length - 1 && v > GREENS[k][0]) k++;
      const a = GREENS[k - 1], b = GREENS[k], t = Math.max(0, Math.min(1, (v - a[0]) / (b[0] - a[0])));
      c = [1, 2, 3].map((j) => a[j] + (b[j] - a[j]) * t);
    }
    [red[i], red[i + 1], red[i + 2]] = c;
  }
}

async function ndviPicture(view, sec, scale) {
  const pics = await Promise.all(['02', '03'].map((k) => load(pictureUrl(view, k, sec, scale), true)));
  const [red, nir] = pics.map((p) => {
    const c = document.createElement('canvas');
    c.width = p.naturalWidth; c.height = p.naturalHeight;
    const g = c.getContext('2d', { willReadFrequently: true });
    g.drawImage(p, 0, 0);
    return { c, g, px: g.getImageData(0, 0, c.width, c.height) };
  });
  paintNdvi(red.px.data, nir.px.data);
  red.g.putImageData(red.px, 0, 0);
  return red.c;
}

const getPicture = (view, kind, sec, scale = 1) => (kind === 'NDVI' ? ndviPicture(view, sec, scale) : load(pictureUrl(view, kind, sec, scale)));

const load = (url, readable = false) => new Promise((ok, no) => {
  const img = new Image();
  img.decoding = 'async';
  if (readable) img.crossOrigin = 'anonymous';
  img.onload = () => ok(img);
  img.onerror = () => no(new Error('no picture'));
  img.src = url;
});

export class SatelliteMode {
  /** `spot()` gives the place to look at (or null; `mark` when it's one to point out), `prefs` keeps { kind, view }, `save()` stores them. */
  constructor({ spot, prefs, save, utc }) {
    Object.assign(this, { spot, prefs, save, utc });
    this.frames = [];      // oldest first: { time, img }
    this.at = 0;
    this.zoom = { k: 1, x: 0, y: 0 };
  }

  get open() { return !!this.el; }

  async show() {
    if (this.el) return;
    const list = await satelliteViews();
    this.list = list;
    const groups = [...new Set(list.map((v) => v.group))];
    this.back = document.activeElement;
    const el = this.el = document.createElement('section');
    el.className = 'sat';
    el.setAttribute('role', 'dialog');
    el.setAttribute('aria-modal', 'true');
    el.setAttribute('aria-label', 'Satellite');
    el.innerHTML = `
      <div class="sat-top"><select class="sat-view" aria-label="Area">
          <option value="">${this.spot()?.mark ? 'Near you' : this.spot() ? 'Where the map is' : 'United States'}</option>
          ${groups.map((g) => `<optgroup label="${g}">${list.filter((v) => v.group === g).map((v) => `<option value="${v.id}">${v.label}</option>`).join('')}</optgroup>`).join('')}</select>
        <div class="spacer"></div>
        <button type="button" class="icon-btn sat-close" aria-label="Back to the radar" title="Back to the radar"><svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6 6 18"/></svg></button></div>
      <div class="sat-stage"><div class="sat-pic"><canvas></canvas><i class="sat-me" hidden></i></div><p class="sat-msg" role="status"></p></div>
      <div class="sat-dock">
        <div class="seg sat-kinds" role="radiogroup" aria-label="Picture">${KINDS.map(([k, l]) => `<button type="button" role="radio" data-v="${k}">${l}</button>`).join('')}</div>
        <p class="note sat-about"></p>
        <div class="sat-play"><button type="button" class="btn primary sat-go" aria-label="Play">▶</button>
          <input type="range" min="0" max="0" value="0" step="1" aria-label="Time">
          <div class="sat-time" role="status"></div></div>
        <p class="note sat-src">Straight from NOAA’s GOES satellites (NOAA/NESDIS/STAR)</p>
      </div>`;
    document.body.append(el);
    const $ = (q) => el.querySelector(q);
    this.canvas = $('canvas'); this.pic = $('.sat-pic'); this.me = $('.sat-me'); this.msg = $('.sat-msg'); this.range = $('input');
    $('.sat-view').value = list.some((v) => v.id === this.prefs.view) ? this.prefs.view : '';
    $('.sat-view').addEventListener('change', (e) => { this.prefs.view = e.target.value; this.save(); this.restart(); });
    $('.sat-kinds').addEventListener('click', (e) => { const b = e.target.closest('button'); if (b) { this.prefs.kind = b.dataset.v; this.save(); this.restart(true); } });
    $('.sat-close').addEventListener('click', () => this.hide());
    $('.sat-go').addEventListener('click', () => (this.playing ? this.pause() : this.play()));
    this.range.addEventListener('input', () => { this.pause(); this.draw(Math.min(+this.range.value, this.frames.length - 1)); });
    this.onKey = (e) => {
      e.stopPropagation();
      if (e.key === 'Escape') this.hide();
      else if (e.key === ' ' && !/BUTTON|SELECT/.test(e.target.tagName)) { e.preventDefault(); this.playing ? this.pause() : this.play(); }
    };
    addEventListener('keydown', this.onKey, true);
    this.gestures($('.sat-stage'));
    this.onSize = () => this.place();
    addEventListener('resize', this.onSize);
    this.timer = setInterval(() => { if (!document.hidden) this.refresh(); }, 60e3);
    this.clock = setInterval(() => this.label(), 15e3);
    $('.sat-close').focus();
    this.restart();
  }

  hide() {
    if (!this.el) return;
    this.pause();
    clearInterval(this.timer); clearInterval(this.clock);
    removeEventListener('keydown', this.onKey, true); removeEventListener('resize', this.onSize);
    this.run = null;
    this.el.remove(); this.el = null; this.frames = [];
    this.back?.focus?.();
  }

  get kind() {
    const k = this.prefs.kind;
    return KINDS.find((x) => x[0] === k) || KINDS[0];
  }

  /** Another area or kind of picture: start with its newest scan. */
  async restart(keepZoom = false) {
    this.pause();
    const run = this.run = {};
    this.view = this.list.find((v) => v.id === this.prefs.view) || bestView(this.list, this.spot());
    this.frames = []; this.older = false; this.sharp = null;
    if (!keepZoom) this.zoom = { k: 1, x: 0, y: 0 };
    const storm = this.view.every === 1;
    this.el.querySelectorAll('.sat-kinds button').forEach((b) => {
      b.setAttribute('aria-checked', String(b.dataset.v === this.kind[0]));
      b.hidden = storm && NOT_STORMS.includes(b.dataset.v);
    });
    if (storm && NOT_STORMS.includes(this.kind[0])) { this.prefs.kind = 'GEOCOLOR'; return this.restart(keepZoom); }
    // These cameras see nothing at night: show the last daylight instead of black.
    const spot = this.spot(), at = placeInView(this.view, spot) ? [spot.lat, spot.lon] : this.view.mid, now = Date.now() / 1000;
    this.day = DAYLIGHT.includes(this.kind[0]) && at && sunHeight(now - 600, ...at) < 8 ? lastDaylight(this.view, now, at) : null;
    this.el.querySelector('.sat-about').textContent = (this.day ? 'It’s dark there now, so this is from the last midday. ' : '') + this.kind[2];
    this.el.classList.add('busy');
    this.msg.textContent = 'Getting the newest picture…';
    const ok = await this.newest(run);
    if (this.run !== run) return;
    this.el.classList.remove('busy');
    this.msg.textContent = ok ? '' : 'NOAA’s pictures aren’t loading right now. Try again in a minute.';
    this.label();
  }

  async newest(run) {
    const view = this.view, kind = this.kind[0], have = this.frames.at(-1)?.time ?? 0;
    try {
      if (view.every === 1) {
        // Named by the second, so the newest is asked for, and its age read from the reply.
        const res = await fetch(`${pictureUrl(view, kind)}?t=${Math.floor(Date.now() / 3e4)}`);
        if (!res.ok) throw new Error(`HTTP ${res.status}`);
        const time = Date.parse(res.headers.get('last-modified')) / 1000 || Date.now() / 1000;
        if (time <= have) return true;
        const url = URL.createObjectURL(await res.blob());
        const img = await load(url).finally(() => URL.revokeObjectURL(url));
        if (this.run === run) this.add(time, img);
        return true;
      }
      // NOAA posts a scan 5 to 25 minutes after it's made: step back to the newest there is.
      for (const time of scanTimes(view, this.day ?? Date.now() / 1000 - 180, 12)) {
        if (time <= have) return true;
        try {
          const img = await getPicture(view, kind, time);
          if (this.run === run) this.add(time, img);
          return true;
        } catch { if (this.run !== run) return false; }
      }
      if (kind === 'NDVI' || this.day) return this.frames.length > 0;
      const img = await load(pictureUrl(view, kind));
      if (this.run === run && !this.frames.length) this.add(null, img);
      return true;
    } catch { return this.frames.length > 0; }
  }

  add(time, img) {
    const live = this.at >= this.frames.length - 1;
    this.frames.push({ time, img });
    this.frames.sort((a, b) => a.time - b.time);
    if (this.frames.length > (this.view.every === 1 ? 60 : FRAMES)) this.frames.shift();
    this.fitRange();
    if (live && !this.playing) this.draw(this.frames.length - 1);
  }

  /** One picture: the slider rests at its right end, the newest. */
  fitRange() { const n = this.frames.length; this.range.max = Math.max(1, n - 1); this.range.disabled = n < 2; }

  refresh() { if (this.run && !this.el.classList.contains('busy')) return this.newest(this.run).then(() => this.el && this.label()); }

  async play() {
    const run = this.run, go = this.el.querySelector('.sat-go');
    this.playing = true;
    go.textContent = '❚❚'; go.setAttribute('aria-label', 'Pause');
    if (this.view.every === 1) {
      if (this.frames.length < 2) { this.msg.textContent = 'A new picture arrives about every minute. The loop builds up while you watch.'; setTimeout(() => { if (this.el) this.msg.textContent = ''; }, 5000); return this.pause(); }
    } else if (!this.older && this.frames.length && this.frames[0].time) {
      this.older = true;
      const { view } = this, kind = this.kind[0];
      const times = scanTimes(view, this.frames[0].time - 1, FRAMES - 1);
      let left = times.length;
      this.msg.textContent = 'Loading the loop…';
      await Promise.all(times.map(async (t) => {
        try { const img = await getPicture(view, kind, t); if (this.run === run) { this.frames.push({ time: t, img }); } } catch { /* NOAA skipped this one */ }
        left--;
        if (this.run === run) this.msg.textContent = left ? `Loading the loop… ${times.length - left} of ${times.length}` : '';
      }));
      if (this.run !== run) return;
      this.frames.sort((a, b) => a.time - b.time);
      this.fitRange();
      this.draw(0);
    }
    if (!this.playing || this.run !== run) return;
    const step = () => {
      if (!this.playing || this.run !== run) return;
      const next = (this.at + 1) % this.frames.length;
      this.draw(next);
      this.ticker = setTimeout(step, next === this.frames.length - 1 ? 1200 : 160);
    };
    step();
  }

  pause() {
    this.playing = false;
    clearTimeout(this.ticker);
    const go = this.el?.querySelector('.sat-go');
    if (go) { go.textContent = '▶'; go.setAttribute('aria-label', 'Play'); }
  }

  draw(i, img = null) {
    const f = this.frames[i];
    if (!f) return;
    this.at = i;
    const pic = img || (this.sharp?.time === f.time ? this.sharp.img : f.img);
    // The caption strip goes: the time and source are shown below.
    const pw = pic.naturalWidth || pic.width, h = Math.round((pic.naturalHeight || pic.height) * (1 - this.strip()));
    if (this.canvas.width !== pw || this.canvas.height !== h) { this.canvas.width = pw; this.canvas.height = h; }
    this.canvas.getContext('2d').drawImage(pic, 0, 0);
    this.range.value = this.frames.length > 1 ? i : 1;
    this.place();
    this.label();
  }

  /** The part of the picture's height taken by NOAA's caption. */
  strip() { return CAPTION / this.view.h; }

  label() {
    const f = this.frames[this.at], el = this.el?.querySelector('.sat-time');
    if (!el) return;
    if (!f) { el.textContent = ''; return; }
    if (!f.time) { el.textContent = 'Newest picture'; return; }
    const min = Math.max(0, Math.round((Date.now() / 1000 - f.time) / 60));
    const last = this.at === this.frames.length - 1;
    el.innerHTML = `<b>${U.clock(f.time, this.utc())}</b><span class="${last ? 'newest' : ''}">${last ? (this.day ? 'Midday there · ' : 'Newest · ') : ''}${min < 1 ? 'just now' : min < 90 ? `${min} min ago` : `${Math.round(min / 60)} h ago`}</span>`;
  }

  // ---------------------------------------------------------------- moving around

  /** Fits the picture to the screen (filling it on tall phones), then applies the zoom. */
  place() {
    if (!this.el || !this.frames.length) return;
    const stage = this.el.querySelector('.sat-stage').getBoundingClientRect();
    const ratio = this.canvas.width / this.canvas.height;
    const fit = Math.min(stage.width, stage.height * ratio), fill = Math.max(stage.width, stage.height * ratio);
    const w = Math.min(fill, fit * 1.6), h = w / ratio;
    const z = this.zoom;
    const mx = Math.max(0, (w * z.k - stage.width) / 2), my = Math.max(0, (h * z.k - stage.height) / 2);
    const p = placeInView(this.view, this.spot());
    const shown = p ? [p[0], p[1] / (1 - this.strip())] : null;
    if (z.k === 1 && !z.moved && shown) { z.x = (0.5 - shown[0]) * w; z.y = (0.5 - shown[1]) * h; }
    z.x = Math.max(-mx, Math.min(mx, z.x)); z.y = Math.max(-my, Math.min(my, z.y));
    this.pic.style.cssText = `width:${w}px;height:${h}px;transform:translate(-50%,-50%) translate(${z.x}px,${z.y}px) scale(${z.k})`;
    this.me.hidden = !shown || shown[1] > 1 || !this.spot().mark;
    if (!this.me.hidden) this.me.style.cssText = `left:${shown[0] * 100}%;top:${shown[1] * 100}%;transform:translate(-50%,-50%) scale(${1 / z.k})`;
    this.sharpen(w * z.k * devicePixelRatio);
  }

  /** Zoomed in and paused: swap in NOAA's picture with twice the detail. */
  sharpen(px) {
    clearTimeout(this.sharpTimer);
    const f = this.frames[this.at];
    if (this.playing || !f || !f.time || this.view.every === 1 || this.sharp?.time === f.time || px < this.view.w * 1.5) return;
    this.sharpTimer = setTimeout(async () => {
      const run = this.run, kind = this.kind[0];
      const time = f.time;
      try {
        const img = await getPicture(this.view, kind, time, this.view.sharp || 2);
        if (this.run !== run) return;
        this.sharp = { time, img };
        if (!this.playing && this.frames[this.at]?.time === time) this.draw(this.at);
      } catch { /* the smaller one stays */ }
    }, 500);
  }

  zoomAt(cx, cy, factor) {
    const r = this.el.querySelector('.sat-stage').getBoundingClientRect(), z = this.zoom;
    const k = Math.max(1, Math.min(8, z.k * factor)), f = k / z.k;
    const px = cx - r.left - r.width / 2, py = cy - r.top - r.height / 2;
    z.x = px - (px - z.x) * f; z.y = py - (py - z.y) * f; z.k = k; z.moved = true;
    this.place();
  }

  gestures(stage) {
    const down = new Map();
    let tap = 0;
    stage.addEventListener('wheel', (e) => { e.preventDefault(); this.zoomAt(e.clientX, e.clientY, Math.exp(-e.deltaY * 0.0016)); }, { passive: false });
    stage.addEventListener('pointerdown', (e) => {
      stage.setPointerCapture(e.pointerId);
      down.set(e.pointerId, [e.clientX, e.clientY]);
      if (down.size === 1) {
        if (e.timeStamp - tap < 300) { this.zoomAt(e.clientX, e.clientY, this.zoom.k > 3 ? 0.01 : 2); tap = 0; } else tap = e.timeStamp;
      }
    });
    stage.addEventListener('pointermove', (e) => {
      const was = down.get(e.pointerId);
      if (!was) return;
      const others = [...down].filter(([id]) => id !== e.pointerId).map(([, p]) => p);
      if (others.length === 1) {
        const [o] = others, a = Math.hypot(was[0] - o[0], was[1] - o[1]), b = Math.hypot(e.clientX - o[0], e.clientY - o[1]);
        if (a > 0) this.zoomAt((e.clientX + o[0]) / 2, (e.clientY + o[1]) / 2, b / a);
      }
      const share = others.length ? 0.5 : 1;
      if (Math.hypot(e.clientX - was[0], e.clientY - was[1]) > 0) {
        this.zoom.x += (e.clientX - was[0]) * share; this.zoom.y += (e.clientY - was[1]) * share; this.zoom.moved = true;
        this.place();
      }
      down.set(e.pointerId, [e.clientX, e.clientY]);
    });
    const up = (e) => down.delete(e.pointerId);
    stage.addEventListener('pointerup', up); stage.addEventListener('pointercancel', up);
  }
}
