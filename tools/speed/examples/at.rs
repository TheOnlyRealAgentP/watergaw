//! The limit the app would show: `cargo run --release --example at -- ../../docs/speed/v1 32.31 -106.77 90`
use watergaw_core::speed;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let n: Vec<f64> = a[1..].iter().map(|v| v.parse().expect("a number")).collect();
    let (row, col) = speed::cell(n[0], n[1]);
    let file = format!("{}/{row}/{col}.bin", a[0]);
    let roads = speed::decode(&std::fs::read(&file).expect("no file for this spot")).unwrap();
    println!("{file}: {} roads, limit {:?}", roads.len(), speed::limit_at(&roads, n[0], n[1], n[2], None));
}
