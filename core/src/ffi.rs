//! C ABI used by the browser (WebAssembly) build.
//!
//! No wasm-bindgen: the page loads one `.wasm` file and talks to it through
//! these few functions. Results come back as a [`Blob`]: up to four byte
//! buffers (JSON metadata plus raw arrays) that JavaScript copies out and then
//! frees with `of_blob_free`.

use crate::{geo, level3};
use std::fmt::Write;

#[repr(C)]
pub struct Blob {
    /// (pointer, byte length) for: metadata JSON, array A, array B, array C.
    pub parts: [usize; 8],
}

#[repr(C)]
struct Owned {
    header: Blob,
    bufs: [Vec<u8>; 4],
}

fn blob(bufs: [Vec<u8>; 4]) -> *mut Blob {
    let mut o = Box::new(Owned { header: Blob { parts: [0; 8] }, bufs });
    for i in 0..4 {
        o.header.parts[i * 2] = o.bufs[i].as_ptr() as usize;
        o.header.parts[i * 2 + 1] = o.bufs[i].len();
    }
    Box::into_raw(o) as *mut Blob
}

fn f32_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn u32_bytes(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn esc(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            '"' => "\\\"".chars().collect::<Vec<_>>(),
            '\\' => "\\\\".chars().collect(),
            c if (c as u32) < 0x20 => format!("\\u{:04x}", c as u32).chars().collect(),
            c => vec![c],
        })
        .collect()
}

fn num(v: f64) -> String {
    if v.is_finite() { format!("{v}") } else { "null".into() }
}

/// JSON description of a decoded Level III sweep.
pub fn sweep_json(s: &level3::Sweep) -> String {
    let h = &s.header;
    let mut j = String::with_capacity(512);
    let _ = write!(
        j,
        "{{\"code\":{},\"name\":\"{}\",\"units\":\"{}\",\"categorical\":{},\"site\":\"{}\",\
\"lat\":{},\"lon\":{},\"height_ft\":{},\"vcp\":{},\"op_mode\":{},\"vol_time\":{},\"scan_time\":{},\
\"gen_time\":{},\"elevation\":{},\"elevation_num\":{},\"supplemental\":{},\"gate_km\":{},\
\"first_gate_km\":{},\"gates\":{},\"rows\":{},\"az0\":{},\"delta\":{},\"radials\":{},\"note\":\"{}\",\"extra\":{{",
        h.product_code,
        esc(s.name),
        esc(s.units),
        s.kind == level3::Kind::Categorical,
        esc(&h.awips_site),
        num(h.lat),
        num(h.lon),
        num(h.height_ft),
        h.vcp,
        h.op_mode,
        num(h.vol_time),
        num(s.scan_time),
        num(h.gen_time),
        num(s.elevation_deg),
        h.elevation_num,
        s.supplemental,
        num(s.gate_km),
        num(s.first_gate_km),
        s.gates,
        s.rows,
        num(s.az0),
        num(s.delta),
        s.raw.len(),
        esc(&s.note),
    );
    for (i, (k, v)) in s.extra.iter().enumerate() {
        let _ = write!(j, "{}\"{}\":{}", if i > 0 { "," } else { "" }, k, num(*v));
    }
    j.push_str("}}");
    j
}

#[unsafe(no_mangle)]
pub extern "C" fn of_alloc(len: usize) -> *mut u8 {
    let mut v = Vec::<u8>::with_capacity(len.max(1));
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr` must come from `of_alloc(len)` with the same `len`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn of_free(ptr: *mut u8, len: usize) {
    unsafe { drop(Vec::from_raw_parts(ptr, 0, len.max(1))) }
}

/// # Safety
/// `ptr` must come from one of the functions returning `*mut Blob`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn of_blob_free(ptr: *mut Blob) {
    if !ptr.is_null() {
        unsafe { drop(Box::from_raw(ptr as *mut Owned)) }
    }
}

/// Decode a Level III file. Parts: JSON metadata (or `{"error":...}`), codes
/// (rows x gates bytes), lookup values (256 f32), lookup flags (256 bytes).
///
/// # Safety
/// `ptr..ptr+len` must be readable memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn of_decode_level3(ptr: *const u8, len: usize) -> *mut Blob {
    let data = unsafe { std::slice::from_raw_parts(ptr, len) };
    match level3::decode(data) {
        Ok(s) => blob([
            sweep_json(&s).into_bytes(),
            s.codes,
            f32_bytes(&s.lut_value),
            s.lut_flag.to_vec(),
        ]),
        Err(e) => blob([format!("{{\"error\":\"{}\"}}", esc(&e.to_string())).into_bytes(), vec![], vec![], vec![]]),
    }
}

/// Sweep mesh. Parts: empty, vertices (f32 x4 each), indices (u32).
#[unsafe(no_mangle)]
pub extern "C" fn of_sweep_mesh(lat: f64, lon: f64, elev_deg: f64, max_range_km: f64, n_az: u32, n_rings: u32) -> *mut Blob {
    let (v, i) = geo::sweep_mesh(lat, lon, elev_deg, max_range_km, n_az.max(4) as usize, n_rings.max(1) as usize);
    blob([vec![], f32_bytes(&v), u32_bytes(&i), vec![]])
}

static mut OUT: [f64; 8] = [0.0; 8];

/// Where a map point sits in a sweep: writes [azimuth°, ground km, slant km,
/// beam height km above the radar] and returns a pointer to them.
#[unsafe(no_mangle)]
pub extern "C" fn of_polar(site_lat: f64, site_lon: f64, elev_deg: f64, lat: f64, lon: f64) -> *const f64 {
    let (az, ground) = geo::inverse(site_lat, site_lon, lat, lon);
    let slant = geo::slant_range_km(ground, elev_deg);
    let h = geo::beam_height_km(slant, elev_deg);
    let out = &raw mut OUT;
    unsafe {
        (*out)[0] = az;
        (*out)[1] = ground;
        (*out)[2] = slant;
        (*out)[3] = h;
        (*out).as_ptr()
    }
}

/// Destination point; writes [lat, lon].
#[unsafe(no_mangle)]
pub extern "C" fn of_destination(lat: f64, lon: f64, az_deg: f64, dist_km: f64) -> *const f64 {
    let (la, lo) = geo::destination(lat, lon, az_deg, dist_km);
    let out = &raw mut OUT;
    unsafe {
        (*out)[0] = la;
        (*out)[1] = lo;
        (*out).as_ptr()
    }
}

/// Beam height (km above the radar) at a slant range.
#[unsafe(no_mangle)]
pub extern "C" fn of_beam_height(slant_km: f64, elev_deg: f64) -> f64 {
    geo::beam_height_km(slant_km, elev_deg)
}

/// Rain nowcast from `nframes` recent sweeps of one product, oldest first
/// (see [`crate::sprog`]). `params` holds, per frame, [rows, gates, gate_km,
/// first_km, az0, delta, elevation, scan time (Unix s)]; `codes` is every
/// frame's codes back to back and `luts` 256 f32 values per frame (NaN = no
/// data). `steps` are lead times in seconds. When there's too little rain to
/// track, the fallback motion (km/s east, north) is used.
///
/// Parts: JSON summary (forecast sweep layout, probability grid, motion,
/// scale lifetimes); forecast codes for every step back to back in that
/// layout, encoded with the newest frame's table; probabilities (0–100, 255 =
/// unknown) for every step, then threshold, on the probability grid; and the
/// motion field (f32 u, v in km/s) on the probability grid.
///
/// # Safety
/// All pointers must be valid for the lengths given.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn of_nowcast(
    params: *const f64,
    nframes: usize,
    codes: *const u8,
    codes_len: usize,
    luts: *const f32,
    steps: *const f64,
    nsteps: usize,
    fallback_u: f64,
    fallback_v: f64,
) -> *mut Blob {
    use crate::nowcast::Polar;
    use crate::sprog::{encoder, forecast, to_polar, Options, PolarLayout, PROB_THRESHOLDS};
    if nframes == 0 {
        return blob([b"{\"error\":\"no frames\"}".to_vec(), vec![], vec![], vec![]]);
    }
    let (p, all, luts, st) = unsafe {
        (
            std::slice::from_raw_parts(params, nframes * 8),
            std::slice::from_raw_parts(codes, codes_len),
            std::slice::from_raw_parts(luts, nframes * 256),
            std::slice::from_raw_parts(steps, nsteps),
        )
    };
    let mut frames = Vec::with_capacity(nframes);
    let mut times = Vec::with_capacity(nframes);
    let mut off = 0;
    for f in 0..nframes {
        let q = &p[f * 8..f * 8 + 8];
        let (rows, gates) = (q[0] as usize, q[1] as usize);
        let len = rows * gates;
        if off + len > all.len() {
            return blob([b"{\"error\":\"sweep size mismatch\"}".to_vec(), vec![], vec![], vec![]]);
        }
        frames.push(Polar {
            codes: &all[off..off + len],
            lut: &luts[f * 256..f * 256 + 256],
            rows,
            gates,
            gate_km: q[2],
            first_km: q[3],
            az0: q[4],
            delta: q[5],
            elev: q[6],
        });
        times.push(q[7]);
        off += len;
    }
    let fallback = (fallback_u != 0.0 || fallback_v != 0.0).then_some((fallback_u, fallback_v));
    let fc = forecast(&frames, &times, st, Options { fallback, ..Options::default() });
    let newest = &frames[nframes - 1];
    let lay = PolarLayout::for_forecast(&fc, newest.elev);
    let enc = encoder(newest.lut);
    let mut out = Vec::with_capacity(lay.rows * lay.gates * st.len());
    let mut prob = Vec::with_capacity(fc.prob_n * fc.prob_n * 3 * st.len());
    for lead in &fc.leads {
        out.extend(to_polar(&lead.field, &lay, &enc));
        for t in &lead.prob {
            prob.extend_from_slice(t);
        }
    }
    // Motion on the probability grid (every other cell).
    let m = &fc.motion;
    let mut field = Vec::with_capacity(fc.prob_n * fc.prob_n * 2);
    for j in 0..fc.prob_n {
        for i in 0..fc.prob_n {
            let c = (2 * j).min(m.nb - 1) * m.nb + (2 * i).min(m.nb - 1);
            field.push(m.u[c]);
            field.push(m.v[c]);
        }
    }
    let (mu, mv) = m.mean();
    let scales: Vec<String> = fc.scales.iter().map(|s| format!("[{:.1},{:.1}]", s.km, s.lifetime_min)).collect();
    let meta = format!(
        "{{\"frames\":{},\"rain_cells\":{},\"tracked\":{},\"mean_u\":{},\"mean_v\":{},\"speed_kmh\":{},\"dir_to\":{},\
\"layout\":{{\"rows\":{},\"gates\":{},\"gate_km\":{},\"first_gate_km\":{},\"az0\":{},\"delta\":{}}},\
\"prob\":{{\"n\":{},\"cell\":{},\"half\":{},\"thresholds\":[{}]}},\"scales\":[{}]}}",
        nframes,
        fc.rain_cells,
        m.valid > 0,
        num(mu),
        num(mv),
        num((mu * mu + mv * mv).sqrt() * 3600.0),
        num(mu.atan2(mv).to_degrees().rem_euclid(360.0)),
        lay.rows,
        lay.gates,
        num(lay.gate_km),
        num(lay.first_km),
        num(lay.az0),
        num(lay.delta),
        fc.prob_n,
        num(fc.prob_cell),
        num(fc.half),
        PROB_THRESHOLDS.iter().map(|t| format!("{t}")).collect::<Vec<_>>().join(","),
        scales.join(","),
    );
    blob([meta.into_bytes(), out, prob, f32_bytes(&field)])
}

/// Crop a PNG-packed GRIB2 field (MRMS) to a box, max-pooled onto an
/// out_w x out_h grid with rows evenly spaced in Web Mercator (north first).
/// Parts: JSON (time, product ids, grid), f32 values (NaN = nothing).
///
/// # Safety
/// `ptr..ptr+len` must be readable memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn of_grib2_crop(ptr: *const u8, len: usize, lat_n: f64, lat_s: f64, lon_w: f64, lon_e: f64, out_w: u32, out_h: u32) -> *mut Blob {
    let data = unsafe { std::slice::from_raw_parts(ptr, len) };
    let result = crate::grib2::parse(data).and_then(|f| {
        let v = crate::grib2::crop_mercator(&f, lat_n, lat_s, lon_w, lon_e, out_w as usize, out_h as usize)?;
        Ok((f, v))
    });
    match result {
        Ok((f, v)) => {
            let meta = format!(
                "{{\"time\":{},\"category\":{},\"number\":{},\"ni\":{},\"nj\":{},\"la1\":{},\"lo1\":{},\"di\":{}}}",
                num(f.time), f.category, f.number, f.ni, f.nj, num(f.la1), num(f.lo1), num(f.di)
            );
            blob([meta.into_bytes(), f32_bytes(&v), vec![], vec![]])
        }
        Err(e) => blob([format!("{{\"error\":\"{}\"}}", esc(&e.to_string())).into_bytes(), vec![], vec![], vec![]]),
    }
}

thread_local! {
    static VOLUME: std::cell::RefCell<Option<crate::level2::Volume>> = const { std::cell::RefCell::new(None) };
}

/// Decode a Level II (Archive II) volume and keep it for cross-sections.
/// Parts: JSON summary of the volume and its cuts.
///
/// # Safety
/// `ptr..ptr+len` must be readable memory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn of_level2_load(ptr: *const u8, len: usize) -> *mut Blob {
    let data = unsafe { std::slice::from_raw_parts(ptr, len) };
    match crate::level2::decode(data, &["REF", "VEL", "ZDR", "RHO"]) {
        Ok(v) => {
            let mut j = format!(
                "{{\"site\":\"{}\",\"time\":{},\"vcp\":{},\"lat\":{},\"lon\":{},\"height_m\":{},\"cuts\":[",
                esc(&v.site), num(v.time), v.vcp, num(v.lat), num(v.lon), num(v.height_m)
            );
            for (i, c) in v.cuts.iter().enumerate() {
                let _ = write!(j, "{}{{\"i\":{},\"number\":{},\"moment\":\"{}\",\"elevation\":{},\"rows\":{},\"gates\":{}}}",
                    if i > 0 { "," } else { "" }, i, c.number, esc(String::from_utf8_lossy(&c.moment).trim()), num(c.elevation), c.rows, c.gates);
            }
            j.push_str("]}");
            VOLUME.with(|cell| *cell.borrow_mut() = Some(v));
            blob([j.into_bytes(), vec![], vec![], vec![]])
        }
        Err(e) => blob([format!("{{\"error\":\"{}\"}}", esc(&e.to_string())).into_bytes(), vec![], vec![], vec![]]),
    }
}

/// Vertical cross-section of the loaded volume (moment: 0 REF, 1 VEL, 2 ZDR, 3 RHO).
/// Parts: JSON (beam elevations), f32 values nx*nz (top row first).
#[unsafe(no_mangle)]
pub extern "C" fn of_level2_xsect(moment: u32, lat_a: f64, lon_a: f64, lat_b: f64, lon_b: f64, nx: u32, nz: u32, top_km: f64) -> *mut Blob {
    let name = ["REF", "VEL", "ZDR", "RHO"].get(moment as usize).copied().unwrap_or("REF");
    VOLUME.with(|cell| match cell.borrow().as_ref() {
        Some(v) => {
            let vals = v.cross_section(name, (lat_a, lon_a), (lat_b, lon_b), nx as usize, nz as usize, top_km);
            let elevs: Vec<String> = v.cuts_of(name).iter().map(|c| format!("{:.2}", c.elevation)).collect();
            blob([format!("{{\"beams\":[{}]}}", elevs.join(",")).into_bytes(), f32_bytes(&vals), vec![], vec![]])
        }
        None => blob([b"{\"error\":\"no volume loaded\"}".to_vec(), vec![], vec![], vec![]]),
    })
}

/// A 3D box of the loaded volume (moment: 0 REF, 1 VEL, 2 ZDR, 3 RHO) for
/// volume rendering: see [`crate::level2::Volume::grid3d`]. Parts: JSON
/// (box, value range, volume time), codes nxy * nxy * nz.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn of_level2_volume(moment: u32, lat: f64, lon: f64, half_km: f64, nxy: u32, nz: u32, top_km: f64, vmin: f32, vmax: f32) -> *mut Blob {
    let name = ["REF", "VEL", "ZDR", "RHO"].get(moment as usize).copied().unwrap_or("REF");
    VOLUME.with(|cell| match cell.borrow().as_ref() {
        Some(v) => {
            let codes = v.grid3d(name, lat, lon, half_km, nxy as usize, nz as usize, top_km, vmin, vmax);
            let cuts = v.cuts_of(name).len();
            let meta = format!(
                "{{\"lat\":{},\"lon\":{},\"half_km\":{},\"nxy\":{},\"nz\":{},\"top_km\":{},\"vmin\":{},\"vmax\":{},\"time\":{},\"site\":\"{}\",\"radar_lat\":{},\"radar_lon\":{},\"radar_km\":{},\"cuts\":{}}}",
                num(lat), num(lon), num(half_km), nxy, nz, num(top_km), num(vmin as f64), num(vmax as f64), num(v.time), esc(&v.site), num(v.lat), num(v.lon), num(v.height_m / 1000.0), cuts
            );
            blob([meta.into_bytes(), codes, vec![], vec![]])
        }
        None => blob([b"{\"error\":\"no volume loaded\"}".to_vec(), vec![], vec![], vec![]]),
    })
}

/// One cut of the loaded volume as a sweep the map renderer can draw.
/// Parts: JSON metadata, codes, lookup values (256 f32), lookup flags.
#[unsafe(no_mangle)]
pub extern "C" fn of_level2_cut(index: u32) -> *mut Blob {
    VOLUME.with(|cell| {
        let b = cell.borrow();
        let Some(v) = b.as_ref() else { return blob([b"{\"error\":\"no volume loaded\"}".to_vec(), vec![], vec![], vec![]]) };
        let Some(c) = v.cuts.get(index as usize) else { return blob([b"{\"error\":\"no such cut\"}".to_vec(), vec![], vec![], vec![]]) };
        let mut lut = [f32::NAN; 256];
        let mut flags = [1u8; 256];
        for i in 2..256 {
            lut[i] = (i as f32 - c.offset) / c.scale;
            flags[i] = 0;
        }
        if &c.moment == b"VEL" { flags[1] = 2; }
        let name = String::from_utf8_lossy(&c.moment).trim().to_string();
        let meta = format!(
            "{{\"code\":0,\"name\":\"Level II {}\",\"units\":\"\",\"categorical\":false,\"site\":\"{}\",\"lat\":{},\"lon\":{},\"height_ft\":{},\"vcp\":{},\"op_mode\":0,\"vol_time\":{},\"scan_time\":{},\"gen_time\":{},\"elevation\":{},\"elevation_num\":{},\"supplemental\":0,\"gate_km\":{},\"first_gate_km\":{},\"gates\":{},\"rows\":{},\"az0\":{},\"delta\":{},\"radials\":{},\"extra\":{{}}}}",
            name, esc(&v.site), num(v.lat), num(v.lon), num(v.height_m * 3.28084), v.vcp, num(v.time), num(c.time), num(c.time), num(c.elevation), c.number,
            num(c.gate_km), num(c.first_km), c.gates, c.rows, num(c.az0), num(c.delta), c.rows
        );
        blob([meta.into_bytes(), c.codes.clone(), f32_bytes(&lut), flags.to_vec()])
    })
}

/// The moon at Unix time `now` from one place (see [`crate::moon`]). Parts:
/// JSON with the phase angle, name, lit part, next phases, and rises and sets.
#[unsafe(no_mangle)]
pub extern "C" fn of_moon(now: f64, lat: f64, lon: f64, days: f64, phases: u32) -> *mut Blob {
    let m = crate::moon::moon(now, lat, lon, days.clamp(0.0, 60.0), phases.min(64) as usize);
    let list: Vec<String> = m.phases.iter().map(|p| format!("{{\"time\":{:.0},\"quarter\":{},\"km\":{:.0}}}", p.time, p.quarter, p.distance_km)).collect();
    let events: Vec<String> = m.events.iter().map(|e| format!("{{\"time\":{:.0},\"rise\":{}}}", e.time, e.rise)).collect();
    let j = format!(
        "{{\"angle\":{:.3},\"name\":\"{}\",\"lit\":{:.4},\"up\":{},\"phases\":[{}],\"events\":[{}]}}",
        m.angle, crate::moon::name(m.angle), m.lit, m.up, list.join(","), events.join(",")
    );
    blob([j.into_bytes(), vec![], vec![], vec![]])
}
