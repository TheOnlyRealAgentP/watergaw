//! Rain nowcast building blocks shared with [`crate::sprog`].
//!
//! The app's "future radar" comes from [`crate::sprog::forecast`] (dense
//! multi-scan motion, scale-dependent decay, probabilities). This module
//! keeps the simple two-scan interface the phone app uses for widgets and
//! background checks: [`to_grid`], [`estimate_motion`] (now the same dense
//! motion solver), [`advect`] and [`point_series`].

use crate::geo;

/// A decoded sweep: byte codes plus the 256-entry code-to-value table.
pub struct Polar<'a> {
    pub codes: &'a [u8],
    /// Physical value per code; NaN where the code means "no data".
    pub lut: &'a [f32],
    pub rows: usize,
    pub gates: usize,
    pub gate_km: f64,
    pub first_km: f64,
    pub az0: f64,
    pub delta: f64,
    pub elev: f64,
}

/// Ground range -> slant range lookup, so sampling avoids trig per gate.
struct SlantTable {
    step: f64,
    slant: Vec<f64>,
}

impl SlantTable {
    fn new(elev: f64, max_ground: f64) -> Self {
        let step = 0.1;
        let n = (max_ground / step) as usize + 2;
        Self { step, slant: (0..n).map(|i| geo::slant_range_km(i as f64 * step, elev)).collect() }
    }
    fn get(&self, ground: f64) -> f64 {
        let f = ground / self.step;
        let i = f as usize;
        if i + 1 >= self.slant.len() {
            return f64::INFINITY;
        }
        let t = f - i as f64;
        self.slant[i] * (1.0 - t) + self.slant[i + 1] * t
    }
}

impl Polar<'_> {
    fn max_km(&self) -> f64 {
        self.first_km + self.gates as f64 * self.gate_km
    }

    /// Code of the gate under a point `x` km east, `y` km north of the radar (0 outside).
    fn code_at(&self, x: f64, y: f64, slant: &SlantTable) -> u8 {
        let ground = (x * x + y * y).sqrt();
        let r = slant.get(ground);
        let g = ((r - self.first_km) / self.gate_km).floor();
        if !(g >= 0.0 && (g as usize) < self.gates) {
            return 0;
        }
        let az = x.atan2(y).to_degrees();
        let row = (((az - self.az0) / self.delta).floor() as i64).rem_euclid(self.rows as i64) as usize;
        self.codes[row * self.gates + g as usize]
    }

    fn value_at(&self, x: f64, y: f64, slant: &SlantTable) -> f32 {
        let v = self.lut[self.code_at(x, y, slant) as usize];
        if v.is_finite() { v } else { f32::NAN }
    }
}

/// Square Cartesian grid centred on the radar: cell (i, j) has its centre at
/// x = -half + (i + 0.5) * cell, y = -half + (j + 0.5) * cell (j grows north).
pub struct Grid {
    pub n: usize,
    pub cell: f64,
    pub half: f64,
    pub data: Vec<f32>,
}

/// Rain-only reflectivity grid (dBZ below `floor` and missing gates become 0).
pub fn to_grid(p: &Polar, cell: f64, floor: f32) -> Grid {
    let half = p.max_km().min(460.0);
    let n = (2.0 * half / cell).ceil() as usize;
    let slant = SlantTable::new(p.elev, half * 1.5);
    let mut data = vec![0f32; n * n];
    for j in 0..n {
        let y = -half + (j as f64 + 0.5) * cell;
        for i in 0..n {
            let x = -half + (i as f64 + 0.5) * cell;
            let v = p.value_at(x, y, &slant);
            data[j * n + i] = if v.is_finite() && v >= floor { v } else { 0.0 };
        }
    }
    Grid { n, cell, half, data }
}

impl Grid {
    /// Value of the cell under (x, y) km; NaN outside the radar's circle.
    pub fn at(&self, x: f64, y: f64) -> f32 {
        if x * x + y * y > self.half * self.half {
            return f32::NAN;
        }
        let i = ((x + self.half) / self.cell).floor();
        let j = ((y + self.half) / self.cell).floor();
        if i < 0.0 || j < 0.0 || i >= self.n as f64 || j >= self.n as f64 {
            return f32::NAN;
        }
        self.data[j as usize * self.n + i as usize]
    }
}

/// What a point will see over the next hour: the value arriving at (x, y) km
/// after each `taus` seconds, by tracing the motion field back upwind (the
/// same two-step backtrack [`advect`] uses). NaN once the source is outside
/// the radar's view.
pub fn point_series(cur: &Grid, m: &Motion, x: f64, y: f64, taus: &[f64]) -> Vec<f32> {
    taus.iter()
        .map(|&tau| {
            let (u1, v1) = m.sample(x, y);
            let (mx, my) = (x - u1 * tau / 2.0, y - v1 * tau / 2.0);
            let (u2, v2) = m.sample(mx, my);
            cur.at(x - u2 * tau, y - v2 * tau)
        })
        .collect()
}

/// Motion vectors (km/s east and north) on a square grid of `nb` x `nb`
/// points centred on the radar.
pub struct Motion {
    pub nb: usize,
    /// Distance between points, km.
    pub spacing: f64,
    pub half: f64,
    pub u: Vec<f32>,
    pub v: Vec<f32>,
    pub valid: usize,
}

impl Motion {
    pub fn zero(half: f64) -> Self {
        Motion { nb: 1, spacing: 2.0 * half, half, u: vec![0.0], v: vec![0.0], valid: 0 }
    }

    pub fn uniform(half: f64, u: f32, v: f32) -> Self {
        Motion { nb: 1, spacing: 2.0 * half, half, u: vec![u], v: vec![v], valid: 0 }
    }

    /// Bilinear sample at (x, y) km; clamps to the edge blocks.
    pub fn sample(&self, x: f64, y: f64) -> (f64, f64) {
        if self.nb == 1 {
            return (self.u[0] as f64, self.v[0] as f64);
        }
        let fi = ((x + self.half) / self.spacing - 0.5).clamp(0.0, (self.nb - 1) as f64);
        let fj = ((y + self.half) / self.spacing - 0.5).clamp(0.0, (self.nb - 1) as f64);
        let (i0, j0) = (fi.floor() as usize, fj.floor() as usize);
        let (i1, j1) = ((i0 + 1).min(self.nb - 1), (j0 + 1).min(self.nb - 1));
        let (tx, ty) = (fi - i0 as f64, fj - j0 as f64);
        let at = |f: &Vec<f32>, i: usize, j: usize| f[j * self.nb + i] as f64;
        let lerp = |f: &Vec<f32>| {
            let a = at(f, i0, j0) * (1.0 - tx) + at(f, i1, j0) * tx;
            let b = at(f, i0, j1) * (1.0 - tx) + at(f, i1, j1) * tx;
            a * (1.0 - ty) + b * ty
        };
        (lerp(&self.u), lerp(&self.v))
    }

    /// Mean vector over the whole field.
    pub fn mean(&self) -> (f64, f64) {
        let n = self.u.len() as f64;
        (self.u.iter().map(|&x| x as f64).sum::<f64>() / n, self.v.iter().map(|&x| x as f64).sum::<f64>() / n)
    }
}

/// Estimate motion from `prev` to `cur` (same grid), `dt` seconds apart.
/// Dense (one vector per grid cell), from [`crate::sprog::dense_flow`].
pub fn estimate_motion(prev: &Grid, cur: &Grid, dt: f64) -> Motion {
    use crate::sprog::{dense_flow, Field, FlowParams};
    let rainy = cur.data.iter().filter(|&&z| z >= 20.0).count();
    if dt <= 0.0 || (rainy as f64) * cur.cell * cur.cell < 400.0 || prev.n != cur.n {
        return Motion::zero(cur.half);
    }
    let field = |g: &Grid| Field { n: g.n, cell: g.cell, half: g.half, data: g.data.clone() };
    let (u, v) = dense_flow(&field(cur), &[&field(prev)], &[dt / 60.0], FlowParams::default());
    let k = (cur.cell / 60.0) as f32;
    Motion { nb: cur.n, spacing: cur.cell, half: cur.half, u: u.iter().map(|x| x * k).collect(), v: v.iter().map(|x| x * k).collect(), valid: rainy }
}

/// Future sweep `tau` seconds ahead, in the same polar layout as `cur`.
pub fn advect(cur: &Polar, m: &Motion, tau: f64) -> Vec<u8> {
    let mut out = vec![0u8; cur.rows * cur.gates];
    let slant = SlantTable::new(cur.elev, cur.max_km() * 1.5);
    let grounds: Vec<f64> = (0..cur.gates)
        .map(|g| geo::ground_range_km(cur.first_km + (g as f64 + 0.5) * cur.gate_km, cur.elev))
        .collect();
    for row in 0..cur.rows {
        let az = (cur.az0 + (row as f64 + 0.5) * cur.delta).to_radians();
        let (s, c) = az.sin_cos();
        for (g, &ground) in grounds.iter().enumerate() {
            let (x, y) = (ground * s, ground * c);
            // Two-step semi-Lagrangian backtrack (velocity at the midpoint).
            let (u1, v1) = m.sample(x, y);
            let (mx, my) = (x - u1 * tau / 2.0, y - v1 * tau / 2.0);
            let (u2, v2) = m.sample(mx, my);
            out[row * cur.gates + g] = cur.code_at(x - u2 * tau, y - v2 * tau, &slant);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic sweep with Gaussian "storms" at the given (x, y, peak dBZ).
    fn sweep(blobs: &[(f64, f64, f64)]) -> (Vec<u8>, Vec<f32>) {
        let (rows, gates, gate_km) = (360usize, 920usize, 0.25);
        let mut lut = vec![f32::NAN; 256];
        for c in 2..256 {
            lut[c] = -32.0 + (c - 2) as f32 * 0.5;
        }
        let mut codes = vec![0u8; rows * gates];
        for r in 0..rows {
            let az = ((r as f64 + 0.5) * 1.0).to_radians();
            for g in 0..gates {
                let rng = (g as f64 + 0.5) * gate_km;
                let (x, y) = (rng * az.sin(), rng * az.cos());
                let mut dbz = 0.0f64;
                for &(bx, by, peak) in blobs {
                    let d2 = (x - bx).powi(2) + (y - by).powi(2);
                    dbz = dbz.max(peak * (-d2 / (2.0 * 18f64.powi(2))).exp());
                }
                if dbz >= 15.0 {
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
    fn recovers_known_motion_and_moves_storms() {
        // Storms move 6 km east and 4 km north in 300 s (72 km/h at 56°).
        let start = [(-60.0, 20.0, 55.0), (40.0, -50.0, 50.0), (10.0, 80.0, 45.0)];
        let moved: Vec<_> = start.iter().map(|&(x, y, p)| (x + 6.0, y + 4.0, p)).collect();
        let (c0, lut) = sweep(&start);
        let (c1, _) = sweep(&moved);
        let (p0, p1) = (polar(&c0, &lut), polar(&c1, &lut));
        let (g0, g1) = (to_grid(&p0, 2.0, 15.0), to_grid(&p1, 2.0, 15.0));
        let m = estimate_motion(&g0, &g1, 300.0);
        assert!(m.valid > 3, "only {} blocks tracked", m.valid);
        let (u, v) = m.sample(-60.0, 20.0);
        assert!((u * 300.0 - 6.0).abs() < 1.0 && (v * 300.0 - 4.0).abs() < 1.0, "motion {} {}", u * 300.0, v * 300.0);

        // Advect 15 more minutes: the first storm's core should now sit 18 km E, 12 km N further.
        let future = advect(&p1, &m, 900.0);
        let pf = polar(&future, &lut);
        let slant = SlantTable::new(0.0, 700.0);
        let core = pf.value_at(-60.0 + 6.0 + 18.0, 20.0 + 4.0 + 12.0, &slant);
        let old = pf.value_at(-60.0 + 6.0, 20.0 + 4.0, &slant);
        assert!(core > 50.0, "core {core}");
        assert!(!(old > core - 3.0), "old spot {old} should be weaker than the moved core {core}");
    }

    #[test]
    fn no_rain_means_no_motion() {
        let (c, lut) = sweep(&[]);
        let p = polar(&c, &lut);
        let g = to_grid(&p, 2.0, 15.0);
        let m = estimate_motion(&g, &g, 300.0);
        assert_eq!(m.valid, 0);
        assert_eq!(m.sample(0.0, 0.0), (0.0, 0.0));
    }
}
