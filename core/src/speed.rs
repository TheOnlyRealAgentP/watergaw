//! Speed limits: a small file format for the roads of one map cell, and which
//! limit applies to a car from its position and heading.
//!
//! The files are made from OpenStreetMap by `tools/speed` and hold only roads
//! with a posted limit, plus the roads right beside them that have none, so a
//! car on a frontage road isn't shown the freeway's limit.

use crate::Error;

/// Cells are a quarter of a degree on each side.
pub const CELLS_PER_DEG: f64 = 4.0;
/// Coordinates are stored in steps of this many degrees (about 2 m).
pub const STEP: f64 = 2e-5;
const MAGIC: &[u8] = b"WGSL\x01";

/// Row and column of the cell a spot is in; the file is `<row>/<col>.bin`.
pub fn cell(lat: f64, lon: f64) -> (i32, i32) {
    (((lat + 90.0) * CELLS_PER_DEG).floor() as i32, ((lon + 180.0) * CELLS_PER_DEG).floor() as i32)
}

/// A stretch of road. Limits are in mph; 0 when not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Road {
    /// Going the way the points run.
    pub forward: u8,
    /// Going the other way.
    pub back: u8,
    pub oneway: bool,
    /// Latitude and longitude in [`STEP`]s.
    pub points: Vec<(i32, i32)>,
}

const FORWARD: u8 = 0x1f;
const ONEWAY: u8 = 0x20;
const SAME: u8 = 0x40;

pub fn encode(roads: &[Road]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let mut at = (0, 0);
    for r in roads.iter().filter(|r| r.points.len() > 1) {
        let same = !r.oneway && r.forward == r.back;
        out.push((r.forward / 5) & FORWARD | if r.oneway { ONEWAY } else { 0 } | if same { SAME } else { 0 });
        if !r.oneway && !same {
            out.push(r.back / 5);
        }
        put(&mut out, r.points.len() as u32);
        for &p in &r.points {
            put(&mut out, zigzag(p.0 - at.0));
            put(&mut out, zigzag(p.1 - at.1));
            at = p;
        }
    }
    out
}

pub fn decode(b: &[u8]) -> Result<Vec<Road>, Error> {
    let mut b = b.strip_prefix(MAGIC).ok_or(Error::Format("not a speed limit file"))?;
    let mut roads = Vec::new();
    let (mut lat, mut lon) = (0i32, 0i32);
    while !b.is_empty() {
        let kind = byte(&mut b)?;
        let forward = (kind & FORWARD) * 5;
        let oneway = kind & ONEWAY != 0;
        let back = match (oneway, kind & SAME != 0) {
            (true, _) => 0,
            (_, true) => forward,
            _ => byte(&mut b)?.saturating_mul(5),
        };
        let n = take(&mut b)? as usize;
        // Each point takes at least two bytes.
        if n > b.len() / 2 {
            return Err(Error::Truncated("speed limit road"));
        }
        let mut points = Vec::with_capacity(n);
        for _ in 0..n {
            lat = lat.wrapping_add(unzigzag(take(&mut b)?));
            lon = lon.wrapping_add(unzigzag(take(&mut b)?));
            points.push((lat, lon));
        }
        roads.push(Road { forward, back, oneway, points });
    }
    Ok(roads)
}

fn zigzag(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

fn unzigzag(v: u32) -> i32 {
    (v >> 1) as i32 ^ -((v & 1) as i32)
}

fn put(out: &mut Vec<u8>, mut v: u32) {
    while v > 127 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8);
}

fn byte(b: &mut &[u8]) -> Result<u8, Error> {
    let (&first, rest) = b.split_first().ok_or(Error::Truncated("speed limits"))?;
    *b = rest;
    Ok(first)
}

fn take(b: &mut &[u8]) -> Result<u32, Error> {
    let mut v = 0u32;
    for shift in (0..35).step_by(7) {
        let x = byte(b)?;
        v |= ((x & 127) as u32) << shift;
        if x < 128 {
            return Ok(v);
        }
    }
    Err(Error::Format("speed limit number"))
}

/// Farther than this from its line, a car isn't on a road.
const ON_ROAD_M: f64 = 25.0;
/// Roads this much farther than the closest one could be the right one too.
const UNSURE_M: f64 = 9.0;
/// A car drives along its road, give or take this much.
const ALONG_DEG: f64 = 30.0;

/// The posted limit in mph for a car heading `heading` degrees from north, or
/// `None` when it isn't known. Where two roads with different limits are too
/// close to tell apart, it stays with `before` (the limit until now) if that is
/// one of them, and otherwise says nothing rather than guess.
pub fn limit_at(roads: &[Road], lat: f64, lon: f64, heading: f64, before: Option<u8>) -> Option<u8> {
    let my = 111_320.0 * STEP;
    let mx = my * lat.to_radians().cos();
    let (py, px) = (lat / STEP, lon / STEP);
    let (hx, hy) = heading.to_radians().sin_cos();
    let along = ALONG_DEG.to_radians().cos();
    let mut near: Vec<(f64, u8)> = Vec::new();
    for r in roads {
        let mut best: Option<(f64, u8)> = None;
        for s in r.points.windows(2) {
            let (ax, ay) = ((s[0].1 as f64 - px) * mx, (s[0].0 as f64 - py) * my);
            let (dx, dy) = ((s[1].1 - s[0].1) as f64 * mx, (s[1].0 - s[0].0) as f64 * my);
            let len = dx.hypot(dy);
            if len == 0.0 {
                continue;
            }
            let t = (-(ax * dx + ay * dy) / (len * len)).clamp(0.0, 1.0);
            let d = (ax + t * dx).hypot(ay + t * dy);
            if d > ON_ROAD_M || best.is_some_and(|b| b.0 <= d) {
                continue;
            }
            let way = (dx * hx + dy * hy) / len;
            if way >= along {
                best = Some((d, r.forward));
            } else if way <= -along && !r.oneway {
                best = Some((d, r.back));
            }
        }
        near.extend(best);
    }
    let closest = *near.iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
    near.retain(|n| n.0 <= closest.0 + UNSURE_M);
    let pick = if near.iter().all(|n| n.1 == closest.1) {
        closest.1
    } else {
        before.filter(|b| near.iter().any(|n| n.1 == *b))?
    };
    (pick > 0).then_some(pick)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points given in metres east and north of 32 N, 106 W.
    fn road(forward: u8, back: u8, oneway: bool, at: &[(f64, f64)]) -> Road {
        let points = at.iter().map(|&(x, y)| { let (la, lo) = spot(x, y); ((la / STEP).round() as i32, (lo / STEP).round() as i32) }).collect();
        Road { forward, back, oneway, points }
    }

    fn spot(x: f64, y: f64) -> (f64, f64) {
        (32.0 + y / 111_320.0, -106.0 + x / (111_320.0 * 32f64.to_radians().cos()))
    }

    fn at(roads: &[Road], x: f64, y: f64, heading: f64, before: Option<u8>) -> Option<u8> {
        let (la, lo) = spot(x, y);
        limit_at(roads, la, lo, heading, before)
    }

    #[test]
    fn files_come_back_the_same() {
        let roads = vec![
            road(75, 0, true, &[(0.0, 0.0), (900.0, 40.0), (2000.0, -300.0)]),
            road(45, 45, false, &[(-5000.0, 0.0), (0.0, 0.0)]),
            road(55, 40, false, &[(0.0, 3.0), (10.0, 800.0)]),
            road(0, 0, false, &[(0.0, 30.0), (900.0, 70.0)]),
        ];
        let file = encode(&roads);
        assert_eq!(decode(&file).unwrap(), roads);
        assert!(decode(&encode(&[])).unwrap().is_empty());
        assert!(decode(b"<html>").is_err());
        // Damaged files fail instead of crashing or eating memory.
        for n in 0..file.len() {
            let _ = decode(&file[..n]);
        }
        assert!(decode(&[MAGIC, &[SAME | 9, 255, 255, 255, 255, 15]].concat()).is_err());
    }

    #[test]
    fn cells_are_a_quarter_degree() {
        assert_eq!(cell(32.31, -106.77), (489, 292));
        assert_eq!(cell(-14.3, -170.7), (302, 37));
    }

    #[test]
    fn each_direction_has_its_own_limit() {
        let r = [road(55, 40, false, &[(0.0, 0.0), (0.0, 1000.0)])];
        assert_eq!(at(&r, 5.0, 500.0, 3.0, None), Some(55));
        assert_eq!(at(&r, -5.0, 500.0, 184.0, None), Some(40));
        // Crossing it, or too far from it.
        assert_eq!(at(&r, 0.0, 500.0, 90.0, None), None);
        assert_eq!(at(&r, 60.0, 500.0, 0.0, None), None);
    }

    #[test]
    fn a_frontage_road_does_not_get_the_freeways_limit() {
        let r = [road(75, 0, true, &[(0.0, 0.0), (0.0, 1000.0)]), road(0, 0, false, &[(22.0, 0.0), (22.0, 1000.0)])];
        assert_eq!(at(&r, 2.0, 500.0, 0.0, None), Some(75));
        assert_eq!(at(&r, 20.0, 500.0, 0.0, None), None);
        // The wrong way on a one-way road means it's another road.
        assert_eq!(at(&r, 2.0, 500.0, 180.0, None), None);
    }

    #[test]
    fn in_doubt_the_limit_stays_or_nothing_shows() {
        let r = [road(65, 0, true, &[(0.0, 0.0), (0.0, 1000.0)]), road(45, 0, true, &[(8.0, 0.0), (8.0, 1000.0)])];
        assert_eq!(at(&r, 4.0, 500.0, 0.0, None), None);
        assert_eq!(at(&r, 5.0, 500.0, 0.0, Some(65)), Some(65));
        assert_eq!(at(&r, 5.0, 500.0, 0.0, Some(30)), None);
    }

    #[test]
    fn a_new_limit_starts_where_the_road_changes() {
        let r = [road(55, 55, false, &[(0.0, 0.0), (0.0, 1000.0)]), road(35, 35, false, &[(0.0, 1000.0), (0.0, 2000.0)])];
        assert_eq!(at(&r, 0.0, 995.0, 0.0, Some(55)), Some(55));
        assert_eq!(at(&r, 0.0, 1030.0, 0.0, Some(55)), Some(35));
    }
}
