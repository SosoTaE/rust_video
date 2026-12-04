//! Shape geometry as polylines (so every shape can also be drawn "sketchy"), the procedural
//! icon set, and conversion to tiny-skia paths.

use crate::effects::hash01;
use tiny_skia::{Path, PathBuilder};

#[derive(Clone, Debug)]
pub struct Poly {
    pub pts: Vec<(f32, f32)>,
    pub closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PartMode {
    Fill,
    /// Stroke width in icon units (icon box is 100 units wide).
    Stroke(f32),
}

#[derive(Clone, Debug)]
pub struct Part {
    pub polys: Vec<Poly>,
    pub mode: PartMode,
}

pub fn circle_pts(cx: f32, cy: f32, rx: f32, ry: f32, n: usize) -> Vec<(f32, f32)> {
    (0..n)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
            (cx + rx * a.cos(), cy + ry * a.sin())
        })
        .collect()
}

pub fn rotate_pts(pts: &mut [(f32, f32)], deg: f32) {
    let (s, c) = deg.to_radians().sin_cos();
    for p in pts.iter_mut() {
        *p = (p.0 * c - p.1 * s, p.0 * s + p.1 * c);
    }
}

pub fn rrect_pts(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<(f32, f32)> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if r < 0.5 {
        return vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
    }
    let mut v = Vec::new();
    let corners = [
        (x + w - r, y + r, -90.0f32),
        (x + w - r, y + h - r, 0.0),
        (x + r, y + h - r, 90.0),
        (x + r, y + r, 180.0),
    ];
    for (cx, cy, a0) in corners {
        for k in 0..=8 {
            let a = (a0 + 90.0 * k as f32 / 8.0).to_radians();
            v.push((cx + r * a.cos(), cy + r * a.sin()));
        }
    }
    v
}

pub fn star_pts(r: f32, points: usize, inner: f32) -> Vec<(f32, f32)> {
    let n = points.max(2) * 2;
    (0..n)
        .map(|i| {
            let rr = if i % 2 == 0 { r } else { r * inner };
            let a = std::f32::consts::TAU * i as f32 / n as f32 - std::f32::consts::FRAC_PI_2;
            (rr * a.cos(), rr * a.sin())
        })
        .collect()
}

/// Circle cut into horizontal slices in its lower half (synthwave sun).
pub fn sun_polys(r: f32, slices: usize) -> Vec<Poly> {
    let mut out = Vec::new();
    // Bands from top (-r) to bottom (r). Upper half solid; lower half alternates gaps that grow.
    let mut bands: Vec<(f32, f32)> = vec![(-r, 0.05 * r)];
    let n = slices.max(1);
    let mut y = 0.05 * r;
    let lower = r - y;
    let unit = lower / n as f32;
    for i in 0..n {
        let gap = unit * (0.18 + 0.5 * i as f32 / n as f32);
        let y0 = y + gap;
        let y1 = (y + unit).min(r);
        if y1 > y0 {
            bands.push((y0, y1));
        }
        y += unit;
    }
    for (y0, y1) in bands {
        let mut left = Vec::new();
        let mut right = Vec::new();
        let steps = 12;
        for k in 0..=steps {
            let yy = y0 + (y1 - y0) * k as f32 / steps as f32;
            let hw = (r * r - yy * yy).max(0.0).sqrt();
            right.push((hw, yy));
            left.push((-hw, yy));
        }
        left.reverse();
        let mut pts = right;
        pts.extend(left);
        out.push(Poly { pts, closed: true });
    }
    out
}

/// Organic blob outline.
pub fn blob_pts(r: f32, seed: u32) -> Vec<(f32, f32)> {
    let n = 64;
    let ph: Vec<f32> = (0..3).map(|k| hash01(seed, k) * 6.28).collect();
    (0..n)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / n as f32;
            let rr = r
                * (1.0
                    + 0.10 * (3.0 * a + ph[0]).sin()
                    + 0.06 * (5.0 * a + ph[1]).sin()
                    + 0.04 * (2.0 * a + ph[2]).cos());
            (rr * a.cos(), rr * a.sin())
        })
        .collect()
}

/// Build a path from polylines. `sketch` = Some((amplitude, seed)) wobbles every point and
/// subdivides long segments so straight lines look hand drawn.
pub fn polys_to_path(polys: &[Poly], sketch: Option<(f32, u32)>) -> Option<Path> {
    let mut pb = PathBuilder::new();
    for (pi, poly) in polys.iter().enumerate() {
        if poly.pts.len() < 2 {
            continue;
        }
        let pts: Vec<(f32, f32)> = match sketch {
            None => poly.pts.clone(),
            Some((amp, seed)) => {
                let mut v = Vec::new();
                let n = poly.pts.len();
                let segs = if poly.closed { n } else { n - 1 };
                let mut idx = 0u32;
                for i in 0..segs {
                    let a = poly.pts[i];
                    let b = poly.pts[(i + 1) % n];
                    let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
                    let steps = ((len / (amp * 8.0).max(1.0)).ceil() as usize).clamp(1, 40);
                    for k in 0..steps {
                        let t = k as f32 / steps as f32;
                        let x = a.0 + (b.0 - a.0) * t;
                        let y = a.1 + (b.1 - a.1) * t;
                        let s = seed.wrapping_mul(131).wrapping_add(pi as u32 * 977);
                        let jx = (hash01(s, idx * 2) - 0.5) * 2.0 * amp;
                        let jy = (hash01(s, idx * 2 + 1) - 0.5) * 2.0 * amp;
                        v.push((x + jx, y + jy));
                        idx += 1;
                    }
                }
                if !poly.closed {
                    let l = poly.pts[n - 1];
                    v.push((l.0, l.1));
                } else {
                    // Hand-drawn closed shapes overshoot their start a little.
                    let f = v[0];
                    v.push((f.0 + amp * 0.8, f.1 - amp * 0.5));
                }
                v
            }
        };
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            pb.line_to(p.0, p.1);
        }
        if poly.closed && sketch.is_none() {
            pb.close();
        }
    }
    pb.finish()
}

pub fn path_length(polys: &[Poly]) -> f32 {
    let mut l = 0.0;
    for p in polys {
        let n = p.pts.len();
        if n < 2 {
            continue;
        }
        let segs = if p.closed { n } else { n - 1 };
        for i in 0..segs {
            let a = p.pts[i];
            let b = p.pts[(i + 1) % n];
            l += ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        }
    }
    l
}

fn poly(pts: Vec<(f32, f32)>, closed: bool) -> Poly {
    Poly { pts, closed }
}
fn fill(polys: Vec<Poly>) -> Part {
    Part {
        polys,
        mode: PartMode::Fill,
    }
}
fn stroke(w: f32, polys: Vec<Poly>) -> Part {
    Part {
        polys,
        mode: PartMode::Stroke(w),
    }
}
fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<(f32, f32)> {
    vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}
fn line(a: (f32, f32), b: (f32, f32)) -> Poly {
    poly(vec![a, b], false)
}

pub const ICON_NAMES: &[&str] = &[
    "house", "dumbbell", "coin", "flame", "plane", "chip", "star", "atom", "note", "bag", "heart",
    "check", "arrow", "bolt", "pin", "clock", "play", "leaf", "trend", "globe", "sparkle", "quote",
];

/// Icons are drawn in a 100x100 box centred on the origin.
pub fn icon(name: &str) -> Option<Vec<Part>> {
    let p = match name {
        "house" => vec![
            stroke(8.0, vec![poly(vec![(-46.0, 2.0), (0.0, -40.0), (46.0, 2.0)], false)]),
            stroke(8.0, vec![poly(vec![(-32.0, -8.0), (-32.0, 42.0), (32.0, 42.0), (32.0, -8.0)], false)]),
            fill(vec![poly(rect(-9.0, 16.0, 9.0, 42.0), true)]),
        ],
        "dumbbell" => vec![
            stroke(9.0, vec![line((-32.0, 0.0), (32.0, 0.0))]),
            fill(vec![
                poly(rect(-40.0, -24.0, -28.0, 24.0), true),
                poly(rect(28.0, -24.0, 40.0, 24.0), true),
                poly(rect(-50.0, -13.0, -40.0, 13.0), true),
                poly(rect(40.0, -13.0, 50.0, 13.0), true),
            ]),
        ],
        "coin" => vec![
            stroke(7.0, vec![poly(circle_pts(0.0, 0.0, 44.0, 44.0, 64), true)]),
            stroke(6.0, vec![
                poly(
                    vec![
                        (14.0, -14.0), (8.0, -19.0), (-6.0, -19.0), (-14.0, -12.0), (-12.0, -3.0),
                        (0.0, 0.0), (12.0, 3.0), (15.0, 11.0), (7.0, 19.0), (-7.0, 19.0), (-15.0, 13.0),
                    ],
                    false,
                ),
                line((0.0, -28.0), (0.0, 28.0)),
            ]),
        ],
        "flame" => vec![fill(vec![poly(
            vec![
                (0.0, -48.0), (12.0, -30.0), (28.0, -12.0), (34.0, 10.0), (26.0, 32.0), (10.0, 46.0),
                (-10.0, 46.0), (-26.0, 32.0), (-34.0, 12.0), (-28.0, -8.0), (-16.0, -20.0),
                (-12.0, -4.0), (-4.0, -18.0),
            ],
            true,
        )])],
        "plane" => vec![fill(vec![poly(
            vec![
                (0.0, -48.0), (6.0, -40.0), (6.0, -12.0), (46.0, 8.0), (46.0, 17.0), (6.0, 7.0),
                (6.0, 30.0), (18.0, 40.0), (18.0, 46.0), (0.0, 41.0), (-18.0, 46.0), (-18.0, 40.0),
                (-6.0, 30.0), (-6.0, 7.0), (-46.0, 17.0), (-46.0, 8.0), (-6.0, -12.0), (-6.0, -40.0),
            ],
            true,
        )])],
        "chip" => {
            let mut pins = Vec::new();
            for k in [-16.0, 0.0, 16.0] {
                pins.push(line((k, -30.0), (k, -46.0)));
                pins.push(line((k, 30.0), (k, 46.0)));
                pins.push(line((-30.0, k), (-46.0, k)));
                pins.push(line((30.0, k), (46.0, k)));
            }
            vec![
                stroke(7.0, vec![poly(rect(-29.0, -29.0, 29.0, 29.0), true)]),
                fill(vec![poly(rect(-12.0, -12.0, 12.0, 12.0), true)]),
                stroke(5.0, pins),
            ]
        }
        "star" => vec![fill(vec![poly(star_pts(48.0, 5, 0.45), true)])],
        "sparkle" => vec![fill(vec![poly(star_pts(48.0, 4, 0.28), true)])],
        "atom" => {
            let mut orbits = Vec::new();
            for a in [0.0, 60.0, 120.0] {
                let mut pts = circle_pts(0.0, 0.0, 46.0, 17.0, 64);
                rotate_pts(&mut pts, a);
                orbits.push(poly(pts, true));
            }
            vec![
                stroke(5.0, orbits),
                fill(vec![poly(circle_pts(0.0, 0.0, 9.0, 9.0, 24), true)]),
            ]
        }
        "note" => vec![
            fill(vec![
                poly(circle_pts(-22.0, 30.0, 13.0, 10.0, 32), true),
                poly(circle_pts(22.0, 22.0, 13.0, 10.0, 32), true),
                poly(vec![(-12.0, -30.0), (34.0, -40.0), (34.0, -27.0), (-12.0, -17.0)], true),
            ]),
            stroke(6.0, vec![line((-12.0, 30.0), (-12.0, -28.0)), line((32.0, 22.0), (32.0, -38.0))]),
        ],
        "bag" => {
            let mut handle = Vec::new();
            for k in 0..=16 {
                let a = std::f32::consts::PI + std::f32::consts::PI * k as f32 / 16.0;
                handle.push((17.0 * a.cos(), -14.0 + 20.0 * a.sin()));
            }
            vec![
                fill(vec![poly(rrect_pts(-36.0, -14.0, 72.0, 60.0, 8.0), true)]),
                stroke(7.0, vec![poly(handle, false)]),
            ]
        }
        "heart" => {
            let pts: Vec<(f32, f32)> = (0..64)
                .map(|i| {
                    let t = std::f32::consts::TAU * i as f32 / 64.0;
                    let x = 16.0 * t.sin().powi(3);
                    let y = -(13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos());
                    (x * 2.8, y * 2.8 - 4.0)
                })
                .collect();
            vec![fill(vec![poly(pts, true)])]
        }
        "check" => vec![stroke(11.0, vec![poly(vec![(-36.0, 2.0), (-10.0, 28.0), (38.0, -26.0)], false)])],
        "arrow" => vec![stroke(
            10.0,
            vec![line((-40.0, 0.0), (34.0, 0.0)), poly(vec![(12.0, -22.0), (36.0, 0.0), (12.0, 22.0)], false)],
        )],
        "bolt" => vec![fill(vec![poly(
            vec![(10.0, -48.0), (-30.0, 6.0), (-4.0, 6.0), (-12.0, 48.0), (30.0, -10.0), (4.0, -10.0)],
            true,
        )])],
        "pin" => {
            let mut outer = Vec::new();
            for k in 0..=40 {
                let a = (150.0 + 240.0 * k as f32 / 40.0).to_radians();
                outer.push((32.0 * a.cos(), -12.0 + 32.0 * a.sin()));
            }
            outer.push((0.0, 48.0));
            vec![fill(vec![
                poly(outer, true),
                poly(circle_pts(0.0, -12.0, 12.0, 12.0, 24), true),
            ])]
        }
        "clock" => vec![stroke(
            7.0,
            vec![
                poly(circle_pts(0.0, 0.0, 44.0, 44.0, 64), true),
                poly(vec![(0.0, -28.0), (0.0, 0.0), (20.0, 12.0)], false),
            ],
        )],
        "play" => vec![
            stroke(6.0, vec![poly(circle_pts(0.0, 0.0, 46.0, 46.0, 64), true)]),
            fill(vec![poly(vec![(-14.0, -24.0), (26.0, 0.0), (-14.0, 24.0)], true)]),
        ],
        "leaf" => {
            let mut pts = Vec::new();
            for k in 0..=24 {
                let t = k as f32 / 24.0;
                let x = -40.0 + 80.0 * t;
                let y = 40.0 - 80.0 * t;
                let bulge = 26.0 * (std::f32::consts::PI * t).sin();
                pts.push((x - bulge * 0.707, y - bulge * 0.707));
            }
            for k in (0..=24).rev() {
                let t = k as f32 / 24.0;
                let x = -40.0 + 80.0 * t;
                let y = 40.0 - 80.0 * t;
                let bulge = 26.0 * (std::f32::consts::PI * t).sin();
                pts.push((x + bulge * 0.707, y + bulge * 0.707));
            }
            vec![fill(vec![poly(pts, true)])]
        }
        "trend" => vec![stroke(
            9.0,
            vec![
                poly(vec![(-46.0, 32.0), (-16.0, 2.0), (4.0, 18.0), (40.0, -24.0)], false),
                poly(vec![(18.0, -26.0), (42.0, -26.0), (42.0, -2.0)], false),
            ],
        )],
        "globe" => vec![stroke(
            6.0,
            vec![
                poly(circle_pts(0.0, 0.0, 44.0, 44.0, 64), true),
                poly(circle_pts(0.0, 0.0, 18.0, 44.0, 48), true),
                line((-44.0, 0.0), (44.0, 0.0)),
                line((-38.0, -22.0), (38.0, -22.0)),
                line((-38.0, 22.0), (38.0, 22.0)),
            ],
        )],
        "quote" => {
            let mut v = Vec::new();
            for cx in [-20.0f32, 22.0] {
                let mut pts = circle_pts(cx, 4.0, 15.0, 15.0, 28);
                pts.truncate(22);
                pts.push((cx + 2.0, -30.0));
                v.push(poly(pts, true));
            }
            vec![fill(v)]
        }
        _ => return None,
    };
    Some(p)
}
