//! Score rain nowcasts against what the radar saw next.
//!
//!     cargo run --release --example verify_nowcast -- DIR [DIR...]
//!
//! Each DIR holds consecutive Level III base reflectivity files (N0B) from
//! one radar, about five minutes apart, named as in the NOAA bucket
//! (e.g. HGX_N0B_2024_05_16_21_00_05). Forecasts start every 30 minutes and
//! are checked at 10–120 minute leads within 200 km of the radar.
//!
//! Methods: persistence (nothing moves), the original two-scan block-matching
//! nowcast, and the multi-scan dense-motion nowcast with and without
//! scale-dependent smoothing (S-PROG). Scores: critical success index (CSI)
//! at 20 and 35 dBZ, the fractions skill score (FSS) at 20 dBZ over 20 km,
//! and the Brier skill score of the 20 dBZ probability against persistence.

use std::time::Instant;
use watergaw_core::level3::{decode, Sweep};
use watergaw_core::nowcast::{advect, estimate_motion, to_grid, Polar};
use watergaw_core::sprog::{forecast, grid_sweep, Field, Options};

const LEADS: [f64; 12] = [10., 20., 30., 40., 50., 60., 70., 80., 90., 100., 110., 120.];
const METHODS: [&str; 4] = ["persistence", "old (2-scan blocks)", "new motion only", "new + S-PROG"];

struct Frame {
    s: Sweep,
    lut: Vec<f32>,
}

impl Frame {
    fn polar(&self) -> Polar<'_> {
        let s = &self.s;
        Polar { codes: &s.codes, lut: &self.lut, rows: s.rows, gates: s.gates, gate_km: s.gate_km, first_km: s.first_gate_km, az0: s.az0, delta: s.delta, elev: s.elevation_deg }
    }
}

#[derive(Default, Clone)]
struct Score {
    hits: [u64; 2],
    misses: [u64; 2],
    fas: [u64; 2],
    fss_num: f64,
    fss_den: f64,
    brier: f64,
    brier_n: u64,
}

fn neighbourhood(f: &[bool], n: usize, r: usize) -> Vec<f32> {
    // Fraction of rainy cells in a (2r+1)^2 window, via a summed-area table.
    let mut s = vec![0u32; (n + 1) * (n + 1)];
    for j in 0..n {
        let mut row = 0;
        for i in 0..n {
            row += f[j * n + i] as u32;
            s[(j + 1) * (n + 1) + i + 1] = s[j * (n + 1) + i + 1] + row;
        }
    }
    let mut out = vec![0f32; n * n];
    for j in 0..n {
        for i in 0..n {
            let (x0, x1, y0, y1) = (i.saturating_sub(r), (i + r + 1).min(n), j.saturating_sub(r), (j + r + 1).min(n));
            let c = s[y1 * (n + 1) + x1] + s[y0 * (n + 1) + x0] - s[y0 * (n + 1) + x1] - s[y1 * (n + 1) + x0];
            out[j * n + i] = c as f32 / ((x1 - x0) * (y1 - y0)) as f32;
        }
    }
    out
}

fn score(sc: &mut Score, fc: &Field, ob: &Field, prob20: Option<(&[u8], usize)>) {
    let n = ob.n;
    let mask: Vec<bool> = (0..n * n)
        .map(|c| {
            let x = -ob.half + ((c % n) as f64 + 0.5) * ob.cell;
            let y = -ob.half + ((c / n) as f64 + 0.5) * ob.cell;
            x * x + y * y < 200.0 * 200.0
        })
        .collect();
    for (t, thr) in [20f32, 35.0].iter().enumerate() {
        for c in 0..n * n {
            if !mask[c] {
                continue;
            }
            let (f, o) = (fc.data[c] >= *thr, ob.data[c] >= *thr);
            sc.hits[t] += (f && o) as u64;
            sc.misses[t] += (!f && o) as u64;
            sc.fas[t] += (f && !o) as u64;
        }
    }
    let fb: Vec<bool> = (0..n * n).map(|c| mask[c] && fc.data[c] >= 20.0).collect();
    let obb: Vec<bool> = (0..n * n).map(|c| mask[c] && ob.data[c] >= 20.0).collect();
    let (pf, po) = (neighbourhood(&fb, n, 5), neighbourhood(&obb, n, 5));
    for c in 0..n * n {
        if mask[c] {
            sc.fss_num += ((pf[c] - po[c]) as f64).powi(2);
            sc.fss_den += (pf[c] as f64).powi(2) + (po[c] as f64).powi(2);
        }
    }
    for c in 0..n * n {
        if !mask[c] {
            continue;
        }
        let p = match prob20 {
            Some((p, pn)) => {
                let (i, j) = ((c % n) / 2, (c / n) / 2);
                let v = p[j.min(pn - 1) * pn + i.min(pn - 1)];
                if v == 255 { 0.0 } else { v as f64 / 100.0 }
            }
            None => fb[c] as u8 as f64,
        };
        sc.brier += (p - obb[c] as u8 as f64).powi(2);
        sc.brier_n += 1;
    }
}

fn main() {
    let dirs: Vec<String> = std::env::args().skip(1).collect();
    let km_per_min: f64 = std::env::var("PROB_KM_PER_MIN").ok().and_then(|s| s.parse().ok()).unwrap_or(Options::default().prob_km_per_min);
    let alpha: f32 = std::env::var("ALPHA").ok().and_then(|s| s.parse().ok()).unwrap_or(Options::default().flow.alpha);
    let mut total = vec![vec![Score::default(); LEADS.len()]; METHODS.len()];
    let mut secs = vec![];
    for dir in &dirs {
        let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        names.sort();
        let frames: Vec<Frame> = names
            .iter()
            .filter_map(|p| decode(&std::fs::read(p).ok()?).ok())
            .map(|s| {
                let lut = s.lut_value.iter().zip(s.lut_flag.iter()).map(|(&v, &f)| if f == 0 { v } else { f32::NAN }).collect();
                Frame { s, lut }
            })
            .collect();
        let times: Vec<f64> = frames.iter().map(|f| f.s.scan_time).collect();
        let half = 460f64.min(watergaw_core::geo::ground_range_km(frames[0].s.first_gate_km + frames[0].s.gates as f64 * frames[0].s.gate_km, frames[0].s.elevation_deg));
        let obs: Vec<Field> = frames.iter().map(|f| grid_sweep(&f.polar(), 2.0, half)).collect();
        let mut case = vec![vec![Score::default(); LEADS.len()]; METHODS.len()];
        let mut origins = 0;
        let mut i0 = 3;
        while i0 < frames.len() {
            let t0 = times[i0];
            if t0 + 120.0 * 60.0 > times[times.len() - 1] + 150.0 {
                break;
            }
            if i0 >= 3 && t0 - times[i0 - 3] > 25.0 * 60.0 {
                i0 += 1;
                continue;
            }
            origins += 1;
            let leads: Vec<f64> = LEADS.iter().map(|m| m * 60.0).collect();
            // Old method: the newest scan and one at least 4 minutes older.
            let older = (0..i0).rev().find(|&k| t0 - times[k] >= 240.0).unwrap();
            let (po, pn) = (frames[older].polar(), frames[i0].polar());
            let m_old = estimate_motion(&to_grid(&po, 2.0, 18.0), &to_grid(&pn, 2.0, 18.0), t0 - times[older]);
            // New method: the last four scans (~15 minutes).
            let polars: Vec<Polar> = (i0 - 3..=i0).map(|k| frames[k].polar()).collect();
            let ts: Vec<f64> = (i0 - 3..=i0).map(|k| times[k]).collect();
            let mut opt = Options { prob_km_per_min: km_per_min, ..Options::default() };
            opt.flow.alpha = alpha;
            if let Ok(f) = std::env::var("FINEST") { opt.flow.finest = f.parse().unwrap(); }
            let t = Instant::now();
            let fc_new = forecast(&polars, &ts, &leads, opt);
            secs.push(t.elapsed().as_secs_f64());
            let fc_lag = forecast(&polars, &ts, &leads, Options { cascade: false, ..opt });
            for (li, &lead) in leads.iter().enumerate() {
                let Some(k) = (0..frames.len()).min_by(|&a, &b| (times[a] - t0 - lead).abs().partial_cmp(&(times[b] - t0 - lead).abs()).unwrap()) else { continue };
                if (times[k] - t0 - lead).abs() > 150.0 {
                    continue;
                }
                let ob = &obs[k];
                score(&mut case[0][li], &obs[i0], ob, None);
                let old_codes = advect(&pn, &m_old, lead);
                let old_polar = Polar { codes: &old_codes, ..frames[i0].polar() };
                score(&mut case[1][li], &grid_sweep(&old_polar, 2.0, half), ob, None);
                score(&mut case[2][li], &fc_lag.leads[li].field, ob, Some((&fc_lag.leads[li].prob[1], fc_lag.prob_n)));
                score(&mut case[3][li], &fc_new.leads[li].field, ob, Some((&fc_new.leads[li].prob[1], fc_new.prob_n)));
            }
            if origins == 1 {
                let (u, v) = fc_new.motion.mean();
                println!("  {dir}: mean motion {:.0} km/h; scale lifetimes (km: min) {}", (u * u + v * v).sqrt() * 3600.0,
                    fc_new.scales.iter().map(|s| format!("{:.0}: {:.0}", s.km, s.lifetime_min)).collect::<Vec<_>>().join(", "));
            }
            i0 += 6;
        }
        println!("{dir}: {origins} forecasts");
        report(&case);
        for (m, row) in case.iter().enumerate() {
            for (l, s) in row.iter().enumerate() {
                let t = &mut total[m][l];
                for x in 0..2 {
                    t.hits[x] += s.hits[x];
                    t.misses[x] += s.misses[x];
                    t.fas[x] += s.fas[x];
                }
                t.fss_num += s.fss_num;
                t.fss_den += s.fss_den;
                t.brier += s.brier;
                t.brier_n += s.brier_n;
            }
        }
    }
    println!("\nALL CASES (new forecast {:.2} s each on average, native)", secs.iter().sum::<f64>() / secs.len().max(1) as f64);
    report(&total);
}

fn report(s: &[Vec<Score>]) {
    let lead_hdr: String = LEADS.iter().map(|l| format!("{:>6}", format!("{l:.0}m"))).collect();
    for (name, f) in [
        ("CSI >=20 dBZ", Box::new(|x: &Score| x.hits[0] as f64 / (x.hits[0] + x.misses[0] + x.fas[0]).max(1) as f64) as Box<dyn Fn(&Score) -> f64>),
        ("CSI >=35 dBZ", Box::new(|x: &Score| x.hits[1] as f64 / (x.hits[1] + x.misses[1] + x.fas[1]).max(1) as f64)),
        ("FSS 20 dBZ/20 km", Box::new(|x: &Score| 1.0 - x.fss_num / x.fss_den.max(1e-9))),
        ("Brier 20 dBZ (lower is better)", Box::new(|x: &Score| x.brier / x.brier_n.max(1) as f64)),
    ] {
        println!("  {name}\n  {:<22}{lead_hdr}", "");
        for (m, row) in s.iter().enumerate() {
            println!("  {:<22}{}", METHODS[m], row.iter().map(|x| format!("{:>6.3}", f(x))).collect::<String>());
        }
    }
}
