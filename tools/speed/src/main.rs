//! Makes the speed limit files the app reads (docs/speed/v1/<row>/<col>.bin)
//! from an OpenStreetMap extract:
//!
//! ```text
//! cargo run --release -- us-latest.osm.pbf ../../docs/speed/v1
//! ```
//!
//! Only limits somebody posted to the map are used; none are guessed from the
//! kind of road. The format is in `core/src/speed.rs`.

use osmpbf::{BlobDecode, BlobReader, Element, Way};
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use watergaw_core::speed::{self, CELLS_PER_DEG, Road, STEP};

type Res<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Point = (i32, i32);

/// The highest limit in the United States.
const MAX_MPH: u32 = 85;
/// How far a simplified line may stray from the real one.
const SIMPLIFY_M: f64 = 3.0;
/// Roads without a limit matter only this close beside one that has it.
const BESIDE_M: f64 = 35.0;
/// How alike two directions have to be to count as side by side.
const BESIDE_COS: f64 = 0.82;
/// A car this close to a cell's edge still finds its road in that one cell.
const MARGIN_M: f64 = 60.0;
const STEP_M: f64 = 111_320.0 * STEP;

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, out] = &args[..] else { return Err("usage: watergaw-speed <extract.osm.pbf> <output folder>".into()) };

    let mut ways = read_ways(input)?;
    let limited = ways.iter().filter(|w| w.limited()).count();
    eprintln!("{} roads, {limited} with a speed limit", ways.len());

    let mut ids: Vec<i64> = Vec::with_capacity(ways.iter().map(|w| w.nodes.len()).sum());
    ways.iter().for_each(|w| ids.extend(&w.nodes));
    ids.par_sort_unstable();
    ids.dedup();
    eprintln!("{} points", ids.len());
    let spots = read_spots(input, &ids)?;

    let roads: Vec<Road> = ways
        .par_drain(..)
        .filter_map(|w| {
            let points: Vec<Point> = w.nodes.iter().filter_map(|id| ids.binary_search(id).ok().map(|i| spots[i])).filter(|p| *p != NOWHERE).collect();
            let points = simplify(&points);
            (points.len() > 1).then_some(Road { forward: w.forward, back: w.back, oneway: w.oneway, points })
        })
        .collect();
    drop((ids, spots));

    let mut cells: HashMap<(i32, i32), Vec<Road>> = HashMap::new();
    for r in &roads {
        for (at, piece) in split(r) {
            cells.entry(at).or_default().push(piece);
        }
    }
    let done: Vec<(usize, usize)> = cells
        .into_par_iter()
        .map(|((row, col), roads)| -> Res<(usize, usize)> {
            let roads = join(keep_useful(roads));
            if !roads.iter().any(has_limit) {
                return Ok((0, 0));
            }
            let file = speed::encode(&roads);
            let dir = Path::new(out).join(row.to_string());
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(format!("{col}.bin")), &file)?;
            Ok((1, file.len()))
        })
        .collect::<Res<_>>()?;
    eprintln!(
        "{} files, {:.1} MB, the largest {:.0} kB",
        done.iter().map(|d| d.0).sum::<usize>(),
        done.iter().map(|d| d.1).sum::<usize>() as f64 / 1e6,
        done.iter().map(|d| d.1).max().unwrap_or(0) as f64 / 1e3
    );
    Ok(())
}

// ── Reading OpenStreetMap ────────────────────────────────────────────────────

struct Drivable {
    forward: u8,
    back: u8,
    oneway: bool,
    nodes: Vec<i64>,
}

impl Drivable {
    fn limited(&self) -> bool {
        self.forward > 0 || self.back > 0
    }
}

/// Calls `each` on every element of the file, in parallel, and gathers what it returns per block.
fn read<T: Send>(input: &str, each: impl Fn(Element, &mut Vec<T>) + Sync) -> Res<Vec<T>> {
    let parts: Vec<Vec<T>> = BlobReader::from_path(input)?
        .par_bridge()
        .map(|blob| -> Res<Vec<T>> {
            let mut out = Vec::new();
            if let BlobDecode::OsmData(block) = blob?.decode()? {
                block.for_each_element(|e| each(e, &mut out));
            }
            out.shrink_to_fit();
            Ok(out)
        })
        .collect::<Res<_>>()?;
    Ok(parts.into_iter().flatten().collect())
}

fn read_ways(input: &str) -> Res<Vec<Drivable>> {
    read(input, |e, out| {
        if let Element::Way(w) = e {
            out.extend(drivable(&w));
        }
    })
}

const NOWHERE: Point = (i32::MIN, i32::MIN);

/// Where each of `ids` (sorted) is. Written straight into place: there are
/// hundreds of millions.
fn read_spots(input: &str, ids: &[i64]) -> Res<Vec<Point>> {
    let pack = |p: Point| (p.0 as u32 as u64) << 32 | p.1 as u32 as u64;
    let spots: Vec<AtomicU64> = ids.par_iter().map(|_| AtomicU64::new(pack(NOWHERE))).collect();
    read::<()>(input, |e, _| {
        let (id, lat, lon) = match e {
            Element::DenseNode(n) => (n.id(), n.lat(), n.lon()),
            Element::Node(n) => (n.id(), n.lat(), n.lon()),
            _ => return,
        };
        if let Ok(i) = ids.binary_search(&id) {
            spots[i].store(pack(((lat / STEP).round() as i32, (lon / STEP).round() as i32)), Relaxed);
        }
    })?;
    Ok(spots.into_par_iter().map(|s| s.into_inner()).map(|v| ((v >> 32) as i32, v as i32)).collect())
}

fn drivable(w: &Way) -> Option<Drivable> {
    let tags: HashMap<&str, &str> = w.tags().collect();
    let (forward, back, oneway, turned) = limits(&tags)?;
    let mut nodes: Vec<i64> = w.refs().collect();
    if turned {
        nodes.reverse();
    }
    Some(Drivable { forward, back, oneway, nodes })
}

/// Limits forward and back, whether it's one-way, and whether that is against
/// the way it was drawn. `None` when it isn't a road for cars.
fn limits(tags: &HashMap<&str, &str>) -> Option<(u8, u8, bool, bool)> {
    let get = |k: &str| tags.get(k).copied();
    let class = get("highway")?;
    let service = class == "service" && get("service").is_none();
    let road = matches!(class.trim_end_matches("_link"), "motorway" | "trunk" | "primary" | "secondary" | "tertiary" | "unclassified" | "residential" | "living_street");
    if !(road || service) || get("area") == Some("yes") {
        return None;
    }
    let turned = get("oneway") == Some("-1");
    let oneway = turned
        || match get("oneway") {
            Some("yes" | "true" | "1") => true,
            Some(_) => false,
            None => class == "motorway" || matches!(get("junction"), Some("roundabout" | "circular")),
        };
    // Signs that change with traffic say something else than the map.
    if get("maxspeed:variable").is_some_and(|v| v != "no") || get("maxspeed") == Some("signals") {
        return Some((0, 0, oneway, turned));
    }
    let both = get("maxspeed").and_then(mph).unwrap_or(0);
    let way = |k: &str| get(k).map_or(both, |v| mph(v).unwrap_or(0));
    let (f, b) = (way("maxspeed:forward"), way("maxspeed:backward"));
    Some(match (oneway, turned) {
        (true, true) => (b, 0, true, true),
        (true, false) => (f, 0, true, false),
        _ => (f, b, false, false),
    })
}

/// "55 mph" is 55. Numbers without a unit mean km/h on this map, but on
/// American roads they are often a mistake, so they count as not known.
fn mph(v: &str) -> Option<u8> {
    let n: u32 = v.trim().strip_suffix("mph")?.trim().parse().ok()?;
    (n >= 5 && n <= MAX_MPH && n % 5 == 0).then_some(n as u8)
}

// ── Making the files small ───────────────────────────────────────────────────

fn has_limit(r: &Road) -> bool {
    r.forward > 0 || r.back > 0
}

/// Metres east and north from `a` to `b`.
fn metres(a: Point, b: Point) -> (f64, f64) {
    ((b.1 - a.1) as f64 * STEP_M * (a.0 as f64 * STEP).to_radians().cos(), (b.0 - a.0) as f64 * STEP_M)
}

/// How far `p` is from the line between `a` and `b`.
fn off(p: Point, a: Point, b: Point) -> f64 {
    let ((px, py), (dx, dy)) = (metres(a, p), metres(a, b));
    let len = dx * dx + dy * dy;
    let t = if len == 0.0 { 0.0 } else { ((px * dx + py * dy) / len).clamp(0.0, 1.0) };
    (px - t * dx).hypot(py - t * dy)
}

/// Drops the points a line looks the same without (Douglas-Peucker).
fn simplify(p: &[Point]) -> Vec<Point> {
    if p.len() < 3 {
        return if p.len() == 2 && p[0] == p[1] { vec![] } else { p.to_vec() };
    }
    let mut keep = vec![false; p.len()];
    (keep[0], keep[p.len() - 1]) = (true, true);
    let mut todo = vec![(0, p.len() - 1)];
    while let Some((a, b)) = todo.pop() {
        let far = (a + 1..b).map(|i| (off(p[i], p[a], p[b]), i)).max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((d, i)) = far
            && d > SIMPLIFY_M
        {
            keep[i] = true;
            todo.extend([(a, i), (i, b)]);
        }
    }
    let mut out: Vec<Point> = p.iter().zip(keep).filter(|x| x.1).map(|x| *x.0).collect();
    out.dedup();
    out
}

/// The parts of a road in or near each cell.
fn split(r: &Road) -> Vec<((i32, i32), Road)> {
    let mut out: Vec<((i32, i32), Road)> = Vec::new();
    for s in r.points.windows(2) {
        let lat = |f: fn(i32, i32) -> i32, by: f64| f(s[0].0, s[1].0) as f64 * STEP + by * MARGIN_M / 111_320.0;
        let (south, north) = (lat(i32::min, -1.0), lat(i32::max, 1.0));
        let wide = MARGIN_M / (111_320.0 * north.to_radians().cos().max(0.05));
        let (west, east) = (s[0].1.min(s[1].1) as f64 * STEP - wide, s[0].1.max(s[1].1) as f64 * STEP + wide);
        let ((r0, c0), (r1, c1)) = (speed::cell(south, west), speed::cell(north, east));
        for row in r0..=r1 {
            for col in c0..=c1 {
                // A long slanted line passes by some of the cells its box covers.
                if (r1 > r0 && c1 > c0) && !passes(s[0], s[1], row, col) {
                    continue;
                }
                match out.iter_mut().rev().find(|(at, p)| *at == (row, col) && p.points.last() == Some(&s[0])) {
                    Some((_, piece)) => piece.points.push(s[1]),
                    None => out.push(((row, col), Road { points: s.to_vec(), ..r.clone() })),
                }
            }
        }
    }
    out
}

/// Whether the line from `a` to `b` comes within the margin of a cell.
fn passes(a: Point, b: Point, row: i32, col: i32) -> bool {
    let size = 1.0 / CELLS_PER_DEG;
    let (y, x) = ((row as f64 + 0.5) * size - 90.0, (col as f64 + 0.5) * size - 180.0);
    let middle = ((y / STEP) as i32, (x / STEP) as i32);
    let (w, h) = metres(middle, (middle.0 + (size / STEP) as i32, middle.1 + (size / STEP) as i32));
    off(middle, a, b) <= w.hypot(h) / 2.0 + MARGIN_M
}

/// The roads with a limit, and the parts of the others right beside one.
fn keep_useful(roads: Vec<Road>) -> Vec<Road> {
    let (mut keep, rest): (Vec<Road>, Vec<Road>) = roads.into_iter().partition(has_limit);
    if keep.is_empty() {
        return keep;
    }
    // Lines with a limit, by squares of about 180 m (north to south).
    const SQUARE: i32 = 80;
    let square = |p: Point| (p.0.div_euclid(SQUARE), p.1.div_euclid(SQUARE));
    let mut near: HashMap<(i32, i32), Vec<(Point, Point)>> = HashMap::new();
    for s in keep.iter().flat_map(|r| r.points.windows(2)) {
        for p in along(s[0], s[1], 60.0) {
            let list = near.entry(square(p)).or_default();
            if list.last() != Some(&(s[0], s[1])) {
                list.push((s[0], s[1]));
            }
        }
    }
    let beside = |p: Point, (dx, dy): (f64, f64)| {
        let (r, c) = square(p);
        (r - 1..=r + 1).flat_map(|r| (c - 1..=c + 1).map(move |c| (r, c))).filter_map(|k| near.get(&k)).flatten().any(|&(a, b)| {
            let (ex, ey) = metres(a, b);
            (dx * ex + dy * ey).abs() >= BESIDE_COS * dx.hypot(dy) * ex.hypot(ey) && off(p, a, b) <= BESIDE_M
        })
    };
    for r in rest {
        let mut piece: Vec<Point> = Vec::new();
        for s in r.points.windows(2) {
            let way = metres(s[0], s[1]);
            // Cut long lines, so only the part beside the other road stays.
            for q in along(s[0], s[1], 100.0).windows(2) {
                let middle = ((q[0].0 + q[1].0) / 2, (q[0].1 + q[1].1) / 2);
                if [q[0], middle, q[1]].iter().any(|&p| beside(p, way)) {
                    if piece.is_empty() {
                        piece.push(q[0]);
                    }
                    piece.push(q[1]);
                } else if !piece.is_empty() {
                    keep.push(Road { points: simplify(&std::mem::take(&mut piece)), ..r.clone() });
                }
            }
        }
        if !piece.is_empty() {
            keep.push(Road { points: simplify(&piece), ..r.clone() });
        }
    }
    keep
}

/// Points from `a` to `b`, no more than `step` metres apart.
fn along(a: Point, b: Point, step: f64) -> Vec<Point> {
    let (x, y) = metres(a, b);
    let n = (x.hypot(y) / step).ceil().max(1.0) as i32;
    let at = |a: i32, b: i32, i: i32| a + ((b - a) as f64 * i as f64 / n as f64).round() as i32;
    (0..=n).map(|i| (at(a.0, b.0, i), at(a.1, b.1, i))).collect()
}

/// Puts roads that continue each other with the same limits together: the map
/// has a new piece at every bridge and turn lane.
fn join(mut roads: Vec<Road>) -> Vec<Road> {
    roads.retain(|r| r.points.len() > 1);
    // North to south in bands, so the numbers between roads stay small. Also
    // makes the files the same on every run.
    roads.sort_by_key(|r| (r.points[0].0.div_euclid(500), r.points[0].1, r.points[0].0, r.points.len(), r.forward, r.back));
    let kind = |r: &Road| (r.forward, r.back, r.oneway);
    let mut starts: HashMap<(Point, (u8, u8, bool)), Vec<usize>> = HashMap::new();
    for (i, r) in roads.iter().enumerate() {
        starts.entry((r.points[0], kind(r))).or_default().push(i);
    }
    let mut used = vec![false; roads.len()];
    let mut out = Vec::new();
    for i in 0..roads.len() {
        if std::mem::replace(&mut used[i], true) {
            continue;
        }
        let mut road = roads[i].clone();
        while let Some(&next) = starts.get(&(*road.points.last().unwrap(), kind(&road))).and_then(|s| s.iter().find(|&&j| !used[j])) {
            used[next] = true;
            road.points.extend(&roads[next].points[1..]);
        }
        road.points = simplify(&road.points);
        if road.points.len() > 1 {
            out.push(road);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tagged(t: &[(&'static str, &'static str)]) -> Option<(u8, u8, bool, bool)> {
        limits(&t.iter().copied().collect())
    }

    #[test]
    fn reads_limits_as_posted() {
        assert_eq!(tagged(&[("highway", "motorway"), ("maxspeed", "75 mph")]), Some((75, 0, true, false)));
        assert_eq!(tagged(&[("highway", "primary"), ("maxspeed", "45 mph"), ("maxspeed:backward", "35mph")]), Some((45, 35, false, false)));
        assert_eq!(tagged(&[("highway", "primary"), ("maxspeed", "45 mph"), ("oneway", "-1")]), Some((45, 0, true, true)));
        assert_eq!(tagged(&[("highway", "footway"), ("maxspeed", "5 mph")]), None);
        assert_eq!(tagged(&[("highway", "service"), ("service", "driveway")]), None);
        // Not known, so not shown.
        for v in ["55", "none", "signals", "120 mph", "33 mph", "45 mph;55 mph", ""] {
            assert_eq!(tagged(&[("highway", "primary"), ("maxspeed", v)]), Some((0, 0, false, false)), "{v}");
        }
        assert_eq!(tagged(&[("highway", "motorway"), ("maxspeed", "65 mph"), ("maxspeed:variable", "yes")]), Some((0, 0, true, false)));
    }

    fn road(limit: u8, points: &[Point]) -> Road {
        Road { forward: limit, back: limit, oneway: false, points: points.to_vec() }
    }

    const LAT: i32 = 1_600_000;
    const LON: i32 = -5_300_000;

    #[test]
    fn keeps_only_the_part_beside_a_road_with_a_limit() {
        let main = road(75, &[(LAT, LON), (LAT + 1000, LON)]);
        let frontage = road(0, &[(LAT + 200, LON + 12), (LAT + 600, LON + 12), (LAT + 600, LON + 900)]);
        let crossing = road(0, &[(LAT + 500, LON - 400), (LAT + 500, LON + 400)]);
        let kept = keep_useful(vec![crossing, main.clone(), frontage]);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0], main);
        assert_eq!(kept[1].points, [(LAT + 200, LON + 12), (LAT + 600, LON + 12)]);
    }

    #[test]
    fn joins_pieces_of_one_road() {
        let a = road(45, &[(LAT, LON), (LAT + 100, LON)]);
        let b = road(45, &[(LAT + 100, LON), (LAT + 200, LON + 90)]);
        let c = road(55, &[(LAT + 200, LON + 90), (LAT + 300, LON + 90)]);
        let joined = join(vec![b, c.clone(), a]);
        assert_eq!(joined.len(), 2);
        assert!(joined.contains(&c) && joined.contains(&road(45, &[(LAT, LON), (LAT + 100, LON), (LAT + 200, LON + 90)])));
    }

    #[test]
    fn a_road_is_in_every_cell_it_touches() {
        // Across the edge at 32 N, 106 W.
        let r = road(75, &[(LAT - 500, LON - 3000), (LAT - 500, LON + 3000), (LAT + 5000, LON + 3000)]);
        let mut at: Vec<_> = split(&r).into_iter().map(|p| p.0).collect();
        at.sort();
        assert_eq!(at, [(487, 295), (487, 296), (488, 296)]);
        // Right beside an edge: in both.
        assert_eq!(split(&road(75, &[(LAT + 10, LON + 100), (LAT + 10, LON + 900)])).len(), 2);
    }

    #[test]
    fn straight_lines_need_two_points() {
        assert_eq!(simplify(&[(0, 0), (100, 0), (200, 1), (300, 0)]), [(0, 0), (300, 0)]);
        assert_eq!(simplify(&[(0, 0), (100, 0), (100, 100)]).len(), 3);
        assert!(simplify(&[(5, 5), (5, 5)]).is_empty());
    }
}
