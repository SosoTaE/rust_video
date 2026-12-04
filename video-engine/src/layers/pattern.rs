//! Repeating texture tiles (grid, dots, stripes, checker, scanlines, noise, paper) and the
//! animated perspective grid (synthwave floor).

use crate::color::Rgba;
use crate::effects::{self, hash01};
use crate::render::Ctx;
use anyhow::{bail, Result};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

pub const PATTERN_NAMES: &[&str] = &[
    "grid", "dots", "stripes", "checker", "scanlines", "noise", "paper", "perspective_grid",
];

fn put(pm: &mut Pixmap, x: i32, y: i32, c: Rgba) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let (x, y) = (x.rem_euclid(w), y.rem_euclid(h));
    let i = ((y * w + x) * 4) as usize;
    let d = pm.data_mut();
    let a = c.a;
    d[i] = (c.r * a * 255.0) as u8;
    d[i + 1] = (c.g * a * 255.0) as u8;
    d[i + 2] = (c.b * a * 255.0) as u8;
    d[i + 3] = (a * 255.0) as u8;
}

/// Make a seamless tile. `spacing`/`thickness` in px.
pub fn tile(kind: &str, color: Rgba, spacing: f32, thickness: f32, seed: u32) -> Result<Pixmap> {
    let sp = spacing.max(2.0).round() as u32;
    let th = thickness.max(1.0);
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.set_color(color.sk());
    let pm = match kind {
        "grid" => {
            let mut pm = Pixmap::new(sp, sp).unwrap();
            pm.fill_rect(Rect::from_xywh(0.0, 0.0, sp as f32, th).unwrap(), &paint, Transform::identity(), None);
            pm.fill_rect(Rect::from_xywh(0.0, th, th, sp as f32 - th).unwrap(), &paint, Transform::identity(), None);
            pm
        }
        "dots" => {
            let mut pm = Pixmap::new(sp, sp).unwrap();
            if let Some(p) = PathBuilder::from_circle(sp as f32 / 2.0, sp as f32 / 2.0, th) {
                pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
            }
            pm
        }
        "stripes" => {
            // 45-degree stripes; tile must be square with period sp.
            let mut pm = Pixmap::new(sp, sp).unwrap();
            let s = sp as f32;
            for k in -1..=1 {
                let o = k as f32 * s;
                let mut pb = PathBuilder::new();
                pb.move_to(o, s);
                pb.line_to(o + s, 0.0);
                if let Some(p) = pb.finish() {
                    let st = Stroke {
                        width: th,
                        ..Default::default()
                    };
                    pm.stroke_path(&p, &paint, &st, Transform::identity(), None);
                }
            }
            pm
        }
        "checker" => {
            let mut pm = Pixmap::new(sp * 2, sp * 2).unwrap();
            pm.fill_rect(Rect::from_xywh(0.0, 0.0, sp as f32, sp as f32).unwrap(), &paint, Transform::identity(), None);
            pm.fill_rect(
                Rect::from_xywh(sp as f32, sp as f32, sp as f32, sp as f32).unwrap(),
                &paint,
                Transform::identity(),
                None,
            );
            pm
        }
        "scanlines" => {
            let mut pm = Pixmap::new(4, sp).unwrap();
            pm.fill_rect(Rect::from_xywh(0.0, 0.0, 4.0, th).unwrap(), &paint, Transform::identity(), None);
            pm
        }
        "noise" => {
            let n = 256;
            let mut pm = Pixmap::new(n, n).unwrap();
            for y in 0..n as i32 {
                for x in 0..n as i32 {
                    let v = hash01(seed.wrapping_add(x as u32 * 7919), y as u32);
                    put(&mut pm, x, y, color.mul_alpha(v));
                }
            }
            pm
        }
        "paper" => {
            // Soft mottling + fibres, tinted with `color` (usually a darker paper tone).
            let n = 512;
            let mut pm = Pixmap::new(n, n).unwrap();
            let mut low = Pixmap::new(n / 8, n / 8).unwrap();
            for y in 0..(n / 8) as i32 {
                for x in 0..(n / 8) as i32 {
                    let v = hash01(seed ^ 0xABCD, (y * 64 + x) as u32);
                    put(&mut low, x, y, color.mul_alpha(v * 0.6));
                }
            }
            effects::blur(&mut low, 2.0);
            let paint2 = tiny_skia::PixmapPaint {
                quality: tiny_skia::FilterQuality::Bilinear,
                ..Default::default()
            };
            pm.draw_pixmap(0, 0, low.as_ref(), &paint2, Transform::from_scale(8.0, 8.0), None);
            // Fine grain.
            for y in 0..n as i32 {
                for x in 0..n as i32 {
                    let v = hash01(seed.wrapping_add(17), (y as u32) * n + x as u32);
                    if v > 0.82 {
                        let i = ((y as u32 * n + x as u32) * 4) as usize;
                        let d = pm.data_mut();
                        let a = (color.a * (v - 0.82) * 1.3 * 255.0) as u32;
                        let na = (d[i + 3] as u32 + a).min(255);
                        d[i] = ((color.r * na as f32) as u32).min(na) as u8;
                        d[i + 1] = ((color.g * na as f32) as u32).min(na) as u8;
                        d[i + 2] = ((color.b * na as f32) as u32).min(na) as u8;
                        d[i + 3] = na as u8;
                    }
                }
            }
            // Fibres.
            let mut fp = Paint::default();
            fp.anti_alias = true;
            fp.set_color(color.mul_alpha(0.35).sk());
            for k in 0..140u32 {
                let x = hash01(seed, k * 4) * n as f32;
                let y = hash01(seed, k * 4 + 1) * n as f32;
                let a = hash01(seed, k * 4 + 2) * 6.28;
                let l = 6.0 + hash01(seed, k * 4 + 3) * 22.0;
                let mut pb = PathBuilder::new();
                pb.move_to(x, y);
                pb.quad_to(x + a.cos() * l * 0.5 + 3.0, y + a.sin() * l * 0.5, x + a.cos() * l, y + a.sin() * l);
                if let Some(p) = pb.finish() {
                    pm.stroke_path(&p, &fp, &Stroke { width: 0.8, ..Default::default() }, Transform::identity(), None);
                }
            }
            pm
        }
        _ => bail!("unknown pattern '{}'. Valid: {}", kind, PATTERN_NAMES.join(", ")),
    };
    Ok(pm)
}

/// Synthwave floor: lines converge to a vanishing point on the horizon and horizontal lines
/// scroll toward the viewer. The converging verticals never move, so they are baked once into
/// `verticals`; only the horizontal lines are drawn per frame (as cheap axis-aligned rects).
#[derive(Clone, Debug)]
pub struct PerspGrid {
    pub color: Rgba,
    /// Horizon y as a fraction of canvas height.
    pub horizon: f32,
    /// Vertical line spacing at the bottom edge, px.
    pub spacing: f32,
    /// Rows per second scrolled.
    pub speed: f32,
    pub thickness: f32,
    pub glow: bool,
    pub verticals: Option<std::sync::Arc<Pixmap>>,
}

impl PerspGrid {
    fn passes(&self) -> Vec<(f32, f32)> {
        if self.glow {
            vec![(self.thickness * 5.0, 0.12), (self.thickness * 2.2, 0.3), (self.thickness, 1.0)]
        } else {
            vec![(self.thickness, 1.0)]
        }
    }

    /// Bake the static vertical lines for a w x h canvas.
    pub fn prepare(&mut self, w: u32, h: u32) {
        let hy = self.horizon * h as f32;
        let ph = (h as f32 - hy).ceil().max(1.0) as u32;
        let mut pm = Pixmap::new(w, ph).unwrap();
        let cx = w as f32 / 2.0;
        let n = ((w as f32 / self.spacing) as i32) * 2 + 4;
        let mut paint = Paint::default();
        paint.anti_alias = true;
        for (wd, a) in self.passes() {
            paint.shader = tiny_skia::LinearGradient::new(
                tiny_skia::Point::from_xy(0.0, 0.0),
                tiny_skia::Point::from_xy(0.0, ph as f32),
                vec![
                    tiny_skia::GradientStop::new(0.0, self.color.mul_alpha(0.0).sk()),
                    tiny_skia::GradientStop::new(1.0, self.color.mul_alpha(a).sk()),
                ],
                tiny_skia::SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap();
            for i in -n..=n {
                let xb = cx + i as f32 * self.spacing * 1.6;
                let xt = cx + i as f32 * self.spacing * 0.12;
                let mut pb = PathBuilder::new();
                pb.move_to(xt, 0.0);
                pb.line_to(xb, ph as f32);
                if let Some(p) = pb.finish() {
                    pm.stroke_path(&p, &paint, &Stroke { width: wd, ..Default::default() }, Transform::identity(), None);
                }
            }
        }
        self.verticals = Some(std::sync::Arc::new(pm));
    }

    pub fn draw(&self, pm: &mut Pixmap, t: f32, op: f32, ctx: &Ctx) {
        let w = ctx.w as f32;
        let h = ctx.h as f32;
        let hy = self.horizon * h;
        let depth = h - hy;
        if let Some(v) = &self.verticals {
            crate::render::blit(pm, v, 0, hy.round() as i32, op);
        }
        let phase = (t * self.speed).fract();
        let mut paint = Paint::default();
        for (wd, a) in self.passes() {
            for k in 0..28 {
                let z = 1.0 + (k as f32 - phase) * 0.55;
                if z <= 0.2 {
                    continue;
                }
                let y = hy + depth / z;
                if y > h + wd {
                    continue;
                }
                let fade = ((y - hy) / depth).clamp(0.0, 1.0).powf(0.7);
                paint.set_color(self.color.mul_alpha(a * op * fade).sk());
                if let Some(r) = Rect::from_xywh(0.0, y - wd / 2.0, w, wd.max(1.0)) {
                    pm.fill_rect(r, &paint, Transform::identity(), None);
                }
            }
        }
    }
}
