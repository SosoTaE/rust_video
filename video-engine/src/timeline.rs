//! Time -> property values: easing functions, keyframe tracks and per-node animation state.
//!
//! Convention: the `easing` stored on a keyframe shapes the segment that *arrives* at that keyframe.
//! Before the first key the first value holds; after the last key the last value holds.

use anyhow::{bail, Result};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    EaseOutQuad,
    EaseInOutSine,
    EaseOutExpo,
    EaseInOutExpo,
    BackOut,
    Spring,
    Bounce,
    Elastic,
    /// Jump to the new value at the start of the segment (hard cut).
    Hold,
}

pub const EASING_NAMES: &[&str] = &[
    "linear",
    "ease_in",
    "ease_out",
    "ease_in_out",
    "ease_out_quad",
    "ease_in_out_sine",
    "ease_out_expo",
    "ease_in_out_expo",
    "back_out",
    "spring",
    "bounce",
    "elastic",
    "hold",
];

impl Easing {
    pub fn parse(s: &str) -> Result<Easing> {
        let n = s.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        Ok(match n.as_str() {
            "linear" => Easing::Linear,
            "ease_in" | "ease_in_cubic" | "easein" => Easing::EaseIn,
            "ease_out" | "ease_out_cubic" | "easeout" => Easing::EaseOut,
            "ease_in_out" | "ease_in_out_cubic" | "easeinout" | "ease" => Easing::EaseInOut,
            "ease_out_quad" => Easing::EaseOutQuad,
            "ease_in_out_sine" | "sine" => Easing::EaseInOutSine,
            "ease_out_expo" | "expo" => Easing::EaseOutExpo,
            "ease_in_out_expo" => Easing::EaseInOutExpo,
            "back_out" | "back" | "overshoot" => Easing::BackOut,
            "spring" => Easing::Spring,
            "bounce" | "bounce_out" => Easing::Bounce,
            "elastic" | "elastic_out" => Easing::Elastic,
            "hold" | "step" | "cut" | "none" => Easing::Hold,
            _ => bail!(
                "unknown easing '{}'. Valid: {}",
                s,
                EASING_NAMES.join(", ")
            ),
        })
    }

    /// Map linear progress `t` in [0,1] to eased progress (may overshoot for spring/back/elastic).
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::EaseIn => t * t * t,
            Easing::EaseOut => 1.0 - (1.0 - t).powi(3),
            Easing::EaseInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            Easing::EaseOutQuad => 1.0 - (1.0 - t) * (1.0 - t),
            Easing::EaseInOutSine => -((std::f32::consts::PI * t).cos() - 1.0) / 2.0,
            Easing::EaseOutExpo => {
                if t >= 1.0 {
                    1.0
                } else {
                    1.0 - 2f32.powf(-10.0 * t)
                }
            }
            Easing::EaseInOutExpo => {
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else if t < 0.5 {
                    2f32.powf(20.0 * t - 10.0) / 2.0
                } else {
                    (2.0 - 2f32.powf(-20.0 * t + 10.0)) / 2.0
                }
            }
            Easing::BackOut => {
                let c1 = 1.70158;
                let c3 = c1 + 1.0;
                1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
            }
            Easing::Spring => {
                // Under-damped spring, normalised so that f(1) == 1 exactly.
                if t >= 1.0 {
                    return 1.0;
                }
                let zeta = 0.38f32;
                let w = 13.0f32;
                let wd = w * (1.0 - zeta * zeta).sqrt();
                let raw = |x: f32| {
                    1.0 - (-zeta * w * x).exp()
                        * ((wd * x).cos() + (zeta * w / wd) * (wd * x).sin())
                };
                let end = raw(1.0);
                raw(t) / end
            }
            Easing::Bounce => bounce_out(t),
            Easing::Elastic => {
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else {
                    let c4 = (2.0 * std::f32::consts::PI) / 3.0;
                    2f32.powf(-10.0 * t) * ((t * 10.0 - 0.75) * c4).sin() + 1.0
                }
            }
            Easing::Hold => {
                if t > 0.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

fn bounce_out(t: f32) -> f32 {
    let n1 = 7.5625;
    let d1 = 2.75;
    if t < 1.0 / d1 {
        n1 * t * t
    } else if t < 2.0 / d1 {
        let t = t - 1.5 / d1;
        n1 * t * t + 0.75
    } else if t < 2.5 / d1 {
        let t = t - 2.25 / d1;
        n1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / d1;
        n1 * t * t + 0.984375
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub t: f32,
    pub v: f32,
    pub ease: Easing,
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    pub keys: Vec<Key>,
}

impl Track {
    pub fn new(mut keys: Vec<Key>) -> Track {
        keys.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        Track { keys }
    }
    pub fn eval(&self, t: f32) -> f32 {
        let k = &self.keys;
        if k.is_empty() {
            return 0.0;
        }
        if t <= k[0].t {
            return k[0].v;
        }
        for i in 1..k.len() {
            if t < k[i].t {
                let a = k[i - 1];
                let b = k[i];
                let span = (b.t - a.t).max(1e-6);
                let p = b.ease.apply((t - a.t) / span);
                return a.v + (b.v - a.v) * p;
            }
        }
        k[k.len() - 1].v
    }
}

/// Animatable properties. X/Y/Progress override the base value; Dx/Dy/Rotation add to it;
/// Scale/ScaleX/ScaleY/Opacity multiply it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Prop {
    X,
    Y,
    Dx,
    Dy,
    Scale,
    ScaleX,
    ScaleY,
    Rotation,
    Opacity,
    Progress,
    /// 0 = the path's own shape, 1 = its `morph_to` shape (path layers).
    Morph,
    /// Gaussian blur radius in units (layers with `blur`, `shadow` or `glow`, or any group).
    Blur,
}

pub const PROP_NAMES: &[&str] = &[
    "x", "y", "dx", "dy", "scale", "scale_x", "scale_y", "rotation", "opacity", "progress", "morph", "blur",
];

impl Prop {
    pub fn parse(s: &str) -> Result<Prop> {
        Ok(match s {
            "x" => Prop::X,
            "y" => Prop::Y,
            "dx" => Prop::Dx,
            "dy" => Prop::Dy,
            "scale" => Prop::Scale,
            "scale_x" => Prop::ScaleX,
            "scale_y" => Prop::ScaleY,
            "rotation" | "rotate" => Prop::Rotation,
            "opacity" | "alpha" => Prop::Opacity,
            "progress" => Prop::Progress,
            "morph" => Prop::Morph,
            "blur" => Prop::Blur,
            _ => bail!(
                "unknown animatable property '{}'. Valid: {}",
                s,
                PROP_NAMES.join(", ")
            ),
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PropState {
    pub x: f32,
    pub y: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotation: f32,
    pub opacity: f32,
    pub progress: f32,
    pub morph: f32,
    /// Blur radius in units (0 = sharp).
    pub blur: f32,
}

impl Default for PropState {
    fn default() -> Self {
        PropState {
            x: 0.0,
            y: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation: 0.0,
            opacity: 1.0,
            progress: 1.0,
            morph: 0.0,
            blur: 0.0,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Anim {
    pub tracks: Vec<(Prop, Track)>,
    /// Continuous motion applied on top (in seconds-local time).
    pub ambient: Option<Ambient>,
    /// Movement along a curve (sets x/y, optionally adds the path direction to rotation).
    pub path: Option<std::sync::Arc<MotionPath>>,
}

#[derive(Debug)]
pub struct MotionPath {
    /// Sampled curve in px, relative to the layer's base position.
    pub curve: crate::layers::svgpath::Sampled,
    pub t0: f32,
    pub t1: f32,
    pub ease: Easing,
    /// Rotate the layer to follow the path direction (degrees added to rotation).
    pub orient: bool,
    /// Rotation offset when orienting (e.g. 90 if the artwork points up).
    pub orient_offset: f32,
}

#[derive(Clone, Copy, Debug)]
pub enum Ambient {
    /// Vertical float: amplitude px, period s, phase
    Float { amp: f32, period: f32, phase: f32 },
    /// Gentle scale pulse
    Pulse { amount: f32, period: f32, phase: f32 },
    /// Small rotation wobble
    Wobble { deg: f32, period: f32, phase: f32 },
    /// Continuous rotation degrees/sec
    Spin { dps: f32 },
}

impl Anim {
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty() && self.ambient.is_none() && self.path.is_none()
    }

    /// Add keys to the track of `prop`, merging with existing keys.
    pub fn add_keys(&mut self, prop: Prop, keys: &[Key]) {
        if let Some((_, tr)) = self.tracks.iter_mut().find(|(p, _)| *p == prop) {
            tr.keys.extend_from_slice(keys);
            tr.keys
                .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        } else {
            self.tracks.push((prop, Track::new(keys.to_vec())));
        }
    }

    /// Replace the whole track of `prop`.
    pub fn set_track(&mut self, prop: Prop, keys: Vec<Key>) {
        self.tracks.retain(|(p, _)| *p != prop);
        self.tracks.push((prop, Track::new(keys)));
    }

    pub fn eval(&self, t: f32, base: PropState) -> PropState {
        let mut s = base;
        if let Some(mp) = &self.path {
            let span = (mp.t1 - mp.t0).max(1e-6);
            let p = mp.ease.apply((t - mp.t0) / span);
            // The curve is stored relative to the layer's own position.
            let ((x, y), ang) = mp.curve.at(p);
            s.x += x;
            s.y += y;
            if mp.orient {
                s.rotation += ang + mp.orient_offset;
            }
        }
        for (p, tr) in &self.tracks {
            let v = tr.eval(t);
            match p {
                Prop::X => s.x = v,
                Prop::Y => s.y = v,
                Prop::Dx => s.x += v,
                Prop::Dy => s.y += v,
                Prop::Scale => {
                    s.scale_x *= v;
                    s.scale_y *= v
                }
                Prop::ScaleX => s.scale_x *= v,
                Prop::ScaleY => s.scale_y *= v,
                Prop::Rotation => s.rotation += v,
                Prop::Opacity => s.opacity *= v,
                Prop::Progress => s.progress = v,
                Prop::Morph => s.morph = v,
                Prop::Blur => s.blur = v.max(0.0),
            }
        }
        if let Some(a) = self.ambient {
            let tau = std::f32::consts::TAU;
            match a {
                Ambient::Float { amp, period, phase } => {
                    s.y += amp * ((t / period + phase) * tau).sin()
                }
                Ambient::Pulse {
                    amount,
                    period,
                    phase,
                } => {
                    let k = 1.0 + amount * (0.5 - 0.5 * ((t / period + phase) * tau).cos());
                    s.scale_x *= k;
                    s.scale_y *= k;
                }
                Ambient::Wobble { deg, period, phase } => {
                    s.rotation += deg * ((t / period + phase) * tau).sin()
                }
                Ambient::Spin { dps } => s.rotation += dps * t,
            }
        }
        s
    }
}

pub fn key(t: f32, v: f32, ease: Easing) -> Key {
    Key { t, v, ease }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn easings_hit_endpoints() {
        for n in EASING_NAMES {
            let e = Easing::parse(n).unwrap();
            assert!((e.apply(1.0) - 1.0).abs() < 1e-3, "{n}");
            if e != Easing::Hold {
                assert!(e.apply(0.0).abs() < 1e-3, "{n}");
            }
        }
    }
    #[test]
    fn track_interpolates() {
        let tr = Track::new(vec![key(0.0, 0.0, Easing::Linear), key(1.0, 10.0, Easing::Linear)]);
        assert_eq!(tr.eval(0.5), 5.0);
        assert_eq!(tr.eval(-1.0), 0.0);
        assert_eq!(tr.eval(2.0), 10.0);
    }
}
