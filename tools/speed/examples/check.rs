//! How often the sign would be right: puts cars on the middle of random roads,
//! off by a phone's usual error, and compares. `cargo run --release --example check -- ../../docs/speed/v1`
use rayon::prelude::*;
use watergaw_core::speed::{self, STEP};

fn main() {
    let dir = std::env::args().nth(1).expect("the folder with the files");
    let files: Vec<_> = std::fs::read_dir(dir).unwrap().flat_map(|d| std::fs::read_dir(d.unwrap().path()).unwrap()).map(|f| f.unwrap().path()).collect();
    for off in [0.0, 5.0, 10.0] {
        // With a limit: right, blank, wrong. Without one: blank, wrong.
        let sum = files
            .par_iter()
            .map(|f| {
                let roads = speed::decode(&std::fs::read(f).unwrap()).unwrap();
                let mut n = [0u32; 5];
                for (i, r) in roads.iter().enumerate().step_by((roads.len() / 25).max(1)) {
                    let s = r.points.len() / 2;
                    let (a, b) = (r.points[s - 1], r.points[s]);
                    let lat = (a.0 + b.0) as f64 / 2.0 * STEP;
                    let k = lat.to_radians().cos();
                    let (x, y) = ((b.1 - a.1) as f64 * k, (b.0 - a.0) as f64);
                    let side = off / 111_320.0 * if i % 2 == 0 { 1.0 } else { -1.0 };
                    let len = x.hypot(y);
                    let got = speed::limit_at(&roads, lat - x / len * side, (a.1 + b.1) as f64 / 2.0 * STEP + y / len * side / k, x.atan2(y).to_degrees(), None);
                    n[match (r.forward, got) {
                        (0, None) => 3,
                        (0, _) => 4,
                        (l, Some(g)) if g == l => 0,
                        (_, None) => 1,
                        _ => 2,
                    }] += 1;
                }
                n
            })
            .reduce(|| [0; 5], |a, b| std::array::from_fn(|i| a[i] + b[i]));
        let (w, o) = ((sum[0] + sum[1] + sum[2]) as f64 / 100.0, (sum[3] + sum[4]) as f64 / 100.0);
        println!(
            "{off} m off: roads with a limit: {:.1}% right, {:.1}% blank, {:.2}% wrong ({}); beside one without: {:.1}% blank, {:.1}% wrong ({})",
            sum[0] as f64 / w, sum[1] as f64 / w, sum[2] as f64 / w, (w * 100.0).round(), sum[3] as f64 / o, sum[4] as f64 / o, (o * 100.0).round()
        );
    }
}
