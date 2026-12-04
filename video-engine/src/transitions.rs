//! Scene transitions. A transition belongs to the incoming scene and plays during its first
//! `duration` seconds while the outgoing scene keeps animating past its own end.

use crate::color::Rgba;
use crate::effects::hash01;
use crate::timeline::Easing;
use anyhow::{bail, Result};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    pub fn parse(s: &str) -> Result<Dir> {
        Ok(match s {
            "left" => Dir::Left,
            "right" => Dir::Right,
            "up" => Dir::Up,
            "down" => Dir::Down,
            _ => bail!("unknown direction '{}' (left, right, up, down)", s),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Cut,
    Crossfade,
    /// Push: new scene slides in from `dir`, old one slides out.
    Slide(Dir),
    /// Hard-edged reveal moving towards `dir`, optionally with a coloured bar on the edge.
    Wipe(Dir),
    /// Old scene zooms past the camera while the new one settles in from slightly small.
    Zoom,
    /// Random slices of both scenes with RGB split.
    Glitch,
    /// Old scene flashes to a solid colour then the new one fades out of it.
    Flash,
}

pub const TRANSITION_NAMES: &[&str] = &["cut", "crossfade", "slide", "wipe", "zoom", "glitch", "flash"];

#[derive(Clone, Debug)]
pub struct Transition {
    pub kind: Kind,
    pub duration: f32,
    pub easing: Easing,
    pub color: Rgba,
}

impl Transition {
    pub fn cut() -> Transition {
        Transition {
            kind: Kind::Cut,
            duration: 0.0,
            easing: Easing::Linear,
            color: Rgba::WHITE,
        }
    }
    pub fn parse_kind(name: &str, dir: &str) -> Result<Kind> {
        Ok(match name {
            "cut" | "none" => Kind::Cut,
            "crossfade" | "fade" | "dissolve" => Kind::Crossfade,
            "slide" | "push" => Kind::Slide(Dir::parse(dir)?),
            "wipe" => Kind::Wipe(Dir::parse(dir)?),
            "zoom" => Kind::Zoom,
            "glitch" => Kind::Glitch,
            "flash" => Kind::Flash,
            _ => bail!(
                "unknown transition '{}'. Valid: {}",
                name,
                TRANSITION_NAMES.join(", ")
            ),
        })
    }
}

fn lerp_px(a: &[u8], b: &[u8], out: &mut [u8], p: f32) {
    let k = (p.clamp(0.0, 1.0) * 256.0) as u32;
    let ik = 256 - k;
    for ((x, y), o) in a.iter().zip(b.iter()).zip(out.iter_mut()) {
        *o = ((*x as u32 * ik + *y as u32 * k) >> 8) as u8;
    }
}

/// Copy a `w`-wide window of rows from `src` (starting at column sx) to `dst` (column dx).
fn copy_cols(src: &[u8], dst: &mut [u8], width: usize, h: usize, sx: usize, dx: usize, n: usize) {
    if n == 0 {
        return;
    }
    for y in 0..h {
        let s = (y * width + sx) * 4;
        let d = (y * width + dx) * 4;
        dst[d..d + n * 4].copy_from_slice(&src[s..s + n * 4]);
    }
}

fn copy_rows(src: &[u8], dst: &mut [u8], width: usize, sy: usize, dy: usize, n: usize) {
    if n == 0 {
        return;
    }
    let s = sy * width * 4;
    let d = dy * width * 4;
    dst[d..d + n * width * 4].copy_from_slice(&src[s..s + n * width * 4]);
}

pub fn composite(tr: &Transition, p: f32, prev: &Pixmap, next: &Pixmap, out: &mut Pixmap, frame: u32) {
    let w = out.width() as usize;
    let h = out.height() as usize;
    let p = p.clamp(0.0, 1.0);
    match tr.kind {
        Kind::Cut => out.data_mut().copy_from_slice(next.data()),
        Kind::Crossfade => lerp_px(prev.data(), next.data(), out.data_mut(), p),
        Kind::Slide(dir) => {
            let (a, b) = (prev.data(), next.data());
            let o = out.data_mut();
            match dir {
                Dir::Left | Dir::Right => {
                    let off = ((w as f32) * p).round() as usize;
                    let off = off.min(w);
                    if dir == Dir::Left {
                        // next enters from the right, moving left
                        copy_cols(a, o, w, h, off, 0, w - off);
                        copy_cols(b, o, w, h, 0, w - off, off);
                    } else {
                        copy_cols(a, o, w, h, 0, off, w - off);
                        copy_cols(b, o, w, h, w - off, 0, off);
                    }
                }
                Dir::Up | Dir::Down => {
                    let off = (((h as f32) * p).round() as usize).min(h);
                    if dir == Dir::Up {
                        copy_rows(a, o, w, off, 0, h - off);
                        copy_rows(b, o, w, 0, h - off, off);
                    } else {
                        copy_rows(a, o, w, 0, off, h - off);
                        copy_rows(b, o, w, h - off, 0, off);
                    }
                }
            }
        }
        Kind::Wipe(dir) => {
            let (a, b) = (prev.data(), next.data());
            let o = out.data_mut();
            o.copy_from_slice(a);
            let bar_c = tr.color.to_u8();
            let show_bar = tr.color.a > 0.0;
            match dir {
                Dir::Left | Dir::Right => {
                    let edge = ((w as f32) * p).round() as usize;
                    let bar = if show_bar { (w / 40).max(4) } else { 0 };
                    for y in 0..h {
                        let row = y * w * 4;
                        let (x0, x1) = if dir == Dir::Right {
                            (0, edge)
                        } else {
                            (w - edge, w)
                        };
                        o[row + x0 * 4..row + x1 * 4].copy_from_slice(&b[row + x0 * 4..row + x1 * 4]);
                        if bar > 0 && edge > 0 && edge < w {
                            let (b0, b1) = if dir == Dir::Right {
                                (edge.saturating_sub(bar), edge)
                            } else {
                                (w - edge, (w - edge + bar).min(w))
                            };
                            for x in b0..b1 {
                                o[row + x * 4..row + x * 4 + 4].copy_from_slice(&bar_c);
                            }
                        }
                    }
                }
                Dir::Up | Dir::Down => {
                    let edge = (((h as f32) * p).round() as usize).min(h);
                    let bar = if show_bar { (h / 60).max(4) } else { 0 };
                    let (y0, y1) = if dir == Dir::Down { (0, edge) } else { (h - edge, h) };
                    copy_rows(b, o, w, y0, y0, y1 - y0);
                    if bar > 0 && edge > 0 && edge < h {
                        let (b0, b1) = if dir == Dir::Down {
                            (edge.saturating_sub(bar), edge)
                        } else {
                            (h - edge, (h - edge + bar).min(h))
                        };
                        for y in b0..b1 {
                            for x in 0..w {
                                let i = (y * w + x) * 4;
                                o[i..i + 4].copy_from_slice(&bar_c);
                            }
                        }
                    }
                }
            }
        }
        Kind::Zoom => {
            // Old scene scales up and fades; new scene grows from 85% to 100% over it.
            let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
            let s_old = 1.0 + 0.35 * p;
            let tf_old = Transform::from_translate(cx, cy)
                .pre_scale(s_old, s_old)
                .pre_translate(-cx, -cy);
            out.fill(tiny_skia::Color::BLACK);
            out.draw_pixmap(
                0,
                0,
                prev.as_ref(),
                &PixmapPaint {
                    opacity: 1.0,
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                },
                tf_old,
                None,
            );
            let s_new = 0.85 + 0.15 * p;
            let tf_new = Transform::from_translate(cx, cy)
                .pre_scale(s_new, s_new)
                .pre_translate(-cx, -cy);
            out.draw_pixmap(
                0,
                0,
                next.as_ref(),
                &PixmapPaint {
                    opacity: (p * 1.6).min(1.0),
                    quality: FilterQuality::Bilinear,
                    ..Default::default()
                },
                tf_new,
                None,
            );
        }
        Kind::Glitch => {
            let (a, b) = (prev.data(), next.data());
            let o = out.data_mut();
            let slice_h = (h / 48).max(8);
            let step = (p * 6.0) as u32;
            for (si, y0) in (0..h).step_by(slice_h).enumerate() {
                let r = hash01(si as u32, step.wrapping_add(frame / 2));
                let use_next = r < p;
                let src = if use_next { b } else { a };
                let shift = if p > 0.1 && p < 0.9 {
                    ((hash01(si as u32 + 999, frame) - 0.5) * w as f32 * 0.12) as isize
                } else {
                    0
                };
                for y in y0..(y0 + slice_h).min(h) {
                    let row = y * w * 4;
                    for x in 0..w {
                        let sx = (x as isize - shift).clamp(0, w as isize - 1) as usize;
                        let i = row + x * 4;
                        let s = row + sx * 4;
                        o[i..i + 4].copy_from_slice(&src[s..s + 4]);
                    }
                }
            }
            // RGB split peaks mid-transition.
            let off = ((1.0 - (2.0 * p - 1.0).abs()) * w as f32 * 0.012) as usize;
            if off > 0 {
                for y in 0..h {
                    let row = &mut o[y * w * 4..(y + 1) * w * 4];
                    for x in 0..w - off {
                        row[x * 4] = row[(x + off) * 4];
                    }
                    for x in (off..w).rev() {
                        row[x * 4 + 2] = row[(x - off) * 4 + 2];
                    }
                }
            }
        }
        Kind::Flash => {
            let c = tr.color.to_u8();
            let flash = vec![c[0], c[1], c[2], 255];
            let o = out.data_mut();
            if p < 0.35 {
                let k = p / 0.35;
                let kk = (k * 256.0) as u32;
                for (px, src) in o.chunks_exact_mut(4).zip(prev.data().chunks_exact(4)) {
                    for ch in 0..4 {
                        px[ch] = ((src[ch] as u32 * (256 - kk) + flash[ch] as u32 * kk) >> 8) as u8;
                    }
                }
            } else {
                let k = ((p - 0.35) / 0.65) * 256.0;
                let kk = k as u32;
                for (px, src) in o.chunks_exact_mut(4).zip(next.data().chunks_exact(4)) {
                    for ch in 0..4 {
                        px[ch] = ((flash[ch] as u32 * (256 - kk) + src[ch] as u32 * kk) >> 8) as u8;
                    }
                }
            }
        }
    }
}
