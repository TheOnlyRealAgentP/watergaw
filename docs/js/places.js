// Place search and plain-language "what's happening here" summaries.

import { sampleSweep } from './nexrad.js';
import * as U from './units.js';

const PHOTON = 'https://photon.komoot.io/api/';
const NOMINATIM = 'https://nominatim.openstreetmap.org/search';

/** Search places and addresses (OpenStreetMap data via Photon, Nominatim as backup). */
export async function searchPlaces(q, near) {
  const query = q.trim();
  if (query.length < 2) return [];
  try {
    const p = new URLSearchParams({ q: query, limit: '8', lang: 'en' });
    if (near) { p.set('lat', near.lat.toFixed(2)); p.set('lon', near.lng.toFixed(2)); }
    const res = await fetch(`${PHOTON}?${p}`);
    if (!res.ok) throw new Error(res.status);
    const d = await res.json();
    return d.features.map((f) => {
      const x = f.properties;
      const name = x.name || [x.housenumber, x.street].filter(Boolean).join(' ') || x.city || x.county || 'Place';
      const detail = [x.name && x.street && `${x.housenumber || ''} ${x.street}`.trim(), x.city !== name && x.city, x.county && !x.city && x.county, x.state, x.country !== 'United States' && x.country]
        .filter(Boolean).join(', ');
      return { name, detail, lat: f.geometry.coordinates[1], lon: f.geometry.coordinates[0] };
    });
  } catch {
    const p = new URLSearchParams({ q: query, format: 'json', limit: '8', addressdetails: '1' });
    const res = await fetch(`${NOMINATIM}?${p}`);
    const d = await res.json();
    return d.map((x) => ({ name: x.display_name.split(',')[0], detail: x.display_name.split(',').slice(1, 4).join(',').trim(), lat: +x.lat, lon: +x.lon }));
  }
}

const PLACE_CLASSES = new Set(['city', 'town', 'village', 'hamlet']);
const DIRS = ['N', 'NE', 'E', 'SE', 'S', 'SW', 'W', 'NW'];

/**
 * Plain name for a point, read from the map tiles already on screen (OpenStreetMap
 * places), so nothing about the point leaves the device. Returns
 * { name: 'Waco', text: 'Near Waco' | '12 mi NW of Waco', near } or null.
 */
export function placeNear(map, lat, lon, distUnit = 'mi') {
  let feats;
  try {
    feats = map.querySourceFeatures('omt', { sourceLayer: 'place' });
  } catch {
    return null;
  }
  const kx = Math.cos(lat * Math.PI / 180) * 111.32;
  let best = null;
  for (const f of feats) {
    const p = f.properties || {};
    if (!PLACE_CLASSES.has(p.class) || f.geometry?.type !== 'Point') continue;
    const name = p['name:en'] || p.name_en || p.name;
    if (!name) continue;
    const [plon, plat] = f.geometry.coordinates;
    const dx = (lon - plon) * kx, dy = (lat - plat) * 110.57;
    const km = Math.hypot(dx, dy);
    if (!best || km < best.km) best = { name, km, dx, dy };
  }
  if (!best) return null;
  if (best.km < 5) return { name: best.name, text: `Near ${best.name}`, near: true };
  const dir = DIRS[Math.round(((Math.atan2(best.dx, best.dy) * 180 / Math.PI + 360) % 360) / 45) % 8];
  const d = U.distance(best.km, distUnit);
  return { name: best.name, text: `${U.fmt(d.v)} ${d.unit} ${dir} of ${best.name}`, near: false };
}

/** Reflectivity (dBZ) that counts as falling precipitation. Snow is much
 * less reflective than rain at the same rate, so it counts from lower. */
export function wetThreshold(type) {
  return type === 'snow' ? 10 : 15;
}

export function intensityWord(dbz, type = 'rain') {
  if (!(dbz >= wetThreshold(type))) return null;
  if (type === 'snow') return dbz < 20 ? 'Light' : dbz < 28 ? 'Moderate' : 'Heavy';
  if (dbz < 30) return 'Light';
  if (dbz < 40) return 'Moderate';
  if (dbz < 50) return 'Heavy';
  if (dbz < 58) return 'Very heavy';
  return 'Intense';
}

/** Strongest value of a sweep within ~1 km of a point (dBZ), or null outside coverage. */
export function sampleNear(core, sweep, lat, lon) {
  if (!sweep) return null;
  const m = sweep.meta;
  let best = -99;
  let covered = false;
  for (const [dx, dy] of [[0, 0], [1, 0], [-1, 0], [0, 1], [0, -1]]) {
    const la = lat + dy / 111;
    const lo = lon + dx / (111 * Math.cos((lat * Math.PI) / 180));
    const pol = core.polar(m.lat, m.lon, m.elevation, la, lo);
    if (pol.slant > m.first_gate_km + m.gates * m.gate_km) continue;
    covered = true;
    const r = sampleSweep(sweep, pol.az, pol.slant);
    if (r.flag === 0 && r.value > best) best = r.value;
  }
  return covered ? best : null;
}

/** Hydrometeor class (index into HC_CLASSES) at a point, or null. */
export function hcClassAt(core, hc, lat, lon) {
  if (!hc) return null;
  const m = hc.meta;
  const pol = core.polar(m.lat, m.lon, m.elevation, lat, lon);
  const r = sampleSweep(hc, pol.az, pol.slant);
  return r.flag === 0 ? Math.round(r.value) : null;
}

/** Precip type from a hydrometeor class: ice crystals and dry or wet snow
 * are snow; graupel and hail are hail; the rest is rain. */
export function precipType(core, hc, lat, lon) {
  const c = hcClassAt(core, hc, lat, lon);
  if (c === 3 || c === 4 || c === 5) return 'snow';
  if (c >= 9 && c <= 12) return 'hail';
  return 'rain';
}

/**
 * Precipitation in a METAR present-weather string ("-SN BR", "+TSRA"), or
 * null. Showers in the vicinity (VC) don't count: they aren't at the station.
 */
export function metarPrecip(wx) {
  if (!wx) return null;
  for (const tok of String(wx).trim().split(/\s+/)) {
    if (/^VC/.test(tok)) continue;
    const m = tok.match(/^([-+]?)(MI|PR|BC|DR|BL|SH|TS|FZ)*((?:DZ|RA|SN|SG|IC|PL|GR|GS|UP)+)$/);
    if (!m) continue;
    const kinds = m[3].match(/../g);
    const has = (k) => kinds.includes(k);
    const fz = /FZ/.test(tok);
    const type = has('GR') || has('GS') ? 'hail' : (has('SN') || has('SG') || has('IC')) && !has('RA') ? 'snow' : 'rain';
    const what = has('GR') ? 'hail' : has('GS') ? 'small hail' : has('PL') ? 'sleet' : fz ? 'freezing rain'
      : has('RA') && has('SN') ? 'rain and snow' : has('SN') || has('SG') ? 'snow' : has('IC') ? 'ice crystals'
      : has('DZ') && !has('RA') ? 'drizzle' : has('UP') ? 'precipitation' : /TS/.test(tok) ? 'rain with thunder' : 'rain';
    const strength = m[1] === '-' ? 'Light' : m[1] === '+' ? 'Heavy' : 'Moderate';
    return { type, word: `${strength} ${what}` };
  }
  return null;
}

/** Nowcast probability (0–100) of reaching threshold `t` (0: any precipitation,
 * 1: rain, 2: heavy) at a point in a forecast frame, or null if unknown. */
export function probAt(core, sweep, lat, lon, t = 0) {
  const pr = sweep?.prob;
  if (!pr) return null;
  const m = sweep.meta;
  const pol = core.polar(m.lat, m.lon, 0, lat, lon);
  const a = (pol.az * Math.PI) / 180;
  const i = Math.floor((pol.ground * Math.sin(a) + pr.half) / pr.cell);
  const j = Math.floor((pol.ground * Math.cos(a) + pr.half) / pr.cell);
  if (i < 0 || j < 0 || i >= pr.n || j >= pr.n) return null;
  const v = pr.data[t * pr.n * pr.n + j * pr.n + i];
  return v === 255 ? null : v;
}

/**
 * Summary for one point.
 * ctx: { core, now, dhr, hc, forecast: [{ lead, sweep }], warnings, arrivals, utc, siteId, obs }
 * `now` is the newest lowest-tilt reflectivity and `dhr` the hybrid scan (it
 * uses higher beams where hills block the lowest one); either may be null.
 * `obs` is the nearest weather station's report ({ id, km, precip, age_min })
 * or null. Returns { level, headline, lines[], bars[], soon } where level is
 * danger | warn | rain | soon | clear | far, and soon is { t, p } when
 * precipitation is likely to start.
 */
export function summarize(lat, lon, ctx) {
  const lines = [];
  let level = 'clear';
  const clock = (t) => U.clock(t, ctx.utc);
  for (const w of ctx.warnings) {
    const p = w.properties;
    const name = p.emph === 2 && p.key === 'TOR' ? 'TORNADO EMERGENCY' : p.event;
    lines.push({ cls: p.key === 'TOR' ? 'tor' : p.key === 'FFW' ? 'ffw' : 'svr', text: `${name} until ${clock(Date.parse(p.expires) / 1000)}`, warning: w });
    level = 'danger';
  }
  const done = (out) => (level === 'danger' ? { ...out, level, headline: lines[0].text, lines: [{ cls: out.level, text: out.headline }, ...lines.slice(1)] } : out);
  const vN = sampleNear(ctx.core, ctx.now, lat, lon);
  const vD = ctx.dhr ? sampleNear(ctx.core, ctx.dhr, lat, lon) : null;
  const obs = ctx.obs && ctx.obs.km <= 25 && ctx.obs.age_min <= 75 ? ctx.obs : null;
  const obsWet = obs?.precip || null;
  if (vN == null && vD == null && !obsWet) {
    return done({ level: 'far', headline: `Outside ${ctx.siteId}'s range`, lines, bars: [], soon: null });
  }
  const nowV = Math.max(vN ?? -99, vD ?? -99);
  // What's falling: a station report beats the radar's guess, which comes from
  // the beam high above the ground.
  const cls = hcClassAt(ctx.core, ctx.hc, lat, lon);
  let type = obsWet?.type || precipType(ctx.core, ctx.hc, lat, lon);
  // Snow often reaches the ground with the air a little above freezing.
  if (type === 'rain' && !obsWet && obs?.temp_c != null && obs.temp_c <= 1.5) type = 'snow';
  const typeWord = type === 'hail' ? 'rain and hail' : type;
  const word = (v) => `${intensityWord(v, type) || 'Light'} ${typeWord}`;
  // Bugs, birds and ground clutter echo too; weak echoes classed as those aren't precipitation.
  const clutter = (cls === 1 || cls === 2) && nowV < 35;
  const thr = wetThreshold(type);
  const radarWet = nowV >= thr && !clutter;

  const bars = [{ label: 'Now', v: nowV, t: ctx.now?.meta.scan_time ?? ctx.dhr?.meta.scan_time ?? Date.now() / 1000, p: radarWet || obsWet ? 100 : 0 }];
  for (const f of ctx.forecast) {
    bars.push({ label: `+${Math.round(f.lead / 60)}`, v: sampleNear(ctx.core, f.sweep, lat, lon) ?? -99, t: f.sweep.meta.scan_time, fc: true, p: probAt(ctx.core, f.sweep, lat, lon, 0) });
  }
  const future = bars.slice(1);
  const hours = future.length ? Math.round((future[future.length - 1].t - bars[0].t) / 3600) : 0;
  const horizon = hours >= 2 ? `the next ${hours} hours` : 'the next hour';
  // Chance of precipitation per lead: the nowcast's probability where known,
  // else whether the forecast frame shows it.
  const chance = (b) => (b.p != null ? b.p : b.v >= thr ? 100 : 0);

  let headline;
  let soon = null;
  if (radarWet || obsWet) {
    const stop = future.findIndex((b, i) => future.slice(i).every((x) => chance(x) < 30));
    // A station close by knows how hard it's falling better than the radar.
    if (obsWet && obs.km <= 10) headline = `${obsWet.word} now`;
    else if (radarWet) headline = `${word(nowV)} now`;
    else headline = `${obsWet.word} reported ${obs.km < 3 ? 'nearby' : `${Math.round(obs.km * 0.621)} mi away`} at ${obs.id}`;
    // The nowcast tracks the lowest radar beam. If it gives low chances right
    // away, it can't see this precipitation (beam blocked or too high), so it
    // can't say when it ends either.
    if (future.length && stop !== 0) headline += stop > 0 ? `, easing around ${clock(future[stop].t)}` : `, for at least ${horizon}`;
    if (level !== 'danger') level = radarWet && nowV >= 45 ? 'warn' : 'rain';
    if (!radarWet) lines.push({ cls: 'note', text: `The radar beam passes too high over this spot to see it (or hills block it), so this comes from the ${obs.id} weather station.` });
  } else {
    const likely = future.find((b) => chance(b) >= 50);
    const maybe = future.find((b) => chance(b) >= 25);
    const pick = likely || maybe;
    if (pick) {
      const peak = Math.max(...future.map((b) => b.v));
      const mins = Math.max(5, Math.round((pick.t - Date.now() / 1000) / 60 / 5) * 5);
      const what = peak >= thr ? word(peak) : type === 'snow' ? 'Snow' : 'Rain';
      headline = likely
        ? `${what} likely around ${clock(pick.t)} (in about ${mins} min)`
        : `Chance of ${type === 'snow' ? 'snow' : 'rain'} around ${clock(pick.t)} (${chance(pick)}%)`;
      if (likely) {
        soon = { t: pick.t, p: chance(pick) };
        if (level !== 'danger') level = 'soon';
      }
    } else {
      headline = future.length ? `No rain or snow expected in ${horizon}` : 'No rain or snow right now';
    }
  }
  for (const a of ctx.arrivals.slice(0, 2)) {
    const c = a.cell;
    const tags = [c.tvs && c.tvs !== 'NONE' && 'tornado signature', parseInt(c.meso, 10) >= 5 && 'rotation', c.max_size >= 0.75 && `${c.max_size}" hail`].filter(Boolean).join(', ');
    if (tags) lines.push({ cls: 'cell', text: `Storm ${c.storm_id} reaches here in ~${Math.max(1, Math.round(a.minutes))} min (${tags})`, cell: c });
  }
  return done({ level, headline, lines, bars, soon });
}
