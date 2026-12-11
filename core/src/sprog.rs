//! Rain nowcast, version 2: dense multi-frame motion, scale-dependent decay
//! (S-PROG) and local Lagrangian probabilities.
//!
//! The method follows the operational radar nowcasting literature:
//!
//! 1. **Grids.** The last few low-tilt scans are averaged onto a Cartesian grid
//!    (2 km) around the radar, in dBZ, with "no echo" set to [`Z0`].
//! 2. **Motion** is a dense field that minimises, over every pair of scans,
//!    the difference between the newest scan and each older scan carried
//!    forward, plus a smoothness penalty. This is the objective of
//!    variational echo tracking (VET, Laroche & Zawadzki 1995; used by MAPLE
//!    and pySTEPS), solved coarse to fine with Horn–Schunck iterations and
//!    image warping. Using three or four scans 10–15 minutes apart, not two
//!    scans 4 minutes apart, keeps sub-cell rounding from turning into large
//!    speed and direction errors an hour out.
//! 3. **Scale-dependent predictability (S-PROG**, Seed 2003; Germann &
//!    Zawadzki 2002). The newest grid is split with an FFT into eight scale
//!    bands from ~1000 km down to ~5 km. How fast each band loses its pattern
//!    is measured from the scans themselves (correlation with the older scans
//!    after correcting for motion), and each band fades with its own
//!    lifetime. Small showers that can't be predicted an hour out are
//!    smoothed away instead of being moved, intact, to the wrong place, while
//!    large rain shields keep their shape for hours.
//! 4. **Probability matching.** Fading the small scales lowers peaks, so each
//!    forecast's values are remapped to the newest scan's distribution: the
//!    rain area and intensities stay realistic.
//! 5. **Extrapolation** is semi-Lagrangian along backward trajectories (RK2
//!    steps through the steady motion field), sampled once per lead time so
//!    the field isn't blurred step after step.
//! 6. **Probabilities** use the local Lagrangian method (Germann & Zawadzki
//!    2004): the chance of rain at a point is the fraction of rainy cells in a
//!    neighbourhood around where its air is coming from, with a neighbourhood
//!    that grows with lead time to cover the growing position error.
//!
//! Like any extrapolation nowcast it can't start new storms or grow existing
//! ones; the app labels it as a forecast.

use crate::geo;
use crate::nowcast::{Motion, Polar};

/// "No echo" value (dBZ) used inside the grids: a little below [`ZMIN`], as
/// in pySTEPS, so gaps in patchy light rain or snow don't drag area means
/// far below the threshold.
pub const Z0: f32 = 3.0;
/// Echoes weaker than this (dBZ) aren't forecast.
pub const ZMIN: f32 = 8.0;
/// Probability thresholds (dBZ): any precipitation, rain, heavy rain.
pub const PROB_THRESHOLDS: [f32; 3] = [12.0, 20.0, 40.0];

/// A square grid centred on the radar, `n` cells of `cell` km; cell (i, j)
/// has its centre at x = -half + (i + 0.5) * cell, y likewise (j grows north).
#[derive(Clone)]
pub struct Field {
    pub n: usize,
    pub cell: f64,
    pub half: f64,
    pub data: Vec<f32>,
}

impl Field {
    /// Bilinear value at fractional cell coordinates (cell centres at integers).
    fn sample(&self, fx: f64, fy: f64) -> f32 {
        bilinear(&self.data, self.n, fx, fy)
    }

    /// Cell coordinates of the point (x, y) km.
    fn coords(&self, x: f64, y: f64) -> (f64, f64) {
        ((x + self.half) / self.cell - 0.5, (y + self.half) / self.cell - 0.5)
    }

    /// Whether cell (i, j) is inside the radar's circle of view.
    fn inside(&self, i: usize, j: usize) -> bool {
        let x = -self.half + (i as f64 + 0.5) * self.cell;
        let y = -self.half + (j as f64 + 0.5) * self.cell;
        x * x + y * y <= self.half * self.half
    }
}

fn bilinear(d: &[f32], n: usize, fx: f64, fy: f64) -> f32 {
    let m = (n - 1) as f64;
    let (fx, fy) = (fx.clamp(0.0, m), fy.clamp(0.0, m));
    let (i0, j0) = (fx.floor() as usize, fy.floor() as usize);
    let (i1, j1) = ((i0 + 1).min(n - 1), (j0 + 1).min(n - 1));
    let (tx, ty) = ((fx - i0 as f64) as f32, (fy - j0 as f64) as f32);
    let a = d[j0 * n + i0] * (1.0 - tx) + d[j0 * n + i1] * tx;
    let b = d[j1 * n + i0] * (1.0 - tx) + d[j1 * n + i1] * tx;
    a * (1.0 - ty) + b * ty
}

/// Average a sweep over each cell (3 x 3 sub-samples, in linear reflectivity
/// so patchy echoes aren't diluted in dB) onto a grid of half-width `half`
/// km. Missing gates and echoes below [`ZMIN`] count as none; cells whose
/// mean is below [`ZMIN`] become [`Z0`].
pub fn grid_sweep(p: &Polar, cell: f64, half: f64) -> Field {
    let n = (2.0 * half / cell).ceil() as usize;
    let half = n as f64 * cell / 2.0;
    let max_ground = geo::ground_range_km(p.first_km + p.gates as f64 * p.gate_km, p.elev);
    // Ground -> gate lookup (0.1 km steps) so sampling needs no trig per point.
    let step = 0.1;
    let nt = (half * 1.5 / step) as usize + 2;
    let gate_of: Vec<i32> = (0..nt)
        .map(|i| {
            let g = ((geo::slant_range_km(i as f64 * step, p.elev) - p.first_km) / p.gate_km).floor();
            if g >= 0.0 && (g as usize) < p.gates { g as i32 } else { -1 }
        })
        .collect();
    let mut data = vec![Z0; n * n];
    let sub = [-1.0 / 3.0, 0.0, 1.0 / 3.0];
    for j in 0..n {
        for i in 0..n {
            let (cx, cy) = (-half + (i as f64 + 0.5) * cell, -half + (j as f64 + 0.5) * cell);
            if cx * cx + cy * cy > max_ground * max_ground {
                continue;
            }
            let mut sum = 0f32;
            for &oy in &sub {
                for &ox in &sub {
                    let (x, y) = (cx + ox * cell, cy + oy * cell);
                    let k = ((x * x + y * y).sqrt() / step).round() as usize;
                    let g = *gate_of.get(k).unwrap_or(&-1);
                    let mut v = 0f32;
                    if g >= 0 {
                        let az = x.atan2(y).to_degrees();
                        let row = (((az - p.az0) / p.delta).floor() as i64).rem_euclid(p.rows as i64) as usize;
                        let z = p.lut[p.codes[row * p.gates + g as usize] as usize];
                        if z.is_finite() && z >= ZMIN {
                            v = 10f32.powf(z / 10.0);
                        }
                    }
                    sum += v;
                }
            }
            let z = 10.0 * (sum / 9.0).max(1e-9).log10();
            data[j * n + i] = if z >= ZMIN { z } else { Z0 };
        }
    }
    Field { n, cell, half, data }
}

// ------------------------------------------------------------------ motion

fn gauss_smooth(d: &[f32], n: usize, sigma: f64) -> Vec<f32> {
    let r = (sigma * 2.5).ceil() as i64;
    let k: Vec<f32> = (-r..=r).map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp() as f32).collect();
    let ks: f32 = k.iter().sum();
    let mut tmp = vec![0f32; n * n];
    let mut out = vec![0f32; n * n];
    let ni = n as i64;
    for j in 0..n {
        for i in 0..n {
            let mut s = 0f32;
            for (t, w) in k.iter().enumerate() {
                let ii = (i as i64 + t as i64 - r).clamp(0, ni - 1) as usize;
                s += d[j * n + ii] * w;
            }
            tmp[j * n + i] = s / ks;
        }
    }
    for j in 0..n {
        for i in 0..n {
            let mut s = 0f32;
            for (t, w) in k.iter().enumerate() {
                let jj = (j as i64 + t as i64 - r).clamp(0, ni - 1) as usize;
                s += tmp[jj * n + i] * w;
            }
            out[j * n + i] = s / ks;
        }
    }
    out
}

fn downsample(d: &[f32], n: usize) -> (Vec<f32>, usize) {
    let m = n.div_ceil(2);
    let mut out = vec![0f32; m * m];
    for j in 0..m {
        for i in 0..m {
            let mut s = 0f32;
            let mut c = 0f32;
            for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (ii, jj) = (2 * i + a, 2 * j + b);
                if ii < n && jj < n {
                    s += d[jj * n + ii];
                    c += 1.0;
                }
            }
            out[j * m + i] = s / c;
        }
    }
    (out, m)
}

/// Settings for the motion solver.
#[derive(Clone, Copy, Debug)]
pub struct FlowParams {
    /// Smoothness weight (larger = smoother motion field).
    pub alpha: f32,
    /// Warps per pyramid level.
    pub warps: usize,
    /// Gauss–Seidel sweeps per warp.
    pub iters: usize,
    /// Pre-smoothing of each scan, in cells.
    pub sigma: f64,
    /// Finest pyramid level solved (0 = full resolution, 1 = half, ...);
    /// motion is smooth, so solving coarser and upsampling saves time.
    pub finest: usize,
}

impl Default for FlowParams {
    fn default() -> Self {
        FlowParams { alpha: 12.0, warps: 3, iters: 40, sigma: 1.0, finest: 1 }
    }
}

/// Dense motion (cells per minute, x east and y north) that carries each
/// older grid onto the newest. `ages` are minutes before the newest grid for
/// each of `older` (all on the same grid as `newest`).
pub fn dense_flow(newest: &Field, older: &[&Field], ages: &[f64], prm: FlowParams) -> (Vec<f32>, Vec<f32>) {
    let n0 = newest.n;
    // Tracking works on rain only, with cores capped so a few hail cores
    // don't dominate, and lightly smoothed.
    let prep = |f: &Field| -> Vec<f32> {
        let d: Vec<f32> = f.data.iter().map(|&z| z.clamp(Z0, 50.0) - Z0).collect();
        gauss_smooth(&d, n0, prm.sigma)
    };
    let mut pyr_new = vec![(prep(newest), n0)];
    let mut pyr_old: Vec<Pyramid> = older.iter().map(|f| vec![(prep(f), n0)]).collect();
    while pyr_new.last().unwrap().1 > 24 {
        let (d, n) = pyr_new.last().unwrap();
        pyr_new.push(downsample(d, *n));
        for p in pyr_old.iter_mut() {
            let (d, n) = p.last().unwrap();
            let next = downsample(d, *n);
            p.push(next);
        }
    }
    let levels = pyr_new.len();
    let top = levels - 1;
    let zero = vec![0f32; pyr_new[top].1.pow(2)];
    // Pass 1: the closest pair of scans, coarse to fine from rest.
    let nearest = (0..ages.len()).min_by(|&a, &b| ages[a].partial_cmp(&ages[b]).unwrap()).unwrap();
    let bottom = prm.finest.min(top);
    let (mut u, mut v) = flow_pass(&pyr_new, &pyr_old, ages, &[nearest], top, bottom, zero.clone(), zero, prm);
    if ages.len() > 1 {
        // Pass 2: every scan together, refined at the finest level from
        // pass 1. The longer baseline pins speed and direction down better;
        // starting close to the answer keeps the far-apart scans'
        // linearisation valid.
        let all: Vec<usize> = (0..ages.len()).collect();
        (u, v) = flow_pass(&pyr_new, &pyr_old, ages, &all, bottom, bottom, u, v, prm);
    }
    for lev in (0..bottom).rev() {
        u = upsample(&u, pyr_new[lev + 1].1, pyr_new[lev].1);
        v = upsample(&v, pyr_new[lev + 1].1, pyr_new[lev].1);
    }
    (u, v)
}

/// Motion on the next finer level (values double as cells halve).
fn upsample(c: &[f32], nc: usize, n: usize) -> Vec<f32> {
    let mut out = vec![0f32; n * n];
    for j in 0..n {
        for i in 0..n {
            out[j * n + i] = 2.0 * bilinear(c, nc, (i as f64 - 0.5) / 2.0, (j as f64 - 0.5) / 2.0);
        }
    }
    out
}

type Pyramid = Vec<(Vec<f32>, usize)>;

/// Coarse-to-fine motion from pyramid level `top` down to level `bottom`,
/// using the older scans listed in `sel`.
#[allow(clippy::too_many_arguments)]
fn flow_pass(pyr_new: &Pyramid, pyr_old: &[Pyramid], ages: &[f64], sel: &[usize], top: usize, bottom: usize, mut u: Vec<f32>, mut v: Vec<f32>, prm: FlowParams) -> (Vec<f32>, Vec<f32>) {
    let a2 = prm.alpha * prm.alpha;
    for lev in (bottom..=top).rev() {
        let (ref fnew, n) = pyr_new[lev];
        if lev != top {
            u = upsample(&u, pyr_new[lev + 1].1, n);
            v = upsample(&v, pyr_new[lev + 1].1, n);
        }
        for _ in 0..prm.warps {
            // Linearise each pair around the current motion: A V = b.
            let mut axx = vec![0f32; n * n];
            let mut axy = vec![0f32; n * n];
            let mut ayy = vec![0f32; n * n];
            let mut bx = vec![0f32; n * n];
            let mut by = vec![0f32; n * n];
            for &k in sel {
                let fo = &pyr_old[k][lev].0;
                let dt = ages[k] as f32;
                // Older scan carried forward with the current motion.
                let mut w = vec![0f32; n * n];
                for j in 0..n {
                    for i in 0..n {
                        let c = j * n + i;
                        w[c] = bilinear(fo, n, i as f64 - (u[c] * dt) as f64, j as f64 - (v[c] * dt) as f64);
                    }
                }
                for j in 0..n {
                    for i in 0..n {
                        let c = j * n + i;
                        let (il, ir) = (i.saturating_sub(1), (i + 1).min(n - 1));
                        let (jd, ju) = (j.saturating_sub(1), (j + 1).min(n - 1));
                        // Gradient of the warped image.
                        let gx = 0.5 * (w[j * n + ir] - w[j * n + il]) / (ir - il).max(1) as f32 * 2.0;
                        let gy = 0.5 * (w[ju * n + i] - w[jd * n + i]) / (ju - jd).max(1) as f32 * 2.0;
                        // new = warped - dt g.(V - V0), so dt g.V = dt g.V0 - r
                        // with r = new - warped.
                        let r = fnew[c] - w[c];
                        let (px, py) = (dt * gx, dt * gy);
                        let cst = px * u[c] + py * v[c] - r;
                        // Robust (Charbonnier) weight: where the scans don't
                        // match at all (new or dying echo, or a warp that is
                        // far off), the linear model is no guide.
                        let wt = 1.0 / (1.0 + (r / 4.0).powi(2)).sqrt();
                        axx[c] += wt * px * px;
                        axy[c] += wt * px * py;
                        ayy[c] += wt * py * py;
                        bx[c] += wt * px * cst;
                        by[c] += wt * py * cst;
                    }
                }
            }
            // Gauss–Seidel (over-relaxed) on (A + a2 I) V = a2 avg(V) + b.
            let omega: f32 = 1.6;
            let (u0, v0) = (u.clone(), v.clone());
            for _ in 0..prm.iters {
                for j in 0..n {
                    for i in 0..n {
                        let c = j * n + i;
                        let (il, ir) = (i.saturating_sub(1), (i + 1).min(n - 1));
                        let (jd, ju) = (j.saturating_sub(1), (j + 1).min(n - 1));
                        let ub = 0.25 * (u[j * n + il] + u[j * n + ir] + u[jd * n + i] + u[ju * n + i]);
                        let vb = 0.25 * (v[j * n + il] + v[j * n + ir] + v[jd * n + i] + v[ju * n + i]);
                        let (m11, m12, m22) = (axx[c] + a2, axy[c], ayy[c] + a2);
                        let (r1, r2) = (a2 * ub + bx[c], a2 * vb + by[c]);
                        let det = m11 * m22 - m12 * m12;
                        let nu = (m22 * r1 - m12 * r2) / det;
                        let nv = (m11 * r2 - m12 * r1) / det;
                        u[c] += omega * (nu - u[c]);
                        v[c] += omega * (nv - v[c]);
                    }
                }
            }
            // Trust region: one warp may move the closest scan by one cell at most.
            let lim = 1.0 / sel.iter().map(|&k| ages[k]).fold(f64::INFINITY, f64::min).max(0.5) as f32;
            for c in 0..n * n {
                let (du, dv) = (u[c] - u0[c], v[c] - v0[c]);
                let d = (du * du + dv * dv).sqrt();
                if d > lim {
                    u[c] = u0[c] + du * lim / d;
                    v[c] = v0[c] + dv * lim / d;
                }
            }
        }
    }
    (u, v)
}

// ------------------------------------------------------------------ FFT

struct Fft {
    n: usize,
    cos: Vec<f32>,
    sin: Vec<f32>,
    rev: Vec<usize>,
}

impl Fft {
    fn new(n: usize) -> Self {
        let bits = n.trailing_zeros();
        let rev = (0..n).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect();
        let (cos, sin) = (0..n / 2)
            .map(|k| {
                let a = -2.0 * std::f64::consts::PI * k as f64 / n as f64;
                (a.cos() as f32, a.sin() as f32)
            })
            .unzip();
        Fft { n, cos, sin, rev }
    }

    /// In-place 1-D transform of strided data (inverse unscaled).
    fn run(&self, re: &mut [f32], im: &mut [f32], inverse: bool) {
        let n = self.n;
        for i in 0..n {
            let j = self.rev[i];
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let sgn = if inverse { -1.0 } else { 1.0 };
        let mut len = 2;
        while len <= n {
            let step = n / len;
            for s in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let (wr, wi) = (self.cos[k * step], sgn * self.sin[k * step]);
                    let (a, b) = (s + k, s + k + len / 2);
                    let (xr, xi) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                    re[b] = re[a] - xr;
                    im[b] = im[a] - xi;
                    re[a] += xr;
                    im[a] += xi;
                }
            }
            len <<= 1;
        }
    }

    fn run2d(&self, re: &mut [f32], im: &mut [f32], inverse: bool) {
        let n = self.n;
        for j in 0..n {
            self.run(&mut re[j * n..(j + 1) * n], &mut im[j * n..(j + 1) * n], inverse);
        }
        let (mut cr, mut ci) = (vec![0f32; n], vec![0f32; n]);
        for i in 0..n {
            for j in 0..n {
                cr[j] = re[j * n + i];
                ci[j] = im[j * n + i];
            }
            self.run(&mut cr, &mut ci, inverse);
            for j in 0..n {
                re[j * n + i] = cr[j];
                im[j * n + i] = ci[j];
            }
        }
        if inverse {
            let s = 1.0 / (n * n) as f32;
            re.iter_mut().for_each(|x| *x *= s);
            im.iter_mut().for_each(|x| *x *= s);
        }
    }
}

/// Spectrum of a grid zero-padded (with [`Z0`]) into an `m` x `m` square.
fn spectrum(f: &Field, m: usize, fft: &Fft) -> (Vec<f32>, Vec<f32>) {
    let mut re = vec![Z0; m * m];
    let mut im = vec![0f32; m * m];
    let o = (m - f.n) / 2;
    for j in 0..f.n {
        re[(j + o) * m + o..(j + o) * m + o + f.n].copy_from_slice(&f.data[j * f.n..(j + 1) * f.n]);
    }
    fft.run2d(&mut re, &mut im, false);
    (re, im)
}

/// Gaussian band-pass weights in log wavenumber (as in pySTEPS), normalised
/// to sum to one at every wavenumber. Returns weights per level for each
/// spectral index, and each level's central wavenumber (cycles per domain).
fn cascade_weights(m: usize, levels: usize) -> (Vec<Vec<f32>>, Vec<f64>) {
    let q = (0.5 * m as f64).powf(1.0 / (levels - 1) as f64);
    let mut centres = vec![1.0];
    for l in 1..levels {
        centres.push(0.5 * (q.powi(l as i32 - 1) + q.powi(l as i32)));
    }
    let s = 0.5f64;
    let mut w = vec![vec![0f32; m * m]; levels];
    for j in 0..m {
        let ky = if j < m / 2 { j as f64 } else { j as f64 - m as f64 };
        for i in 0..m {
            let kx = if i < m / 2 { i as f64 } else { i as f64 - m as f64 };
            let r = (kx * kx + ky * ky).sqrt();
            let lr = if r > 0.0 { r.ln() } else { 0.0 };
            let raw: Vec<f64> = centres.iter().map(|c| (-(lr - c.ln()).powi(2) / (2.0 * s * s)).exp()).collect();
            let sum: f64 = raw.iter().sum();
            for l in 0..levels {
                w[l][j * m + i] = if r == 0.0 { (l == 0) as u8 as f32 } else { (raw[l] / sum) as f32 };
            }
        }
    }
    (w, centres)
}

// ------------------------------------------------------------------ nowcast

/// One forecast lead time on the grid.
pub struct Lead {
    pub seconds: f64,
    /// Forecast dBZ on the grid ([`Z0`] = nothing).
    pub field: Field,
    /// Local Lagrangian probability (0–100) of reaching each of
    /// [`PROB_THRESHOLDS`], on a grid of `prob_n` cells of `prob_cell` km.
    pub prob: [Vec<u8>; 3],
}

pub struct Scale {
    /// Typical wavelength of the band, km.
    pub km: f64,
    /// Correlation lifetime of the band, minutes.
    pub lifetime_min: f64,
}

pub struct Forecast {
    pub motion: Motion,
    pub rain_cells: usize,
    pub scales: Vec<Scale>,
    pub leads: Vec<Lead>,
    pub prob_n: usize,
    pub prob_cell: f64,
    pub half: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub cell: f64,
    pub flow: FlowParams,
    /// Fade small scales with lead time (S-PROG). Off = plain Lagrangian persistence.
    pub cascade: bool,
    /// Remap forecast values onto the newest scan's distribution.
    pub prob_match: bool,
    /// Neighbourhood half-width for probabilities: `km0 + km_per_min * lead`.
    pub prob_km0: f64,
    pub prob_km_per_min: f64,
    /// Motion (km/s east, north) to use when there's too little rain to track.
    pub fallback: Option<(f64, f64)>,
}

impl Default for Options {
    fn default() -> Self {
        Options { cell: 2.0, flow: FlowParams::default(), cascade: true, prob_match: true, prob_km0: 2.0, prob_km_per_min: 0.7, fallback: None }
    }
}

/// Nowcast from scans `frames` (oldest first) taken at `times` (Unix s), for
/// `leads` seconds after the newest.
pub fn forecast(frames: &[Polar], times: &[f64], leads: &[f64], opt: Options) -> Forecast {
    let k = frames.len() - 1;
    let newest = &frames[k];
    let half = geo::ground_range_km(newest.first_km + newest.gates as f64 * newest.gate_km, newest.elev).min(460.0);
    let grids: Vec<Field> = frames.iter().map(|p| grid_sweep(p, opt.cell, half)).collect();
    let cur = &grids[k];
    let (n, cell) = (cur.n, cur.cell);
    let half = cur.half;
    let rain_cells = cur.data.iter().filter(|&&z| z >= 15.0).count();

    // ---- motion (cells per minute)
    let ages: Vec<f64> = (0..k).map(|i| (times[k] - times[i]) / 60.0).collect();
    let older: Vec<&Field> = grids[..k].iter().collect();
    let enough_rain = rain_cells as f64 * cell * cell > 400.0;
    let (u, v) = if k > 0 && enough_rain {
        dense_flow(cur, &older, &ages, opt.flow)
    } else {
        let (fu, fv) = opt.fallback.unwrap_or((0.0, 0.0));
        let (cu, cv) = ((fu * 60.0 / cell) as f32, (fv * 60.0 / cell) as f32);
        (vec![cu; n * n], vec![cv; n * n])
    };
    let to_kms = (cell / 60.0) as f32;
    let motion = Motion {
        nb: n,
        spacing: cell,
        half,
        u: u.iter().map(|x| x * to_kms).collect(),
        v: v.iter().map(|x| x * to_kms).collect(),
        valid: if enough_rain { rain_cells } else { 0 },
    };

    // ---- scale lifetimes from the older scans carried forward (Lagrangian frame)
    let m = n.next_power_of_two();
    let levels = 8.min(m.trailing_zeros() as usize);
    let fft = Fft::new(m);
    let (w, centres) = cascade_weights(m, levels);
    let (cr, ci) = spectrum(cur, m, &fft);
    let mut lifetimes = vec![f64::INFINITY; levels];
    if opt.cascade && k > 0 && enough_rain {
        let mut lags: Vec<(f64, Vec<f64>)> = vec![];
        for i in 0..k {
            let dt = ages[i] as f32;
            let mut wf = cur.clone();
            for j in 0..n {
                for ii in 0..n {
                    let c = j * n + ii;
                    wf.data[c] = grids[i].sample(ii as f64 - (u[c] * dt) as f64, j as f64 - (v[c] * dt) as f64);
                }
            }
            let (pr, pi) = spectrum(&wf, m, &fft);
            // Correlation per band from the spectra (Parseval), mean excluded.
            let corr = (0..levels)
                .map(|l| {
                    let (mut sab, mut saa, mut sbb) = (0f64, 0f64, 0f64);
                    for s in 1..m * m {
                        let ww = (w[l][s] * w[l][s]) as f64;
                        if ww < 1e-6 {
                            continue;
                        }
                        sab += ww * (cr[s] as f64 * pr[s] as f64 + ci[s] as f64 * pi[s] as f64);
                        saa += ww * (cr[s] as f64 * cr[s] as f64 + ci[s] as f64 * ci[s] as f64);
                        sbb += ww * (pr[s] as f64 * pr[s] as f64 + pi[s] as f64 * pi[s] as f64);
                    }
                    if saa > 0.0 && sbb > 0.0 { sab / (saa * sbb).sqrt() } else { 0.0 }
                })
                .collect();
            lags.push((ages[i], corr));
        }
        for (l, life) in lifetimes.iter_mut().enumerate() {
            // Fit rho(t) = exp(-t / T) through the measured lags.
            let (mut num, mut den) = (0f64, 0f64);
            for (age, corr) in &lags {
                let g = corr[l].clamp(1e-3, 0.9995);
                num += age * age;
                den += -age * g.ln();
            }
            *life = (num / den.max(1e-9)).clamp(1.0, 2000.0);
        }
        // Larger scales never fade faster than smaller ones.
        for l in (0..levels - 1).rev() {
            lifetimes[l] = lifetimes[l].max(lifetimes[l + 1]);
        }
    }
    let scales = (0..levels)
        .map(|l| Scale { km: m as f64 * cell / centres[l], lifetime_min: lifetimes[l] })
        .collect();

    // Observed distribution inside the radar's view, for probability matching.
    let inside: Vec<usize> = (0..n * n).filter(|&c| cur.inside(c % n, c / n)).collect();
    let mut observed: Vec<f32> = inside.iter().map(|&c| cur.data[c]).collect();
    observed.sort_by(|a, b| a.partial_cmp(b).unwrap());

    // Summed-area tables of the rain indicators, for probabilities.
    let sats: Vec<Vec<u32>> = PROB_THRESHOLDS
        .iter()
        .map(|&t| {
            let mut s = vec![0u32; (n + 1) * (n + 1)];
            for j in 0..n {
                let mut row = 0u32;
                for i in 0..n {
                    row += (cur.data[j * n + i] >= t) as u32;
                    s[(j + 1) * (n + 1) + i + 1] = s[j * (n + 1) + i + 1] + row;
                }
            }
            s
        })
        .collect();
    let pn = n.div_ceil(2);
    let pcell = cell * 2.0;

    // ---- leads: backward trajectories, stepped through the steady motion.
    let mut order: Vec<usize> = (0..leads.len()).collect();
    order.sort_by(|a, b| leads[*a].partial_cmp(&leads[*b]).unwrap());
    let mut px: Vec<f32> = (0..n * n).map(|c| (c % n) as f32).collect();
    let mut py: Vec<f32> = (0..n * n).map(|c| (c / n) as f32).collect();
    let mut t_done = 0f64;
    let mut out: Vec<Option<Lead>> = (0..leads.len()).map(|_| None).collect();
    let src_inside = |x: f32, y: f32| {
        let (xx, yy) = (-half + (x as f64 + 0.5) * cell, -half + (y as f64 + 0.5) * cell);
        xx * xx + yy * yy <= half * half
    };
    for &li in &order {
        let target = leads[li] / 60.0;
        while t_done < target - 1e-6 {
            let h = (target - t_done).min(2.0) as f32;
            for c in 0..n * n {
                let (x, y) = (px[c] as f64, py[c] as f64);
                let (u1, v1) = (bilinear(&u, n, x, y), bilinear(&v, n, x, y));
                let (mx, my) = (x - (u1 * h / 2.0) as f64, y - (v1 * h / 2.0) as f64);
                let (u2, v2) = (bilinear(&u, n, mx, my), bilinear(&v, n, mx, my));
                px[c] -= u2 * h;
                py[c] -= v2 * h;
            }
            t_done += h as f64;
        }
        // Lagrangian forecast: each band fades with its own lifetime.
        let lag: Field = if opt.cascade && lifetimes.iter().any(|t| t.is_finite()) {
            let rho: Vec<f32> = lifetimes.iter().map(|t| (-target / t).exp() as f32).collect();
            let (mut re, mut im) = (cr.clone(), ci.clone());
            for s in 1..m * m {
                let h: f32 = (0..levels).map(|l| rho[l] * w[l][s]).sum();
                re[s] *= h;
                im[s] *= h;
            }
            fft.run2d(&mut re, &mut im, true);
            let o = (m - n) / 2;
            let mut f = cur.clone();
            for j in 0..n {
                f.data[j * n..(j + 1) * n].copy_from_slice(&re[(j + o) * m + o..(j + o) * m + o + n]);
            }
            if opt.prob_match {
                let mut idx = inside.clone();
                idx.sort_by(|a, b| f.data[*a].partial_cmp(&f.data[*b]).unwrap());
                for (r, &c) in idx.iter().enumerate() {
                    f.data[c] = observed[r];
                }
            }
            f
        } else {
            cur.clone()
        };
        // Extrapolate.
        let mut field = cur.clone();
        for c in 0..n * n {
            field.data[c] = if src_inside(px[c], py[c]) { lag.sample(px[c] as f64, py[c] as f64) } else { Z0 };
        }
        // Local Lagrangian probabilities on the coarser grid.
        let r = ((opt.prob_km0 + opt.prob_km_per_min * target) / cell).round().max(0.0) as i64;
        let prob: [Vec<u8>; 3] = std::array::from_fn(|t| {
            let s = &sats[t];
            let mut p = vec![0u8; pn * pn];
            for j in 0..pn {
                for i in 0..pn {
                    // Mean source position of the 2 x 2 fine cells.
                    let (mut sx, mut sy, mut sc) = (0f32, 0f32, 0f32);
                    for (a, b) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (ii, jj) = (2 * i + a, 2 * j + b);
                        if ii < n && jj < n {
                            sx += px[jj * n + ii];
                            sy += py[jj * n + ii];
                            sc += 1.0;
                        }
                    }
                    let (sx, sy) = (sx / sc, sy / sc);
                    if !src_inside(sx, sy) {
                        p[j * pn + i] = 255; // unknown
                        continue;
                    }
                    let (cx, cy) = (sx.round() as i64, sy.round() as i64);
                    let (x0, x1) = ((cx - r).clamp(0, n as i64), (cx + r + 1).clamp(0, n as i64));
                    let (y0, y1) = ((cy - r).clamp(0, n as i64), (cy + r + 1).clamp(0, n as i64));
                    let area = ((x1 - x0) * (y1 - y0)).max(1) as f64;
                    let at = |x: i64, y: i64| s[y as usize * (n + 1) + x as usize] as i64;
                    let cnt = at(x1, y1) - at(x0, y1) - at(x1, y0) + at(x0, y0);
                    p[j * pn + i] = (100.0 * cnt as f64 / area).round() as u8;
                }
            }
            p
        });
        out[li] = Some(Lead { seconds: leads[li], field, prob });
    }
    Forecast {
        motion,
        rain_cells,
        scales,
        leads: out.into_iter().map(|x| x.unwrap()).collect(),
        prob_n: pn,
        prob_cell: pcell,
        half,
    }
}

/// Polar layout for forecast sweeps: 0.5° radials, 0.5 km gates.
pub struct PolarLayout {
    pub rows: usize,
    pub gates: usize,
    pub gate_km: f64,
    pub first_km: f64,
    pub az0: f64,
    pub delta: f64,
    pub elev: f64,
}

impl PolarLayout {
    pub fn for_forecast(f: &Forecast, elev: f64) -> Self {
        let max_slant = geo::slant_range_km(f.half, elev);
        PolarLayout { rows: 720, gates: (max_slant / 0.5).ceil() as usize, gate_km: 0.5, first_km: 0.0, az0: 0.0, delta: 0.5, elev }
    }
}

/// Resample a forecast grid into a polar layout as byte codes, using
/// `encode(dBZ) -> code` (0 for nothing).
pub fn to_polar(f: &Field, lay: &PolarLayout, encode: impl Fn(f32) -> u8) -> Vec<u8> {
    let mut out = vec![0u8; lay.rows * lay.gates];
    let grounds: Vec<f64> = (0..lay.gates)
        .map(|g| geo::ground_range_km(lay.first_km + (g as f64 + 0.5) * lay.gate_km, lay.elev))
        .collect();
    for row in 0..lay.rows {
        let az = (lay.az0 + (row as f64 + 0.5) * lay.delta).to_radians();
        let (s, c) = az.sin_cos();
        for (g, &ground) in grounds.iter().enumerate() {
            if ground > f.half {
                break;
            }
            let (fx, fy) = f.coords(ground * s, ground * c);
            let z = f.sample(fx, fy);
            if z >= ZMIN {
                out[row * lay.gates + g] = encode(z);
            }
        }
    }
    out
}

/// Encoder for a sweep's code table: the code whose value is nearest.
pub fn encoder(lut: &[f32]) -> impl Fn(f32) -> u8 + '_ {
    let mut codes: Vec<(f32, u8)> = lut.iter().enumerate().filter(|(_, v)| v.is_finite()).map(|(c, &v)| (v, c as u8)).collect();
    codes.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    move |z: f32| {
        if codes.is_empty() {
            return 0;
        }
        let i = codes.partition_point(|&(v, _)| v < z);
        let best = match i {
            0 => 0,
            i if i >= codes.len() => codes.len() - 1,
            i => if (codes[i].0 - z).abs() < (z - codes[i - 1].0).abs() { i } else { i - 1 },
        };
        codes[best].1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sweep(blobs: &[(f64, f64, f64, f64)]) -> (Vec<u8>, Vec<f32>) {
        let (rows, gates, gate_km) = (360usize, 920usize, 0.25);
        let mut lut = vec![f32::NAN; 256];
        for (c, v) in lut.iter_mut().enumerate().skip(2) {
            *v = -32.0 + (c - 2) as f32 * 0.5;
        }
        let mut codes = vec![0u8; rows * gates];
        for r in 0..rows {
            let az = ((r as f64 + 0.5) * 1.0).to_radians();
            for g in 0..gates {
                let rng = (g as f64 + 0.5) * gate_km;
                let (x, y) = (rng * az.sin(), rng * az.cos());
                let mut dbz = 0.0f64;
                for &(bx, by, peak, size) in blobs {
                    let d2 = (x - bx).powi(2) + (y - by).powi(2);
                    dbz = dbz.max(peak * (-d2 / (2.0 * size * size)).exp());
                }
                if dbz >= 10.0 {
                    codes[r * gates + g] = ((dbz + 32.0) / 0.5) as u8 + 2;
                }
            }
        }
        (codes, lut)
    }

    fn polar<'a>(codes: &'a [u8], lut: &'a [f32]) -> Polar<'a> {
        Polar { codes, lut, rows: 360, gates: 920, gate_km: 0.25, first_km: 0.0, az0: 0.0, delta: 1.0, elev: 0.0 }
    }

    #[test]
    fn fft_round_trip() {
        let fft = Fft::new(64);
        let orig: Vec<f32> = (0..64 * 64).map(|i| ((i * 37 % 101) as f32).sin()).collect();
        let (mut re, mut im) = (orig.clone(), vec![0f32; 64 * 64]);
        fft.run2d(&mut re, &mut im, false);
        fft.run2d(&mut re, &mut im, true);
        for (a, b) in re.iter().zip(&orig) {
            assert!((a - b).abs() < 1e-4);
        }
    }

    #[test]
    fn cascade_weights_sum_to_one() {
        let (w, _) = cascade_weights(128, 7);
        for s in 0..128 * 128 {
            let sum: f32 = w.iter().map(|l| l[s]).sum();
            assert!((sum - 1.0).abs() < 1e-4);
        }
    }

    /// Storms moving 3 km east and 2 km north every 5 minutes (43 km/h).
    #[test]
    fn tracks_and_moves_storms() {
        let (du, dv) = (3.0, 2.0);
        let base = [(-60.0, 20.0, 52.0, 14.0), (40.0, -50.0, 48.0, 20.0), (10.0, 80.0, 45.0, 10.0), (-90.0, -70.0, 40.0, 25.0)];
        let at = |k: f64| -> Vec<(f64, f64, f64, f64)> { base.iter().map(|&(x, y, p, s)| (x + du * k, y + dv * k, p, s)).collect() };
        let sweeps: Vec<_> = (0..4).map(|k| sweep(&at(k as f64))).collect();
        let polars: Vec<Polar> = sweeps.iter().map(|(c, l)| polar(c, l)).collect();
        let times = [0.0, 300.0, 600.0, 900.0];
        let f = forecast(&polars, &times, &[1800.0], Options::default());
        let (u, v) = f.motion.sample(-60.0 + 9.0, 20.0 + 6.0);
        let (ku, kv) = (u * 300.0, v * 300.0);
        assert!((ku - du).abs() < 0.4 && (kv - dv).abs() < 0.4, "motion per 5 min {ku:.2} {kv:.2}");
        // 30 minutes after the last scan the first storm's core is 18 km E, 12 km N further on.
        let fl = &f.leads[0].field;
        let (x, y) = (-60.0 + 9.0 + 18.0, 20.0 + 6.0 + 12.0);
        let (fx, fy) = fl.coords(x, y);
        let core = fl.sample(fx, fy);
        let (ox, oy) = fl.coords(-60.0 + 9.0, 20.0 + 6.0);
        assert!(core > 40.0, "core {core}");
        assert!(fl.sample(ox, oy) < core - 10.0);
        // Probabilities are high on the moved core and low far from any storm.
        let p = &f.leads[0].prob[1];
        let pi = |x: f64, y: f64| {
            let i = ((x + f.half) / f.prob_cell) as usize;
            let j = ((y + f.half) / f.prob_cell) as usize;
            p[j * f.prob_n + i]
        };
        // The neighbourhood (about +-23 km at 30 minutes) is wider than this storm.
        assert!(pi(x, y) > 35, "p {}", pi(x, y));
        assert_eq!(pi(150.0, 150.0), 0);
    }

    #[test]
    fn small_showers_fade_faster_than_big_rain() {
        // Two big shields, and small cells that pop up and vanish between scans.
        let big = [(-80.0, 0.0, 40.0, 45.0), (90.0, 60.0, 38.0, 50.0)];
        let mut sweeps = vec![];
        for k in 0..4 {
            let mut b: Vec<(f64, f64, f64, f64)> = big.iter().map(|&(x, y, p, s)| (x + 2.0 * k as f64, y, p, s)).collect();
            for c in 0..12 {
                let h = ((k * 12 + c) * 7919 % 360) as f64;
                b.push((150.0 * h.to_radians().cos(), 150.0 * h.to_radians().sin(), 50.0, 3.0));
            }
            sweeps.push(sweep(&b));
        }
        let polars: Vec<Polar> = sweeps.iter().map(|(c, l)| polar(c, l)).collect();
        let f = forecast(&polars, &[0.0, 300.0, 600.0, 900.0], &[600.0], Options::default());
        let first = &f.scales[0];
        let last = f.scales.last().unwrap();
        assert!(first.lifetime_min > 3.0 * last.lifetime_min, "{} vs {}", first.lifetime_min, last.lifetime_min);
    }

    #[test]
    fn encoder_picks_nearest_code() {
        let mut lut = vec![f32::NAN; 256];
        for (c, v) in lut.iter_mut().enumerate().skip(2) {
            *v = -32.0 + (c - 2) as f32 * 0.5;
        }
        let e = encoder(&lut);
        assert_eq!(lut[e(20.2) as usize], 20.0);
        assert_eq!(lut[e(20.3) as usize], 20.5);
        assert_eq!(lut[e(500.0) as usize], lut[255]);
    }
}
