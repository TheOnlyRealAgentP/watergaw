// Loads the Rust core (wasm/watergaw_core.wasm) and wraps its C ABI.
// The same module runs on the main thread (meshes, inspector math) and in the
// decode workers (see decode-worker.js).

const WASM_URL = new URL('../wasm/watergaw_core.wasm', import.meta.url);

export async function loadCore() {
  let instance;
  try {
    ({ instance } = await WebAssembly.instantiateStreaming(fetch(WASM_URL), {}));
  } catch {
    // Some servers send the wrong MIME type; fall back to a plain fetch.
    const bytes = await (await fetch(WASM_URL)).arrayBuffer();
    ({ instance } = await WebAssembly.instantiate(bytes, {}));
  }
  return wrap(instance.exports);
}

export function wrap(w) {
  const mem = () => w.memory.buffer;

  // Copy a blob's four parts out of WASM memory, then free it.
  function take(ptr) {
    const u = new Uint32Array(mem(), ptr, 8);
    const parts = [];
    for (let i = 0; i < 4; i++) parts.push(mem().slice(u[i * 2], u[i * 2] + u[i * 2 + 1]));
    w.of_blob_free(ptr);
    return parts;
  }

  return {
    decodeLevel3(bytes) {
      const p = w.of_alloc(bytes.length);
      new Uint8Array(mem(), p, bytes.length).set(bytes);
      const blob = w.of_decode_level3(p, bytes.length);
      w.of_free(p, bytes.length);
      const [meta, codes, lut, flags] = take(blob);
      const m = JSON.parse(new TextDecoder().decode(meta));
      if (m.error) throw new Error(m.error);
      return { meta: m, codes: new Uint8Array(codes), lut: new Float32Array(lut), flags: new Uint8Array(flags) };
    },
    sweepMesh(lat, lon, elev, maxKm, nAz, nRings) {
      const [, v, i] = take(w.of_sweep_mesh(lat, lon, elev, maxKm, nAz, nRings));
      return { vertices: new Float32Array(v), indices: new Uint32Array(i) };
    },
    /** Azimuth, ground range, slant range, beam height (km above radar). */
    polar(siteLat, siteLon, elev, lat, lon) {
      const p = w.of_polar(siteLat, siteLon, elev, lat, lon);
      const a = new Float64Array(mem(), p, 4);
      return { az: a[0], ground: a[1], slant: a[2], height: a[3] };
    },
    destination(lat, lon, az, km) {
      const p = w.of_destination(lat, lon, az, km);
      const a = new Float64Array(mem(), p, 2);
      return [a[1], a[0]];
    },
    /** The moon at Unix time `now`: { angle, name, lit, up, phases, events } (core/src/moon.rs). */
    moon: (now, lat, lon, days, phases) => JSON.parse(new TextDecoder().decode(take(w.of_moon(now, lat, lon, days, phases))[0])),
    beamHeight: (slant, elev) => w.of_beam_height(slant, elev),
    /** Decode a Level II volume and keep it inside this module instance. */
    level2Load(bytes) {
      const p = w.of_alloc(bytes.length);
      new Uint8Array(mem(), p, bytes.length).set(bytes);
      const blob = w.of_level2_load(p, bytes.length);
      w.of_free(p, bytes.length);
      const [meta] = take(blob);
      const m = JSON.parse(new TextDecoder().decode(meta));
      if (m.error) throw new Error(m.error);
      return m;
    },
    level2Xsect(moment, a, b, nx, nz, topKm) {
      const [meta, vals] = take(w.of_level2_xsect(moment, a[0], a[1], b[0], b[1], nx, nz, topKm));
      const m = JSON.parse(new TextDecoder().decode(meta));
      if (m.error) throw new Error(m.error);
      return { beams: m.beams, values: new Float32Array(vals) };
    },
    level2Cut(i) {
      const [meta, codes, lut, flags] = take(w.of_level2_cut(i));
      const m = JSON.parse(new TextDecoder().decode(meta));
      if (m.error) throw new Error(m.error);
      return { meta: m, codes: new Uint8Array(codes), lut: new Float32Array(lut), flags: new Uint8Array(flags) };
    },
    /** Crop a PNG-packed GRIB2 field to a box (rows evenly spaced in Web Mercator). */
    grib2Crop(bytes, box, width, height) {
      const p = w.of_alloc(bytes.length);
      new Uint8Array(mem(), p, bytes.length).set(bytes);
      const blob = w.of_grib2_crop(p, bytes.length, box.n, box.s, box.w, box.e, width, height);
      w.of_free(p, bytes.length);
      const [meta, values] = take(blob);
      const m = JSON.parse(new TextDecoder().decode(meta));
      if (m.error) throw new Error(m.error);
      return { meta: m, values: new Float32Array(values) };
    },
    /**
     * Rain nowcast from recent sweeps of one product, oldest first (see
     * core/src/sprog.rs). Returns { summary, frames: Uint8Array[] (codes per
     * lead, in summary.layout), probs: Uint8Array[] (3 thresholds x n x n per
     * lead, on summary.prob), field }.
     */
    nowcast(sweeps, leadSeconds, fallback = [0, 0]) {
      const put = (bytes) => { const p = w.of_alloc(bytes.byteLength); new Uint8Array(mem(), p, bytes.byteLength).set(new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength)); return [p, bytes.byteLength]; };
      const nf = sweeps.length;
      const params = new Float64Array(nf * 8);
      const luts = new Float32Array(nf * 256);
      let total = 0;
      sweeps.forEach((s, i) => {
        const m = s.meta;
        params.set([m.rows, m.gates, m.gate_km, m.first_gate_km, m.az0, m.delta, m.elevation, m.scan_time], i * 8);
        for (let c = 0; c < 256; c++) luts[i * 256 + c] = s.flags[c] === 0 ? s.lut[c] : NaN;
        total += s.codes.length;
      });
      const codes = new Uint8Array(total);
      let off = 0;
      for (const s of sweeps) { codes.set(s.codes, off); off += s.codes.length; }
      const steps = new Float64Array(leadSeconds);
      const bufs = [put(params), put(codes), put(luts), put(steps)];
      const blob = w.of_nowcast(bufs[0][0], nf, bufs[1][0], total, bufs[2][0], bufs[3][0], steps.length, fallback[0], fallback[1]);
      for (const [p, n] of bufs) w.of_free(p, n);
      const [meta, out, prob, field] = take(blob);
      const summary = JSON.parse(new TextDecoder().decode(meta));
      if (summary.error) throw new Error(summary.error);
      const all = new Uint8Array(out);
      const n = summary.layout.rows * summary.layout.gates;
      const pn = summary.prob.n * summary.prob.n * 3;
      const allP = new Uint8Array(prob);
      return {
        summary,
        frames: leadSeconds.map((_, i) => all.slice(i * n, (i + 1) * n)),
        probs: leadSeconds.map((_, i) => allP.slice(i * pn, (i + 1) * pn)),
        field: new Float32Array(field),
      };
    },
    /** A 3D box of the loaded Level II volume (codes x, then y, then z). */
    level2Volume(moment, lat, lon, halfKm, nxy, nz, topKm, vmin, vmax) {
      const [meta, codes] = take(w.of_level2_volume(moment, lat, lon, halfKm, nxy, nz, topKm, vmin, vmax));
      const m = JSON.parse(new TextDecoder().decode(meta));
      if (m.error) throw new Error(m.error);
      return { meta: m, codes: new Uint8Array(codes) };
    },
  };
}
