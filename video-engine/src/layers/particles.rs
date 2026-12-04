//! Stateless particle systems: every particle's position is a closed-form function of time, so any
//! frame can be rendered independently (and in parallel).

use crate::color::Rgba;
use crate::effects::hash01;
use crate::render::Ctx;
use anyhow::{bail, Result};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PKind {
    Dot,
    Square,
    Confetti,
    Star,
    Sparkle,
    Bubble,
    Ember,
    Streak,
}

pub const PARTICLE_KINDS: &[&str] = &[
    "dot", "square", "confetti", "star", "sparkle", "bubble", "ember", "streak",
];

impl PKind {
    pub fn parse(s: &str) -> Result<PKind> {
        Ok(match s {
            "dot" | "dust" | "snow" => PKind::Dot,
            "square" => PKind::Square,
            "confetti" => PKind::Confetti,
            "star" | "stars" => PKind::Star,
            "sparkle" | "sparkles" => PKind::Sparkle,
            "bubble" | "bubbles" => PKind::Bubble,
            "ember" | "embers" => PKind::Ember,
            "streak" => PKind::Streak,
            _ => bail!("unknown particle kind '{}'. Valid: {}", s, PARTICLE_KINDS.join(", ")),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Particles {
    pub kind: PKind,
    pub count: usize,
    /// Spawn area in parent space (x, y, w, h). For bursts, the centre is the origin.
    pub area: (f32, f32, f32, f32),
    pub colors: Vec<Rgba>,
    pub size: (f32, f32),
    /// px/s
    pub speed: f32,
    /// Direction of travel in degrees (0 = right, 90 = down).
    pub angle: f32,
    pub spread: f32,
    pub seed: u32,
    /// 0 = steady alpha, 1 = full twinkle.
    pub twinkle: f32,
    pub burst: bool,
    /// px/s^2, positive = down.
    pub gravity: f32,
    /// Burst lifetime in seconds.
    pub life: f32,
    /// Node start time (bursts begin here).
    pub t0: f32,
}

impl Particles {
    pub fn draw(&self, pm: &mut Pixmap, t: f32, tf: Transform, op: f32, _ctx: &Ctx) {
        let (ax, ay, aw, ah) = self.area;
        let mut paint = Paint::default();
        paint.anti_alias = true;
        for i in 0..self.count {
            let r = |k: u32| hash01(self.seed.wrapping_mul(7919).wrapping_add(i as u32), k);
            let size = self.size.0 + (self.size.1 - self.size.0) * r(5);
            let color = self.colors[i % self.colors.len().max(1)];
            let (x, y, mut alpha, rot);
            if self.burst {
                let tau = t - self.t0 - r(9) * 0.08;
                if tau < 0.0 || tau > self.life {
                    continue;
                }
                let a = (self.angle + (r(1) - 0.5) * self.spread).to_radians();
                let sp = self.speed * (0.35 + 0.65 * r(2));
                // Air drag so bursts decelerate.
                let drag = 1.6;
                let d = (1.0 - (-drag * tau).exp()) / drag;
                x = ax + aw / 2.0 + a.cos() * sp * d;
                y = ay + ah / 2.0 + a.sin() * sp * d + 0.5 * self.gravity * tau * tau;
                alpha = (1.0 - (tau / self.life).powi(2)).max(0.0);
                rot = tau * (r(3) - 0.5) * 900.0;
            } else {
                let a = (self.angle + (r(1) - 0.5) * self.spread).to_radians();
                let sp = self.speed * (0.5 + r(3));
                let px = r(6) * aw + a.cos() * sp * t + (t * (0.4 + r(7)) + r(8) * 6.28).sin() * size * 1.5;
                let py = r(2) * ah + a.sin() * sp * t;
                x = ax + px.rem_euclid(aw.max(1.0));
                y = ay + py.rem_euclid(ah.max(1.0));
                let tw = 0.5 + 0.5 * (t * std::f32::consts::TAU * (0.2 + 0.5 * r(4)) + r(8) * 6.28).sin();
                alpha = 1.0 - self.twinkle * tw;
                rot = t * (r(3) - 0.5) * 180.0 + r(10) * 360.0;
            }
            alpha *= op * color.a;
            if alpha <= 0.01 {
                continue;
            }
            paint.set_color(color.with_alpha(alpha).sk());
            let ptf = tf.pre_translate(x, y).pre_rotate(rot);
            match self.kind {
                PKind::Dot => {
                    if let Some(p) = PathBuilder::from_circle(0.0, 0.0, size / 2.0) {
                        pm.fill_path(&p, &paint, FillRule::Winding, ptf, None);
                    }
                }
                PKind::Square => {
                    let r = Rect::from_xywh(-size / 2.0, -size / 2.0, size, size).unwrap();
                    pm.fill_rect(r, &paint, ptf, None);
                }
                PKind::Confetti => {
                    // Flip effect: scale y with a cosine.
                    let flip = (t * 6.0 + i as f32).cos().abs().max(0.15);
                    let r = Rect::from_xywh(-size / 2.0, -size / 4.0, size, size / 2.0).unwrap();
                    pm.fill_rect(r, &paint, ptf.pre_scale(1.0, flip), None);
                }
                PKind::Star | PKind::Sparkle => {
                    let (n, inner) = if self.kind == PKind::Star { (5, 0.45) } else { (4, 0.25) };
                    let pts = super::shape::star_pts(size / 2.0, n, inner);
                    let mut pb = PathBuilder::new();
                    pb.move_to(pts[0].0, pts[0].1);
                    for p in &pts[1..] {
                        pb.line_to(p.0, p.1);
                    }
                    pb.close();
                    if let Some(p) = pb.finish() {
                        pm.fill_path(&p, &paint, FillRule::Winding, ptf, None);
                    }
                }
                PKind::Bubble => {
                    if let Some(p) = PathBuilder::from_circle(0.0, 0.0, size / 2.0) {
                        let st = Stroke {
                            width: (size * 0.08).max(1.5),
                            ..Default::default()
                        };
                        pm.stroke_path(&p, &paint, &st, ptf, None);
                    }
                }
                PKind::Ember => {
                    if let Some(p) = PathBuilder::from_circle(0.0, 0.0, size * 1.2) {
                        let mut halo = paint.clone();
                        halo.set_color(color.with_alpha(alpha * 0.18).sk());
                        pm.fill_path(&p, &halo, FillRule::Winding, ptf, None);
                    }
                    if let Some(p) = PathBuilder::from_circle(0.0, 0.0, size * 0.35) {
                        pm.fill_path(&p, &paint, FillRule::Winding, ptf, None);
                    }
                }
                PKind::Streak => {
                    let a = self.angle.to_radians();
                    let mut pb = PathBuilder::new();
                    pb.move_to(x, y);
                    pb.line_to(x - a.cos() * size * 6.0, y - a.sin() * size * 6.0);
                    if let Some(p) = pb.finish() {
                        let st = Stroke {
                            width: (size * 0.3).max(1.0),
                            line_cap: tiny_skia::LineCap::Round,
                            ..Default::default()
                        };
                        pm.stroke_path(&p, &paint, &st, tf, None);
                    }
                }
            }
        }
    }
}
