// The moon and the tides for a spot.
//
// The moon is worked out on this device by the Rust core (core/src/moon.rs).
// Tides are NOAA CO-OPS predictions: the list of stations ships with the page
// (data/tides.json), the nearest one is picked here, and only its ID is sent.

import * as U from './units.js';

const COOPS = 'https://api.tidesandcurrents.noaa.gov/api/prod/datagetter';
/** Farther than this from any station counts as inland. */
export const COAST_KM = 100;
const SUPERMOON_KM = 360e3;
const QUARTERS = ['New moon', 'First quarter', 'Full moon', 'Last quarter'];

export const phaseName = (p) => (p.quarter === 2 && p.km < SUPERMOON_KM ? 'Full supermoon' : QUARTERS[p.quarter]);

/** The moon as it looks: `angle` 0 new, 90 first quarter, 180 full. South of the equator it's the other way round. */
export function moonSvg(angle, { size = 72, south = false } = {}) {
  const a = ((angle % 360) + 360) % 360;
  const waxing = a <= 180;
  // The edge of the light is half an ellipse, this wide (negative: past the middle).
  const w = Math.cos(a * Math.PI / 180) * 46;
  const lit = `M50,4 A46,46 0 0 ${waxing ? 1 : 0} 50,96 A${Math.abs(w).toFixed(2)},46 0 0 ${(w > 0) === waxing ? 0 : 1} 50,4 Z`;
  const id = `mn${Math.round(a * 10)}${size}`;
  return `<svg viewBox="0 0 100 100" width="${size}" height="${size}" class="moon" aria-hidden="true" style="width:${size}px;height:${size}px${south ? ';transform:rotate(180deg)' : ''}">
    <defs><clipPath id="${id}"><path d="${lit}"/></clipPath></defs>
    <circle cx="50" cy="50" r="46" class="moon-dark"/>
    <g clip-path="url(#${id})"><circle cx="50" cy="50" r="46" fill="#f3efe0"/>
      <g fill="#cfc8b4"><ellipse cx="36" cy="34" rx="13" ry="11"/><ellipse cx="58" cy="30" rx="9" ry="7"/><ellipse cx="66" cy="44" rx="8" ry="9"/><ellipse cx="30" cy="54" rx="9" ry="13"/><ellipse cx="46" cy="66" rx="8" ry="6"/><ellipse cx="74" cy="56" rx="5" ry="6"/></g>
      <circle cx="52" cy="80" r="3" fill="#fffdf4"/></g></svg>`;
}

const day = (sec, utc) => new Date(sec * 1000).toLocaleDateString(undefined, { weekday: 'short', month: 'short', day: 'numeric', timeZone: utc ? 'UTC' : undefined });
const sameDay = (a, b, utc) => day(a, utc) === day(b, utc);
/** "5:59 PM", with the day in front when it isn't today. */
const when = (sec, now, utc) => `${sameDay(sec, now, utc) ? '' : `${new Date(sec * 1000).toLocaleDateString(undefined, { weekday: 'short', timeZone: utc ? 'UTC' : undefined })} `}${U.clock(sec, utc)}`;

export function moonHtml(core, spot, utc, now = Date.now() / 1000) {
  const m = core.moon(now, spot.lat, spot.lon, 2, 4);
  const rise = m.events.find((e) => e.rise), set = m.events.find((e) => !e.rise);
  const south = spot.lat < 0;
  const facts = [rise && ['Moonrise', rise.time], set && ['Moonset', set.time]].filter(Boolean).sort((a, b) => a[1] - b[1]);
  return `<div class="moon-now">${moonSvg(m.angle, { size: 84, south })}
      <div><b>${m.name}</b><span>${Math.round(m.lit * 100)}% lit${m.up ? ' · up now' : ''}</span>
      ${facts.map(([k, t]) => `<span>${k} ${when(t, now, utc)}</span>`).join('')}</div></div>
    <div class="moon-next">${m.phases.map((p) => `<div>${moonSvg(p.quarter * 90, { size: 34, south })}<b>${phaseName(p)}</b><span>${day(p.time, utc)}</span></div>`).join('')}</div>`;
}

// ---------------------------------------------------------------- tides

let stations = null;
const cache = new Map();

export async function tideStations() {
  stations ??= fetch('data/tides.json').then((r) => { if (!r.ok) throw new Error(`HTTP ${r.status}`); return r.json(); })
    .then((list) => list.map(([id, name, state, lat, lon]) => ({ id, name, state, lat, lon })))
    .catch((e) => { stations = null; throw e; });
  return stations;
}

const RAD = Math.PI / 180;
function km(a, b) {
  const h = Math.sin((b.lat - a.lat) * RAD / 2) ** 2 + Math.cos(a.lat * RAD) * Math.cos(b.lat * RAD) * Math.sin((b.lon - a.lon) * RAD / 2) ** 2;
  return 12742 * Math.asin(Math.sqrt(h));
}

/** Stations near a spot, nearest first. */
export async function nearestTides(spot, n = 3) {
  return (await tideStations()).map((s) => ({ ...s, km: km(spot, s) })).sort((a, b) => a.km - b.km).slice(0, n);
}

/** High and low tides from yesterday to three days on: [{ time, ft, high }]. */
export async function loadTides(id) {
  const from = new Date(Date.now() - 864e5).toISOString().slice(0, 10).replaceAll('-', '');
  const key = `${id}:${from}`;
  if (cache.has(key)) return cache.get(key);
  const q = new URLSearchParams({ product: 'predictions', station: id, datum: 'MLLW', time_zone: 'gmt', units: 'english', interval: 'hilo', format: 'json', begin_date: from, range: 120 });
  const res = await fetch(`${COOPS}?${q}`);
  if (!res.ok) throw new Error(`NOAA tides ${res.status}`);
  const list = ((await res.json()).predictions || []).map((p) => ({ time: Date.parse(`${p.t.replace(' ', 'T')}:00Z`) / 1000, ft: +p.v, high: p.type.startsWith('H') }));
  if (list.length < 2) throw new Error('NOAA has no predictions for this station');
  cache.set(key, list);
  return list;
}

/** Height at a time: between a high and a low, water follows half a cosine wave. */
export function tideAt(list, t) {
  for (let i = 1; i < list.length; i++) {
    const a = list[i - 1], b = list[i];
    if (t >= a.time && t <= b.time) return b.ft + (a.ft - b.ft) * (1 + Math.cos(Math.PI * (t - a.time) / (b.time - a.time))) / 2;
  }
  return null;
}

const height = (ft, unit) => (unit === 'm' ? `${U.fmt(ft * 0.3048, 1)} m` : `${U.fmt(ft, 1)} ft`).replace(/^-(0\.0 )/, '$1');

export function tidesHtml(station, list, units, utc, now = Date.now() / 1000) {
  const next = list.filter((p) => p.time > now);
  if (!next.length) return '<p class="note">No predictions right now.</p>';
  const W = 340, H = 118, L = 6, R = 6, T = 22, B = 18;
  const t0 = now - 3 * 3600, t1 = now + 24 * 3600;
  const pts = [];
  for (let t = t0; t <= t1; t += 900) { const v = tideAt(list, t); if (v != null) pts.push([t, v]); }
  const vals = pts.map((p) => p[1]);
  const lo = Math.min(...vals), hi = Math.max(...vals);
  const x = (t) => L + (t - t0) / (t1 - t0) * (W - L - R);
  const y = (v) => T + (1 - (v - lo) / Math.max(0.2, hi - lo)) * (H - T - B - 6);
  const line = pts.map(([t, v], i) => `${i ? 'L' : 'M'}${x(t).toFixed(1)},${y(v).toFixed(1)}`).join('');
  const marks = list.filter((p) => p.time > t0 && p.time < t1).map((p) => {
    const at = Math.min(W - 24, Math.max(24, x(p.time)));
    return `<text x="${at}" y="${p.high ? y(p.ft) - 7 : H - B + 13}" text-anchor="middle" class="ann">${p.high ? 'High' : 'Low'} ${U.clock(p.time, utc).replace(':00', '')}</text>`;
  });
  const v = tideAt(list, now);
  const n = next[0];
  return `<p class="tide-now"><b>${n.high ? 'Rising' : 'Falling'}</b> until ${when(n.time, now, utc)}, when it’s ${n.high ? 'high' : 'low'} tide (${height(n.ft, units.height)})</p>
    <svg viewBox="0 0 ${W} ${H}" class="fcsvg" role="img" aria-label="Tide over the next 24 hours">
      <defs><linearGradient id="tideg" x1="0" x2="0" y1="0" y2="1"><stop offset="0" stop-color="#2fb7d8" stop-opacity="0.55"/><stop offset="1" stop-color="#2fb7d8" stop-opacity="0.08"/></linearGradient></defs>
      <path d="${line}L${x(pts.at(-1)[0]).toFixed(1)},${H - B}L${x(pts[0][0]).toFixed(1)},${H - B}Z" fill="url(#tideg)"/><path d="${line}" class="tide"/>
      ${v == null ? '' : `<line x1="${x(now)}" x2="${x(now)}" y1="${T - 8}" y2="${H - B}" class="day"/><circle cx="${x(now)}" cy="${y(v)}" r="4.5" class="tide-dot"/>`}
      ${marks.join('')}</svg>
    <div class="tide-list">${next.slice(0, 8).map((p) => `<div><b>${p.high ? 'High' : 'Low'}</b><span>${when(p.time, now, utc)}</span><span>${height(p.ft, units.height)}</span></div>`).join('')}</div>`;
}
