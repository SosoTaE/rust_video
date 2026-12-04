//! SVG path data (`d` strings) -> cubic Bezier subpaths, plus the helpers built on them: tiny-skia
//! paths, flattening (for length, draw-on, sketchy jitter and motion paths), morphing and a
//! Catmull-Rom curve through points.
//!
//! Every segment is stored as a cubic (lines and quadratics are converted exactly, arcs to within
//! a fraction of a pixel), so two paths with the same structure can be interpolated point by point.

use anyhow::{bail, Result};
use tiny_skia::{Path, PathBuilder};

pub type P = (f32, f32);

#[derive(Clone, Debug, PartialEq)]
pub struct Sub {
    pub start: P,
    /// (control 1, control 2, end point)
    pub cubics: Vec<[P; 3]>,
    pub closed: bool,
}

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Lexer<'a> {
    fn skip_sep(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }
    fn peek_cmd(&mut self) -> Option<u8> {
        self.skip_sep();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() && c != b'e' && c != b'E' {
            Some(c)
        } else {
            None
        }
    }
    fn at_number(&mut self) -> bool {
        self.skip_sep();
        matches!(self.s.get(self.i), Some(c) if c.is_ascii_digit() || *c == b'-' || *c == b'+' || *c == b'.')
    }
    fn number(&mut self) -> Result<f32> {
        self.skip_sep();
        let st = self.i;
        let s = self.s;
        if self.i < s.len() && (s[self.i] == b'-' || s[self.i] == b'+') {
            self.i += 1;
        }
        let mut dot = false;
        while self.i < s.len() {
            let c = s[self.i];
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !dot {
                dot = true;
                self.i += 1;
            } else if (c == b'e' || c == b'E') && self.i > st {
                self.i += 1;
                if self.i < s.len() && (s[self.i] == b'-' || s[self.i] == b'+') {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        let txt = std::str::from_utf8(&s[st..self.i]).unwrap_or("");
        txt.parse::<f32>()
            .map_err(|_| anyhow::anyhow!("expected a number at character {} (found '{}')", st, txt))
    }
    /// Arc flags may be written without separators ("a10 10 0 0110 10").
    fn flag(&mut self) -> Result<bool> {
        self.skip_sep();
        match self.s.get(self.i) {
            Some(b'0') => {
                self.i += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.i += 1;
                Ok(true)
            }
            _ => bail!("expected an arc flag (0 or 1) at character {}", self.i),
        }
    }
}

fn line_cubic(a: P, b: P) -> [P; 3] {
    [
        (a.0 + (b.0 - a.0) / 3.0, a.1 + (b.1 - a.1) / 3.0),
        (a.0 + (b.0 - a.0) * 2.0 / 3.0, a.1 + (b.1 - a.1) * 2.0 / 3.0),
        b,
    ]
}

fn quad_cubic(a: P, c: P, b: P) -> [P; 3] {
    [
        (a.0 + (c.0 - a.0) * 2.0 / 3.0, a.1 + (c.1 - a.1) * 2.0 / 3.0),
        (b.0 + (c.0 - b.0) * 2.0 / 3.0, b.1 + (c.1 - b.1) * 2.0 / 3.0),
        b,
    ]
}

/// SVG elliptical arc (endpoint parameterisation) as cubics, per the SVG implementation notes.
#[allow(clippy::too_many_arguments)]
fn arc_cubics(p0: P, rx: f32, ry: f32, phi_deg: f32, large: bool, sweep: bool, p1: P, out: &mut Vec<[P; 3]>) {
    if (p0.0 - p1.0).abs() < 1e-6 && (p0.1 - p1.1).abs() < 1e-6 {
        return;
    }
    let (mut rx, mut ry) = (rx.abs() as f64, ry.abs() as f64);
    if rx < 1e-9 || ry < 1e-9 {
        out.push(line_cubic(p0, p1));
        return;
    }
    let phi = (phi_deg as f64).to_radians();
    let (sp, cp) = phi.sin_cos();
    let (x0, y0, x1, y1) = (p0.0 as f64, p0.1 as f64, p1.0 as f64, p1.1 as f64);
    let dx = (x0 - x1) / 2.0;
    let dy = (y0 - y1) / 2.0;
    let x1p = cp * dx + sp * dy;
    let y1p = -sp * dx + cp * dy;
    let lam = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
    if lam > 1.0 {
        rx *= lam.sqrt();
        ry *= lam.sqrt();
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut co = (num / den).max(0.0).sqrt();
    if large == sweep {
        co = -co;
    }
    let cxp = co * rx * y1p / ry;
    let cyp = -co * ry * x1p / rx;
    let cx = cp * cxp - sp * cyp + (x0 + x1) / 2.0;
    let cy = sp * cxp + cp * cyp + (y0 + y1) / 2.0;
    let ang = |ux: f64, uy: f64, vx: f64, vy: f64| -> f64 {
        let d = (ux * vx + uy * vy) / ((ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt());
        let a = d.clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 {
            -a
        } else {
            a
        }
    };
    let th1 = ang(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry);
    let mut dth = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry);
    let tau = std::f64::consts::TAU;
    if !sweep && dth > 0.0 {
        dth -= tau;
    } else if sweep && dth < 0.0 {
        dth += tau;
    }
    let n = (dth.abs() / (std::f64::consts::FRAC_PI_2)).ceil().max(1.0) as usize;
    let step = dth / n as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let pt = |t: f64| -> (f64, f64) {
        let (s, c) = t.sin_cos();
        (cx + rx * c * cp - ry * s * sp, cy + rx * c * sp + ry * s * cp)
    };
    let der = |t: f64| -> (f64, f64) {
        let (s, c) = t.sin_cos();
        (-rx * s * cp - ry * c * sp, -rx * s * sp + ry * c * cp)
    };
    for i in 0..n {
        let a = th1 + step * i as f64;
        let b = a + step;
        let (pa, pb) = (pt(a), pt(b));
        let (da, db) = (der(a), der(b));
        let end = if i + 1 == n { p1 } else { (pb.0 as f32, pb.1 as f32) };
        out.push([
            ((pa.0 + k * da.0) as f32, (pa.1 + k * da.1) as f32),
            ((pb.0 - k * db.0) as f32, (pb.1 - k * db.1) as f32),
            end,
        ]);
    }
}

/// Parse SVG path data. Supports M L H V C S Q T A Z in absolute and relative forms.
pub fn parse(d: &str) -> Result<Vec<Sub>> {
    let mut lx = Lexer { s: d.as_bytes(), i: 0 };
    let mut subs: Vec<Sub> = Vec::new();
    let mut cur: P = (0.0, 0.0);
    let mut start: P = (0.0, 0.0);
    let mut last_c2: Option<P> = None; // for S
    let mut last_q: Option<P> = None; // for T
    let mut cmd: u8 = 0;
    let push = |subs: &mut Vec<Sub>, c: [P; 3], start: P| {
        if subs.last().map(|s| s.closed).unwrap_or(true) {
            subs.push(Sub { start, cubics: Vec::new(), closed: false });
        }
        subs.last_mut().unwrap().cubics.push(c);
    };
    loop {
        if let Some(c) = lx.peek_cmd() {
            if subs.is_empty() && c != b'M' && c != b'm' {
                bail!("path data must start with M (move to), found '{}'", c as char);
            }
            cmd = c;
            lx.i += 1;
        } else if !lx.at_number() {
            lx.skip_sep();
            if lx.i >= lx.s.len() {
                break;
            }
            bail!("unexpected character '{}' at {}", lx.s[lx.i] as char, lx.i);
        } else if cmd == 0 {
            bail!("path data must start with a command (M)");
        }
        let rel = cmd.is_ascii_lowercase();
        let o = if rel { cur } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            b'M' => {
                let p = (lx.number()? + o.0, lx.number()? + o.1);
                // Drop an empty trailing subpath (a bare move).
                if let Some(s) = subs.last() {
                    if s.cubics.is_empty() {
                        subs.pop();
                    }
                }
                subs.push(Sub { start: p, cubics: Vec::new(), closed: false });
                cur = p;
                start = p;
                // Further coordinate pairs after M are implicit L/l.
                cmd = if rel { b'l' } else { b'L' };
                last_c2 = None;
                last_q = None;
                continue;
            }
            b'L' => {
                let p = (lx.number()? + o.0, lx.number()? + o.1);
                push(&mut subs, line_cubic(cur, p), start);
                cur = p;
                last_c2 = None;
                last_q = None;
            }
            b'H' => {
                let x = lx.number()? + o.0;
                let p = (x, cur.1);
                push(&mut subs, line_cubic(cur, p), start);
                cur = p;
                last_c2 = None;
                last_q = None;
            }
            b'V' => {
                let y = lx.number()? + o.1;
                let p = (cur.0, y);
                push(&mut subs, line_cubic(cur, p), start);
                cur = p;
                last_c2 = None;
                last_q = None;
            }
            b'C' => {
                let c1 = (lx.number()? + o.0, lx.number()? + o.1);
                let c2 = (lx.number()? + o.0, lx.number()? + o.1);
                let p = (lx.number()? + o.0, lx.number()? + o.1);
                push(&mut subs, [c1, c2, p], start);
                cur = p;
                last_c2 = Some(c2);
                last_q = None;
            }
            b'S' => {
                let c1 = match last_c2 {
                    Some(c) => (2.0 * cur.0 - c.0, 2.0 * cur.1 - c.1),
                    None => cur,
                };
                let c2 = (lx.number()? + o.0, lx.number()? + o.1);
                let p = (lx.number()? + o.0, lx.number()? + o.1);
                push(&mut subs, [c1, c2, p], start);
                cur = p;
                last_c2 = Some(c2);
                last_q = None;
            }
            b'Q' => {
                let c = (lx.number()? + o.0, lx.number()? + o.1);
                let p = (lx.number()? + o.0, lx.number()? + o.1);
                push(&mut subs, quad_cubic(cur, c, p), start);
                cur = p;
                last_q = Some(c);
                last_c2 = None;
            }
            b'T' => {
                let c = match last_q {
                    Some(q) => (2.0 * cur.0 - q.0, 2.0 * cur.1 - q.1),
                    None => cur,
                };
                let p = (lx.number()? + o.0, lx.number()? + o.1);
                push(&mut subs, quad_cubic(cur, c, p), start);
                cur = p;
                last_q = Some(c);
                last_c2 = None;
            }
            b'A' => {
                let rx = lx.number()?;
                let ry = lx.number()?;
                let rot = lx.number()?;
                let large = lx.flag()?;
                let sweep = lx.flag()?;
                let p = (lx.number()? + o.0, lx.number()? + o.1);
                let mut cs = Vec::new();
                arc_cubics(cur, rx, ry, rot, large, sweep, p, &mut cs);
                for c in cs {
                    push(&mut subs, c, start);
                }
                cur = p;
                last_c2 = None;
                last_q = None;
            }
            b'Z' => {
                if let Some(s) = subs.last_mut() {
                    if !s.closed {
                        if (cur.0 - s.start.0).abs() > 1e-4 || (cur.1 - s.start.1).abs() > 1e-4 {
                            s.cubics.push(line_cubic(cur, s.start));
                        }
                        s.closed = true;
                    }
                }
                cur = start;
                last_c2 = None;
                last_q = None;
                // A number straight after Z is an error in SVG; require a new command.
                if lx.at_number() {
                    bail!("numbers after Z must start with a new command (M/L/...)");
                }
                cmd = 0;
                continue;
            }
            other => bail!("unsupported path command '{}'", other as char),
        }
    }
    subs.retain(|s| !s.cubics.is_empty());
    if subs.is_empty() {
        bail!("path data draws nothing");
    }
    Ok(subs)
}

/// Apply `f` to every point.
pub fn map(subs: &[Sub], f: impl Fn(P) -> P) -> Vec<Sub> {
    subs.iter()
        .map(|s| Sub {
            start: f(s.start),
            cubics: s.cubics.iter().map(|c| [f(c[0]), f(c[1]), f(c[2])]).collect(),
            closed: s.closed,
        })
        .collect()
}

pub fn bounds(subs: &[Sub]) -> (f32, f32, f32, f32) {
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for s in subs {
        for p in std::iter::once(&s.start).chain(s.cubics.iter().flat_map(|c| c.iter())) {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
    }
    (x0, y0, x1, y1)
}

pub fn to_path(subs: &[Sub]) -> Option<Path> {
    let mut pb = PathBuilder::new();
    for s in subs {
        pb.move_to(s.start.0, s.start.1);
        for c in &s.cubics {
            pb.cubic_to(c[0].0, c[0].1, c[1].0, c[1].1, c[2].0, c[2].1);
        }
        if s.closed {
            pb.close();
        }
    }
    pb.finish()
}

fn cubic_at(a: P, c: &[P; 3], t: f32) -> P {
    let u = 1.0 - t;
    let (b0, b1, b2, b3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    (
        b0 * a.0 + b1 * c[0].0 + b2 * c[1].0 + b3 * c[2].0,
        b0 * a.1 + b1 * c[0].1 + b2 * c[1].1 + b3 * c[2].1,
    )
}

/// Flatten into polylines with segments of roughly `step` px.
pub fn flatten(subs: &[Sub], step: f32) -> Vec<(Vec<P>, bool)> {
    let step = step.max(0.25);
    subs.iter()
        .map(|s| {
            let mut pts = vec![s.start];
            let mut a = s.start;
            for c in &s.cubics {
                // Control polygon length bounds the curve length.
                let poly = dist(a, c[0]) + dist(c[0], c[1]) + dist(c[1], c[2]);
                let n = ((poly / step).ceil() as usize).clamp(1, 400);
                for k in 1..=n {
                    pts.push(cubic_at(a, c, k as f32 / n as f32));
                }
                a = c[2];
            }
            (pts, s.closed)
        })
        .collect()
}

pub fn dist(a: P, b: P) -> f32 {
    ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt()
}

/// Linear interpolation between two paths of the same structure.
pub fn lerp(a: &[Sub], b: &[Sub], t: f32) -> Vec<Sub> {
    let l = |p: P, q: P| (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
    a.iter()
        .zip(b)
        .map(|(x, y)| Sub {
            start: l(x.start, y.start),
            cubics: x.cubics.iter().zip(&y.cubics).map(|(c, d)| [l(c[0], d[0]), l(c[1], d[1]), l(c[2], d[2])]).collect(),
            closed: x.closed,
        })
        .collect()
}

/// Split cubics (at t = 0.5) until `subs` has `n` segments in total per subpath, so two paths with
/// different segment counts can morph. Only the subpath counts must match.
pub fn equalize(a: &mut [Sub], b: &mut [Sub]) -> Result<()> {
    if a.len() != b.len() {
        bail!(
            "morph needs the same number of subpaths (M ... commands) in both paths: {} vs {}",
            a.len(),
            b.len()
        );
    }
    for (x, y) in a.iter_mut().zip(b.iter_mut()) {
        while x.cubics.len() < y.cubics.len() {
            split_longest(x);
        }
        while y.cubics.len() < x.cubics.len() {
            split_longest(y);
        }
    }
    Ok(())
}

fn split_longest(s: &mut Sub) {
    let mut best = 0;
    let mut best_l = -1.0;
    let mut a = s.start;
    for (i, c) in s.cubics.iter().enumerate() {
        let l = dist(a, c[2]) + dist(a, c[0]) + dist(c[1], c[2]);
        if l > best_l {
            best_l = l;
            best = i;
        }
        a = c[2];
    }
    let a = if best == 0 { s.start } else { s.cubics[best - 1][2] };
    let c = s.cubics[best];
    // de Casteljau at 0.5
    let m = |p: P, q: P| ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
    let p01 = m(a, c[0]);
    let p12 = m(c[0], c[1]);
    let p23 = m(c[1], c[2]);
    let p012 = m(p01, p12);
    let p123 = m(p12, p23);
    let mid = m(p012, p123);
    s.cubics[best] = [p01, p012, mid];
    s.cubics.insert(best + 1, [p123, p23, c[2]]);
}

/// A smooth curve through `pts` (Catmull-Rom converted to cubics).
/// A circular arc from angle a0 to a1 (radians, clockwise in screen space), as cubic segments of
/// at most 90 degrees each.
pub fn arc(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Sub {
    let n = (((a1 - a0).abs() / std::f32::consts::FRAC_PI_2).ceil() as usize).max(1);
    let step = (a1 - a0) / n as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let pt = |a: f32| (cx + r * a.cos(), cy + r * a.sin());
    let mut cubics = Vec::with_capacity(n);
    for i in 0..n {
        let (s, e) = (a0 + step * i as f32, a0 + step * (i + 1) as f32);
        let (p0, p3) = (pt(s), pt(e));
        let c1 = (p0.0 - k * r * s.sin(), p0.1 + k * r * s.cos());
        let c2 = (p3.0 + k * r * e.sin(), p3.1 - k * r * e.cos());
        cubics.push([c1, c2, p3]);
    }
    Sub { start: pt(a0), cubics, closed: false }
}

pub fn through_points(pts: &[P], closed: bool) -> Vec<Sub> {
    let n = pts.len();
    if n < 2 {
        return vec![Sub { start: pts.first().copied().unwrap_or((0.0, 0.0)), cubics: vec![], closed: false }];
    }
    let get = |i: isize| -> P {
        if closed {
            pts[i.rem_euclid(n as isize) as usize]
        } else {
            pts[i.clamp(0, n as isize - 1) as usize]
        }
    };
    let segs = if closed { n } else { n - 1 };
    let mut cubics = Vec::new();
    for i in 0..segs as isize {
        let (p0, p1, p2, p3) = (get(i - 1), get(i), get(i + 1), get(i + 2));
        let c1 = (p1.0 + (p2.0 - p0.0) / 6.0, p1.1 + (p2.1 - p0.1) / 6.0);
        let c2 = (p2.0 - (p3.0 - p1.0) / 6.0, p2.1 - (p3.1 - p1.1) / 6.0);
        cubics.push([c1, c2, p2]);
    }
    vec![Sub { start: pts[0], cubics, closed }]
}

/// A path sampled by arc length (for motion along a path).
#[derive(Debug)]
pub struct Sampled {
    pub pts: Vec<P>,
    /// Cumulative length at each point.
    pub cum: Vec<f32>,
}

impl Sampled {
    pub fn new(subs: &[Sub]) -> Sampled {
        let mut pts: Vec<P> = Vec::new();
        for (poly, closed) in flatten(subs, 2.0) {
            pts.extend(poly.iter().copied());
            if closed {
                pts.push(poly[0]);
            }
        }
        let mut cum = Vec::with_capacity(pts.len());
        let mut l = 0.0;
        for i in 0..pts.len() {
            if i > 0 {
                l += dist(pts[i - 1], pts[i]);
            }
            cum.push(l);
        }
        Sampled { pts, cum }
    }
    pub fn length(&self) -> f32 {
        *self.cum.last().unwrap_or(&0.0)
    }
    /// Point and direction (degrees) at fraction `p` of the length.
    pub fn at(&self, p: f32) -> (P, f32) {
        let n = self.pts.len();
        if n == 0 {
            return ((0.0, 0.0), 0.0);
        }
        if n == 1 {
            return (self.pts[0], 0.0);
        }
        let target = p.clamp(0.0, 1.0) * self.length();
        let i = match self.cum.binary_search_by(|v| v.partial_cmp(&target).unwrap_or(std::cmp::Ordering::Less)) {
            Ok(i) => i.max(1),
            Err(i) => i.clamp(1, n - 1),
        };
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let seg = (self.cum[i] - self.cum[i - 1]).max(1e-6);
        let k = ((target - self.cum[i - 1]) / seg).clamp(0.0, 1.0);
        let pt = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
        let ang = (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
        (pt, ang)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_basic_commands() {
        let s = parse("M0 0 L10 0 H20 V10 Z").unwrap();
        assert_eq!(s.len(), 1);
        assert!(s[0].closed);
        assert_eq!(s[0].cubics.len(), 4);
        assert_eq!(s[0].cubics[2][2], (20.0, 10.0));
    }
    #[test]
    fn relative_and_implicit() {
        let s = parse("m10 10 10 0 0 10").unwrap();
        assert_eq!(s[0].cubics.last().unwrap()[2], (20.0, 20.0));
        let s = parse("M0,0c1,1 2,2 3,3s1,1 2,2").unwrap();
        assert_eq!(s[0].cubics[1][2], (5.0, 5.0));
    }
    #[test]
    fn arc_endpoints() {
        let s = parse("M0 0 A10 10 0 0 1 20 0").unwrap();
        assert_eq!(s[0].cubics.last().unwrap()[2], (20.0, 0.0));
        // Half circle of radius 10: length ~31.4
        let l = Sampled::new(&s).length();
        assert!((l - 31.4).abs() < 0.5, "{l}");
        // Compact flags
        assert!(parse("M0 0a10 10 0 0110 10").is_ok());
    }
    #[test]
    fn exponents_and_errors() {
        assert!(parse("M1e1 0 L 2.5e-1,3").is_ok());
        assert!(parse("L 1 2").is_err());
        assert!(parse("M 0 0 X 1").is_err());
    }
    #[test]
    fn morph_equalizes() {
        let mut a = parse("M0 0 L10 0 L10 10 Z").unwrap();
        let mut b = parse("M0 0 L10 0 L10 10 L0 10 L0 5 Z").unwrap();
        equalize(&mut a, &mut b).unwrap();
        assert_eq!(a[0].cubics.len(), b[0].cubics.len());
    }
}
