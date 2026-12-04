//! Colour parsing. Accepts "#rgb", "#rrggbb", "#rrggbbaa", a few names, palette references
//! ("accent", "text", ...) and an alpha suffix: "accent@0.5", "#ffffff@0.2".

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use tiny_skia::Color;

pub const PALETTE_KEYS: &[&str] = &[
    "bg", "bg2", "surface", "text", "muted", "accent", "accent2", "accent3", "on_accent",
];

#[derive(Clone, Debug, Deserialize)]
pub struct Palette {
    pub bg: String,
    pub bg2: String,
    pub surface: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub accent2: String,
    pub accent3: String,
    /// Text colour used on top of an accent fill (buttons, badges).
    pub on_accent: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Rgba {
        Rgba { r, g, b, a }
    }
    pub const WHITE: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);
    pub const BLACK: Rgba = Rgba::new(0.0, 0.0, 0.0, 1.0);
    pub const TRANSPARENT: Rgba = Rgba::new(0.0, 0.0, 0.0, 0.0);

    pub fn sk(self) -> Color {
        Color::from_rgba(
            self.r.clamp(0.0, 1.0),
            self.g.clamp(0.0, 1.0),
            self.b.clamp(0.0, 1.0),
            self.a.clamp(0.0, 1.0),
        )
        .unwrap()
    }
    pub fn with_alpha(self, a: f32) -> Rgba {
        Rgba { a, ..self }
    }
    pub fn mul_alpha(self, k: f32) -> Rgba {
        Rgba {
            a: (self.a * k).clamp(0.0, 1.0),
            ..self
        }
    }
    pub fn lerp(self, o: Rgba, t: f32) -> Rgba {
        Rgba {
            r: self.r + (o.r - self.r) * t,
            g: self.g + (o.g - self.g) * t,
            b: self.b + (o.b - self.b) * t,
            a: self.a + (o.a - self.a) * t,
        }
    }
    /// WCAG relative luminance.
    pub fn luminance(self) -> f32 {
        fn ch(c: f32) -> f32 {
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * ch(self.r) + 0.7152 * ch(self.g) + 0.0722 * ch(self.b)
    }
    pub fn contrast(self, o: Rgba) -> f32 {
        let (a, b) = (self.luminance(), o.luminance());
        let (hi, lo) = if a > b { (a, b) } else { (b, a) };
        (hi + 0.05) / (lo + 0.05)
    }
    pub fn to_u8(self) -> [u8; 4] {
        [
            (self.r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (self.g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (self.b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (self.a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        ]
    }
}

pub fn parse_hex(s: &str) -> Result<Rgba> {
    let h = s.trim_start_matches('#');
    let v = |i: usize, n: usize| -> Result<f32> {
        let x = u8::from_str_radix(&h[i..i + n], 16)
            .with_context(|| format!("bad hex colour '{}'", s))?;
        Ok(if n == 1 {
            (x * 17) as f32 / 255.0
        } else {
            x as f32 / 255.0
        })
    };
    match h.len() {
        3 => Ok(Rgba::new(v(0, 1)?, v(1, 1)?, v(2, 1)?, 1.0)),
        6 => Ok(Rgba::new(v(0, 2)?, v(2, 2)?, v(4, 2)?, 1.0)),
        8 => Ok(Rgba::new(v(0, 2)?, v(2, 2)?, v(4, 2)?, v(6, 2)?)),
        _ => bail!("bad hex colour '{}' (use #rgb, #rrggbb or #rrggbbaa)", s),
    }
}

impl Palette {
    pub fn get(&self, key: &str) -> Option<&str> {
        Some(match key {
            "bg" => &self.bg,
            "bg2" => &self.bg2,
            "surface" => &self.surface,
            "text" => &self.text,
            "muted" => &self.muted,
            "accent" => &self.accent,
            "accent2" => &self.accent2,
            "accent3" => &self.accent3,
            "on_accent" => &self.on_accent,
            _ => return None,
        })
    }

    /// Resolve any colour string, including palette references and `@alpha` suffixes.
    pub fn color(&self, s: &str) -> Result<Rgba> {
        let s = s.trim();
        let (base, alpha) = match s.split_once('@') {
            Some((b, a)) => (
                b.trim(),
                Some(
                    a.trim()
                        .parse::<f32>()
                        .with_context(|| format!("bad alpha in colour '{}'", s))?,
                ),
            ),
            None => (s, None),
        };
        let mut c = if base.starts_with('#') {
            parse_hex(base)?
        } else if let Some(p) = self.get(base) {
            if p.contains('@') || !p.starts_with('#') {
                bail!("palette entry '{}' must be a plain hex colour", base);
            }
            parse_hex(p)?
        } else {
            match base.to_ascii_lowercase().as_str() {
                "white" => Rgba::WHITE,
                "black" => Rgba::BLACK,
                "transparent" | "none" => Rgba::TRANSPARENT,
                _ => bail!(
                    "unknown colour '{}'. Use #hex, white/black/transparent, or a palette key: {}",
                    s,
                    PALETTE_KEYS.join(", ")
                ),
            }
        };
        if let Some(a) = alpha {
            c.a *= a.clamp(0.0, 1.0);
        }
        Ok(c)
    }
}
