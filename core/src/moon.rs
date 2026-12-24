//! The moon for one place: phase, how much is lit, rise and set, and the next
//! new, quarter and full moons. Worked out here, with nothing to download.
//!
//! Positions follow Meeus, "Astronomical Algorithms" (2nd ed.), chapters 25
//! and 47, with the smaller terms left out. Phase times come out within a few
//! minutes and rise and set within a minute or two of the US Naval
//! Observatory's (see the tests).

/// A new, first quarter, full or last quarter moon.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Phase {
    /// Unix seconds.
    pub time: f64,
    /// 0 new, 1 first quarter, 2 full, 3 last quarter.
    pub quarter: u8,
    /// How far the moon is then. A full moon inside 360,000 km is a "supermoon".
    pub distance_km: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    pub time: f64,
    /// Rising, or else setting.
    pub rise: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Moon {
    /// How far the moon is ahead of the sun, 0 to 360 degrees: 0 new, 90 first
    /// quarter, 180 full, 270 last quarter.
    pub angle: f64,
    /// Part of the disc that's lit, 0 to 1.
    pub lit: f64,
    /// The next phases, soonest first.
    pub phases: Vec<Phase>,
    /// Rises and sets from the given time on.
    pub events: Vec<Event>,
    /// Whether the moon is above the horizon at the given time.
    pub up: bool,
}

/// Full, new and quarter moons last a moment; people call the whole day that.
/// The moon moves about 12.2 degrees a day, so this is half a day each side.
const NAMED_WITHIN: f64 = 6.1;

/// "Waxing crescent", "Full moon" for a phase angle (see [`Moon::angle`]).
pub fn name(angle: f64) -> &'static str {
    let a = angle.rem_euclid(360.0);
    let near = |x: f64| (a - x).abs() <= NAMED_WITHIN;
    if near(0.0) || near(360.0) {
        "New moon"
    } else if near(90.0) {
        "First quarter"
    } else if near(180.0) {
        "Full moon"
    } else if near(270.0) {
        "Last quarter"
    } else if a < 90.0 {
        "Waxing crescent"
    } else if a < 180.0 {
        "Waxing gibbous"
    } else if a < 270.0 {
        "Waning gibbous"
    } else {
        "Waning crescent"
    }
}

// D, M (sun), M' (moon), F, then longitude in 1e-6 degrees and distance in metres.
#[rustfmt::skip]
const LON_DIST: [(i8, i8, i8, i8, f64, f64); 32] = [
    (0, 0, 1, 0, 6288774.0, -20905355.0), (2, 0, -1, 0, 1274027.0, -3699111.0), (2, 0, 0, 0, 658314.0, -2955968.0),
    (0, 0, 2, 0, 213618.0, -569925.0), (0, 1, 0, 0, -185116.0, 48888.0), (0, 0, 0, 2, -114332.0, -3149.0),
    (2, 0, -2, 0, 58793.0, 246158.0), (2, -1, -1, 0, 57066.0, -152138.0), (2, 0, 1, 0, 53322.0, -170733.0),
    (2, -1, 0, 0, 45758.0, -204586.0), (0, 1, -1, 0, -40923.0, -129620.0), (1, 0, 0, 0, -34720.0, 108743.0),
    (0, 1, 1, 0, -30383.0, 104755.0), (2, 0, 0, -2, 15327.0, 10321.0), (0, 0, 1, 2, -12528.0, 0.0),
    (0, 0, 1, -2, 10980.0, 79661.0), (4, 0, -1, 0, 10675.0, -34782.0), (0, 0, 3, 0, 10034.0, -23210.0),
    (4, 0, -2, 0, 8548.0, -21636.0), (2, 1, -1, 0, -7888.0, 24208.0), (2, 1, 0, 0, -6766.0, 30824.0),
    (1, 0, -1, 0, -5163.0, -8379.0), (1, 1, 0, 0, 4987.0, -16675.0), (2, -1, 1, 0, 4036.0, -12831.0),
    (2, 0, 2, 0, 3994.0, -10445.0), (4, 0, 0, 0, 3861.0, -11650.0), (2, 0, -3, 0, 3665.0, 14403.0),
    (0, 1, -2, 0, -2689.0, -7003.0), (2, 0, -1, 2, -2602.0, 0.0), (2, -1, -2, 0, 2390.0, 10056.0),
    (1, 0, 1, 0, -2348.0, 6322.0), (2, -2, 0, 0, 2236.0, -9884.0),
];

// D, M, M', F, then latitude in 1e-6 degrees.
#[rustfmt::skip]
const LAT: [(i8, i8, i8, i8, f64); 21] = [
    (0, 0, 0, 1, 5128122.0), (0, 0, 1, 1, 280602.0), (0, 0, 1, -1, 277693.0), (2, 0, 0, -1, 173237.0),
    (2, 0, -1, 1, 55413.0), (2, 0, -1, -1, 46271.0), (2, 0, 0, 1, 32573.0), (0, 0, 2, 1, 17198.0),
    (2, 0, 1, -1, 9266.0), (0, 0, 2, -1, 8822.0), (2, -1, 0, -1, 8216.0), (2, 0, -2, -1, 4324.0),
    (2, 0, 1, 1, 4200.0), (2, 1, 0, -1, -3359.0), (2, -1, -1, 1, 2463.0), (2, -1, 0, 1, 2211.0),
    (2, -1, -1, -1, 2065.0), (0, 1, -1, -1, -1870.0), (4, 0, -1, -1, 1828.0), (0, 1, 0, 1, -1794.0),
    (0, 0, 0, 3, -1749.0),
];

/// Earth's clock runs about this far behind the planets' (delta T, 2020s).
const DELTA_T: f64 = 69.2;

struct Sky {
    /// Moon minus sun, degrees along the ecliptic, 0 to 360.
    angle: f64,
    lon: f64,
    lat: f64,
    distance_km: f64,
    /// Tilt of the Earth's axis, degrees.
    tilt: f64,
}

/// Where the moon and sun are, at Unix time `t`.
fn sky(t: f64) -> Sky {
    let c = ((t + DELTA_T) / 86400.0 + 2440587.5 - 2451545.0) / 36525.0;
    let deg = |x: f64| x.rem_euclid(360.0).to_radians();
    let l = 218.3164477 + 481267.88123421 * c - 0.0015786 * c * c;
    let d = deg(297.8501921 + 445267.1114034 * c - 0.0018819 * c * c);
    let m = deg(357.5291092 + 35999.0502909 * c - 0.0001536 * c * c);
    let mm = deg(134.9633964 + 477198.8675055 * c + 0.0087414 * c * c);
    let f = deg(93.2720950 + 483202.0175233 * c - 0.0036539 * c * c);
    let e = 1.0 - 0.002516 * c - 0.0000074 * c * c;
    let arg = |a: i8, b: i8, g: i8, h: i8| a as f64 * d + b as f64 * m + g as f64 * mm + h as f64 * f;
    let (mut sl, mut sr, mut sb) = (0.0, 0.0, 0.0);
    for &(a, b, g, h, lon, dist) in &LON_DIST {
        let k = e.powi(b.unsigned_abs() as i32);
        sl += k * lon * arg(a, b, g, h).sin();
        sr += k * dist * arg(a, b, g, h).cos();
    }
    for &(a, b, g, h, lat) in &LAT {
        sb += e.powi(b.unsigned_abs() as i32) * lat * arg(a, b, g, h).sin();
    }
    let (a1, a2) = (deg(119.75 + 131.849 * c), deg(53.09 + 479264.290 * c));
    let lr = l.to_radians();
    sl += 3958.0 * a1.sin() + 1962.0 * (lr - f).sin() + 318.0 * a2.sin();
    sb += -2235.0 * lr.sin() + 382.0 * deg(313.45 + 481266.484 * c).sin();

    // The sun, with the few arcseconds its light takes to get here.
    let sun = 280.46646 + 36000.76983 * c + (1.914602 - 0.004817 * c) * m.sin() + 0.019993 * (2.0 * m).sin() + 0.000289 * (3.0 * m).sin() - 0.00569;
    let lon = l + sl / 1e6;
    // Nutation moves both alike, so it matters only for rise and set.
    let node = deg(125.04 - 1934.136 * c);
    Sky {
        angle: (lon - sun).rem_euclid(360.0),
        lon: lon - 0.00478 * node.sin(),
        lat: sb / 1e6,
        distance_km: 385000.56 + sr / 1000.0,
        tilt: 23.439291 - 0.0130042 * c + 0.00256 * node.cos(),
    }
}

/// The middle of the moon from a spot on the ground: degrees above the horizon
/// (without the air's bending) and clockwise from north.
fn place(s: &Sky, t: f64, lat: f64, lon: f64) -> (f64, f64) {
    let (l, b, e) = (s.lon.to_radians(), s.lat.to_radians(), s.tilt.to_radians());
    let ra = (l.sin() * e.cos() - b.tan() * e.sin()).atan2(l.cos());
    let dec = (b.sin() * e.cos() + b.cos() * e.sin() * l.sin()).asin();
    let days = t / 86400.0 + 2440587.5 - 2451545.0;
    let hour = (280.46061837 + 360.98564736629 * days + lon).rem_euclid(360.0).to_radians() - ra;
    let p = lat.to_radians();
    let alt = (p.sin() * dec.sin() + p.cos() * dec.cos() * hour.cos()).asin();
    let az = (-hour.sin()).atan2(dec.tan() * p.cos() - p.sin() * hour.cos());
    (alt.to_degrees(), az.to_degrees().rem_euclid(360.0))
}

/// How far the moon's top edge is above the horizon, degrees.
fn height(t: f64, lat: f64, lon: f64) -> f64 {
    let s = sky(t);
    // The moon is close enough that it looks lower from the ground than from
    // the Earth's middle; the air bends its light up by about 34'.
    let parallax = (6378.14 / s.distance_km).asin().to_degrees();
    place(&s, t, lat, lon).0 - (0.7275 * parallax - 0.5667)
}

/// The moon passing through the Earth's shadow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eclipse {
    /// The middle of it, to within a few minutes.
    pub time: f64,
    /// Fully in the dark shadow (a red moon), or else only partly.
    pub total: bool,
    /// Whether the moon is up then at the spot.
    pub visible: bool,
}

/// More about the moon at one time and place.
#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub distance_km: f64,
    /// Degrees above the horizon (negative: below) and clockwise from north.
    pub altitude: f64,
    pub azimuth: f64,
    /// When it next stands highest, and how high in degrees.
    pub highest: (f64, f64),
    /// When it is next closest and farthest, and how far in km.
    pub closest: (f64, f64),
    pub farthest: (f64, f64),
    /// The next partial and total lunar eclipses, soonest first.
    pub eclipses: Vec<Eclipse>,
}

/// The top of `f` between `a` and `b`, where it rises and then falls.
fn top(f: impl Fn(f64) -> f64, mut a: f64, mut b: f64) -> f64 {
    while b - a > 30.0 {
        let third = (b - a) / 3.0;
        if f(a + third) < f(b - third) { a += third } else { b -= third }
    }
    (a + b) / 2.0
}

/// The first time after `now` that `f` peaks, looking every `step` seconds.
fn next_top(f: impl Fn(f64) -> f64 + Copy, now: f64, step: f64) -> f64 {
    let mut t = now;
    loop {
        let (a, b, c) = (f(t), f(t + step), f(t + 2.0 * step));
        if b >= a && b > c {
            let at = top(f, t, t + 2.0 * step);
            if at >= now { return at }
        }
        t += step;
    }
}

pub fn details(now: f64, lat: f64, lon: f64, eclipses: usize) -> Details {
    let s = sky(now);
    let from_ground = |t: f64| {
        let s = sky(t);
        let (alt, az) = place(&s, t, lat, lon);
        // Seen from the ground, not the Earth's middle.
        (alt - (6378.14 / s.distance_km * alt.to_radians().cos()).asin().to_degrees(), az)
    };
    let (altitude, azimuth) = from_ground(now);
    let up = next_top(|t| from_ground(t).0, now, 1800.0);
    let far = |t: f64| sky(t).distance_km;
    let near_at = next_top(|t| -far(t), now, 43200.0);
    let far_at = next_top(far, now, 43200.0);

    let mut list = vec![];
    // Starting a day back, so one going on right now counts.
    let mut t = now - 86400.0;
    // At most a few years without one.
    for _ in 0..100 {
        if list.len() >= eclipses {
            break;
        }
        let ahead = (180.0 - sky(t).angle).rem_euclid(360.0);
        t += ahead / 12.19 * 86400.0;
        for _ in 0..8 {
            t -= (sky(t).angle - 180.0) / 12.19 * 86400.0;
        }
        let full = sky(t);
        // Sizes as seen from here, degrees (Meeus, chapter 54). The shadow
        // is 2% wider than the solid Earth's, because of the air.
        let parallax = (6378.14 / full.distance_km).asin().to_degrees();
        let moon = (1737.4 / full.distance_km).asin().to_degrees();
        let shadow = 1.02 * (0.99834 * parallax + 0.00244 - 0.2666);
        // The closest it comes to the shadow's middle, on its tilted path.
        let miss = full.lat.abs() * 5.6_f64.to_radians().cos();
        let depth = (shadow + moon - miss) / (2.0 * moon);
        if depth > 0.0 && t > now - 7200.0 {
            list.push(Eclipse { time: t, total: depth >= 1.0, visible: height(t, lat, lon) > 0.0 });
        }
        t += 86400.0;
    }
    Details {
        distance_km: s.distance_km, altitude, azimuth,
        highest: (up, from_ground(up).0),
        closest: (near_at, far(near_at)),
        farthest: (far_at, far(far_at)),
        eclipses: list,
    }
}

/// When `f` crosses zero between `a` and `b`, to about a second.
fn crossing(f: impl Fn(f64) -> f64, mut a: f64, mut b: f64) -> f64 {
    let up = f(a) < 0.0;
    while b - a > 1.0 {
        let mid = (a + b) / 2.0;
        if (f(mid) < 0.0) == up { a = mid } else { b = mid }
    }
    (a + b) / 2.0
}

/// The moon at Unix time `now` seen from `lat`, `lon`: rises and sets over the
/// next `days`, and the next `phases` new, quarter and full moons.
pub fn moon(now: f64, lat: f64, lon: f64, days: f64, phases: usize) -> Moon {
    let s = sky(now);
    // The corner between sun, moon and us, from how far apart they look.
    let apart = (s.lat.to_radians().cos() * s.angle.to_radians().cos()).acos();
    let lit = (1.0 - apart.cos()) / 2.0;

    let mut events = vec![];
    const STEP: f64 = 600.0;
    let mut before = height(now, lat, lon);
    let up = before >= 0.0;
    for i in 0..(days * 86400.0 / STEP) as usize {
        let (a, b) = (now + i as f64 * STEP, now + (i + 1) as f64 * STEP);
        let after = height(b, lat, lon);
        if (before < 0.0) != (after < 0.0) {
            events.push(Event { time: crossing(|t| height(t, lat, lon), a, b), rise: before < 0.0 });
        }
        before = after;
    }

    let first = (s.angle / 90.0).floor() as usize + 1;
    let mut list = vec![];
    let mut t = now;
    let mut from = s.angle;
    for k in 0..phases {
        let q = first + k;
        let target = (q % 4) as f64 * 90.0;
        t += (target - from).rem_euclid(360.0) / 12.19 * 86400.0;
        for _ in 0..8 {
            let off = (sky(t).angle - target + 180.0).rem_euclid(360.0) - 180.0;
            t -= off / 12.19 * 86400.0;
        }
        list.push(Phase { time: t, quarter: (q % 4) as u8, distance_km: sky(t).distance_km });
        from = target;
    }
    Moon { angle: s.angle, lit, phases: list, events, up }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unix time of a UTC date and time.
    fn utc(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> f64 {
        let (y2, m2) = if mo <= 2 { (y - 1, mo + 12) } else { (y, mo) };
        let days = 365 * y2 + y2 / 4 - y2 / 100 + y2 / 400 + (153 * (m2 - 3) + 2) / 5 + d - 1 - 719468;
        (days * 86400 + h * 3600 + mi * 60) as f64
    }

    // Phases from the US Naval Observatory (aa.usno.navy.mil).
    #[test]
    fn phases_match_the_naval_observatory() {
        let lists: [(f64, Vec<(f64, u8)>); 3] = [
            (utc(2024, 4, 1, 0, 0), vec![
                (utc(2024, 4, 2, 3, 15), 3), (utc(2024, 4, 8, 18, 21), 0), (utc(2024, 4, 15, 19, 13), 1), (utc(2024, 4, 23, 23, 49), 2),
                (utc(2024, 5, 1, 11, 27), 3), (utc(2024, 5, 8, 3, 22), 0), (utc(2024, 5, 15, 11, 48), 1), (utc(2024, 5, 23, 13, 53), 2),
            ]),
            (utc(2025, 2, 1, 0, 0), vec![
                (utc(2025, 2, 5, 8, 2), 1), (utc(2025, 2, 12, 13, 53), 2), (utc(2025, 2, 20, 17, 32), 3), (utc(2025, 2, 28, 0, 45), 0),
                (utc(2025, 3, 6, 16, 31), 1), (utc(2025, 3, 14, 6, 55), 2), (utc(2025, 3, 22, 11, 29), 3), (utc(2025, 3, 29, 10, 58), 0),
            ]),
            (utc(2026, 12, 1, 0, 0), vec![
                (utc(2026, 12, 1, 6, 8), 3), (utc(2026, 12, 9, 0, 52), 0), (utc(2026, 12, 17, 5, 42), 1),
                (utc(2026, 12, 24, 1, 28), 2), (utc(2026, 12, 30, 18, 59), 3), (utc(2027, 1, 7, 20, 24), 0),
            ]),
        ];
        let mut worst: f64 = 0.0;
        for (start, want) in lists {
            let got = moon(start, 0.0, 0.0, 0.0, want.len()).phases;
            for (g, (t, q)) in got.iter().zip(&want) {
                assert_eq!(g.quarter, *q);
                worst = worst.max((g.time - t).abs() / 60.0);
            }
        }
        eprintln!("phases: off by at most {worst:.1} min");
        assert!(worst < 5.0, "{worst} min");
    }

    // Rises and sets from the US Naval Observatory, given to the minute.
    #[test]
    fn rise_and_set_match_the_naval_observatory() {
        let (houston, bangor, honolulu, anchorage) = ((29.76, -95.37), (44.8, -68.8), (21.3, -157.86), (61.2, -149.9));
        let cases = [
            (houston, utc(2026, 12, 22, 0, 0), vec![(11, 45, false), (21, 59, true)]),
            (houston, utc(2026, 12, 23, 0, 0), vec![(12, 56, false), (23, 7, true)]),
            (houston, utc(2026, 6, 15, 0, 0), vec![(1, 27, false), (11, 35, true)]),
            (bangor, utc(2026, 6, 15, 0, 0), vec![(0, 34, false), (8, 45, true)]),
            (honolulu, utc(2026, 3, 10, 0, 0), vec![(10, 33, true), (21, 20, false)]),
            (anchorage, utc(2026, 12, 22, 0, 0), vec![(19, 7, false), (22, 12, true)]),
            (anchorage, utc(2026, 12, 23, 0, 0), vec![(20, 26, false), (23, 16, true)]),
            (anchorage, utc(2026, 9, 5, 0, 0), vec![(3, 32, false), (5, 39, true)]),
        ];
        let mut worst: f64 = 0.0;
        for ((lat, lon), day, want) in cases {
            let got = moon(day, lat, lon, 1.0, 0).events;
            assert_eq!(got.len(), want.len(), "{lat} {day}: {got:?}");
            for (g, (h, m, rise)) in got.iter().zip(want) {
                assert_eq!(g.rise, rise);
                worst = worst.max((g.time - day - (h * 3600 + m * 60) as f64).abs() / 60.0);
            }
        }
        eprintln!("rise and set: off by at most {worst:.1} min");
        assert!(worst < 3.0, "{worst} min");
    }

    // NASA's five millennium catalog (eclipse.gsfc.nasa.gov).
    #[test]
    fn lunar_eclipses_match_nasa() {
        let want = [
            (utc(2024, 9, 18, 2, 44), false), (utc(2025, 3, 14, 6, 59), true), (utc(2025, 9, 7, 18, 12), true),
            (utc(2026, 3, 3, 11, 34), true), (utc(2026, 8, 28, 4, 13), false), (utc(2028, 1, 12, 4, 13), false),
            (utc(2028, 7, 6, 18, 20), false), (utc(2028, 12, 31, 16, 52), true), (utc(2029, 6, 26, 3, 22), true), (utc(2029, 12, 20, 22, 42), true),
        ];
        let got = details(utc(2024, 4, 1, 0, 0), 29.76, -95.37, want.len()).eclipses;
        for (g, (t, total)) in got.iter().zip(want) {
            assert!((g.time - t).abs() < 15.0 * 60.0, "{} min off", (g.time - t) / 60.0);
            assert_eq!(g.total, total);
        }
        // March 14, 2025 was seen all over the Americas; September 7 was not.
        assert!(got[1].visible && !got[2].visible);
    }

    #[test]
    fn where_it_is_and_how_far() {
        // Closest and farthest for early 2025, from published tables.
        let d = details(utc(2025, 1, 1, 0, 0), 29.76, -95.37, 0);
        assert!((d.closest.0 - utc(2025, 1, 7, 23, 37)).abs() < 3.0 * 3600.0, "{}", (d.closest.0 - utc(2025, 1, 7, 23, 37)) / 3600.0);
        assert!((d.closest.1 - 370_171.0).abs() < 200.0, "{}", d.closest.1);
        assert!((d.farthest.0 - utc(2025, 1, 21, 4, 55)).abs() < 3.0 * 3600.0);
        assert!((d.farthest.1 - 404_298.0).abs() < 200.0, "{}", d.farthest.1);
        // Rising in the east, setting in the west, highest in the south between them.
        let m = moon(utc(2026, 12, 22, 14, 0), 29.76, -95.37, 1.2, 0);
        let (rise, set) = (m.events[0], m.events[1]);
        assert!(rise.rise && !set.rise);
        let at = |t: f64| details(t, 29.76, -95.37, 0);
        assert!((45.0..135.0).contains(&at(rise.time).azimuth));
        assert!((225.0..315.0).contains(&at(set.time).azimuth));
        let high = at(rise.time).highest;
        assert!(high.0 > rise.time && high.0 < set.time && high.1 > 60.0);
        // On the horizon, give or take the air's bending.
        assert!(at(rise.time).altitude.abs() < 1.2);
    }

    #[test]
    fn how_much_is_lit() {
        // The Naval Observatory's figures are for noon UTC here (tz=0).
        for (t, want) in [(utc(2026, 12, 22, 12, 0), 0.96), (utc(2026, 12, 23, 12, 0), 0.99), (utc(2026, 3, 10, 12, 0), 0.59), (utc(2026, 9, 5, 12, 0), 0.37), (utc(2026, 6, 15, 12, 0), 0.0)] {
            let lit = moon(t, 30.0, -95.0, 0.0, 0).lit;
            assert!((lit - want).abs() < 0.02, "{lit} for {want}");
        }
    }

    #[test]
    fn names_follow_the_month() {
        assert_eq!(name(moon(utc(2026, 12, 24, 1, 0), 0.0, 0.0, 0.0, 0).angle), "Full moon");
        assert_eq!(name(moon(utc(2026, 12, 22, 12, 0), 0.0, 0.0, 0.0, 0).angle), "Waxing gibbous");
        assert_eq!(name(moon(utc(2026, 9, 5, 12, 0), 0.0, 0.0, 0.0, 0).angle), "Waning crescent");
        assert_eq!((name(359.0), name(2.0), name(90.0), name(271.0), name(45.0), name(-20.0)), ("New moon", "New moon", "First quarter", "Last quarter", "Waxing crescent", "Waning crescent"));
        // Christmas Eve 2026: the year's closest full moon.
        assert!(moon(utc(2026, 12, 22, 12, 0), 0.0, 0.0, 0.0, 1).phases[0].distance_km < 360_000.0);
    }
}
