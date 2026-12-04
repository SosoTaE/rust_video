//! Pixel effects on premultiplied RGBA buffers: box blur (used for glows, shadows and glass),
//! and the frame-level post effects (scanlines, chromatic offset, jitter, grain, tracking band).

use serde::Deserialize;
use tiny_skia::Pixmap;

/// Three-pass box blur approximating a gaussian of the given radius (in px). In place.
pub fn blur(pix: &mut Pixmap, radius: f32) {
    if radius < 0.5 {
        return;
    }
    let w = pix.width() as usize;
    let h = pix.height() as usize;
    // Box sizes for 3 passes approximating a gaussian (sigma = radius / 2).
    let sigma = radius / 2.0;
    let n = 3.0f32;
    let wl = ((12.0 * sigma * sigma / n + 1.0).sqrt()).floor() as i32;
    let wl = if wl % 2 == 0 { wl - 1 } else { wl }.max(1);
    let wu = wl + 2;
    let m = ((12.0 * sigma * sigma - n * (wl * wl) as f32 - 4.0 * n * wl as f32 - 3.0 * n)
        / (-4.0 * wl as f32 - 4.0))
        .round() as i32;
    let data = pix.data_mut();
    let mut tmp = vec![0u8; data.len()];
    for i in 0..3 {
        let size = if i < m { wl } else { wu };
        let r = ((size - 1) / 2) as usize;
        if r == 0 {
            continue;
        }
        box_h(data, &mut tmp, w, h, r);
        box_v(&tmp, data, w, h, r);
    }
}

fn box_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    for y in 0..h {
        let row = y * w * 4;
        for c in 0..4 {
            let mut acc: u32 = 0;
            // Window with edge clamping.
            for k in 0..=2 * r {
                let x = (k as isize - r as isize).clamp(0, w as isize - 1) as usize;
                acc += src[row + x * 4 + c] as u32;
            }
            for x in 0..w {
                dst[row + x * 4 + c] = ((acc + div / 2) / div) as u8;
                let out_x = (x as isize - r as isize).clamp(0, w as isize - 1) as usize;
                let in_x = (x + r + 1).min(w - 1);
                acc = acc + src[row + in_x * 4 + c] as u32 - src[row + out_x * 4 + c] as u32;
            }
        }
    }
}

fn box_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    let mut acc = vec![0u32; w * 4];
    for k in 0..=2 * r {
        let y = (k as isize - r as isize).clamp(0, h as isize - 1) as usize;
        let row = y * w * 4;
        for i in 0..w * 4 {
            acc[i] += src[row + i] as u32;
        }
    }
    for y in 0..h {
        let row = y * w * 4;
        for i in 0..w * 4 {
            dst[row + i] = ((acc[i] + div / 2) / div) as u8;
        }
        let out_y = (y as isize - r as isize).clamp(0, h as isize - 1) as usize;
        let in_y = (y + r + 1).min(h - 1);
        let (ro, ri) = (out_y * w * 4, in_y * w * 4);
        for i in 0..w * 4 {
            acc[i] = acc[i] + src[ri + i] as u32 - src[ro + i] as u32;
        }
    }
}

/// Frame-level post effects, declared in a style's `post` list.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PostFx {
    /// Darken every `spacing`-th row.
    Scanlines {
        #[serde(default = "d_spacing")]
        spacing: u32,
        #[serde(default = "d_strength")]
        strength: f32,
    },
    /// Shift red left and blue right by `px` (scaled to canvas).
    Chromatic {
        #[serde(default = "d_px")]
        px: f32,
    },
    /// VHS-style horizontal tearing on a few frames.
    Jitter {
        #[serde(default = "d_amount")]
        amount: f32,
    },
    /// Monochrome film/video noise.
    /// Film/tape grain. Fresh per-pixel noise every frame is incompressible (x264 spent ~90 Mbps
    /// on it), so grain is drawn in `size`-unit cells and re-rolled only `fps` times per second.
    Grain {
        #[serde(default = "d_grain")]
        amount: f32,
        #[serde(default = "d_grain_size")]
        size: f32,
        #[serde(default = "d_grain_fps")]
        fps: f32,
    },
    /// A bright noisy band rolling down the frame.
    TrackingBand {
        #[serde(default = "d_period")]
        period: f32,
    },
}

fn d_grain_size() -> f32 {
    2.0
}
fn d_grain_fps() -> f32 {
    10.0
}
fn d_spacing() -> u32 {
    3
}
fn d_strength() -> f32 {
    0.25
}
fn d_px() -> f32 {
    3.0
}
fn d_amount() -> f32 {
    1.0
}
fn d_grain() -> f32 {
    0.05
}
fn d_period() -> f32 {
    5.0
}

#[inline]
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^= x >> 16;
    x
}

pub fn hash01(a: u32, b: u32) -> f32 {
    (hash(a.wrapping_mul(0x9E3779B1) ^ hash(b)) & 0xFFFFFF) as f32 / 16777216.0
}

pub fn apply_post(fx: &[PostFx], data: &mut [u8], w: usize, h: usize, frame: u32, t: f32, unit: f32) {
    for f in fx {
        match *f {
            PostFx::Scanlines { spacing, strength } => {
                let k = ((1.0 - strength).clamp(0.0, 1.0) * 256.0) as u32;
                let sp = ((spacing as f32 * unit).round() as usize).max(2);
                for y in (0..h).step_by(sp) {
                    let row = &mut data[y * w * 4..(y + 1) * w * 4];
                    for px in row.chunks_exact_mut(4) {
                        px[0] = ((px[0] as u32 * k) >> 8) as u8;
                        px[1] = ((px[1] as u32 * k) >> 8) as u8;
                        px[2] = ((px[2] as u32 * k) >> 8) as u8;
                    }
                }
            }
            PostFx::Chromatic { px } => {
                let off = (px * unit).round() as usize;
                if off == 0 || off >= w {
                    continue;
                }
                for y in 0..h {
                    let row = &mut data[y * w * 4..(y + 1) * w * 4];
                    // red shifts left: r[x] = r[x+off]
                    for x in 0..w - off {
                        row[x * 4] = row[(x + off) * 4];
                    }
                    // blue shifts right: b[x] = b[x-off]
                    for x in (off..w).rev() {
                        row[x * 4 + 2] = row[(x - off) * 4 + 2];
                    }
                }
            }
            PostFx::Jitter { amount } => {
                // On roughly 1 frame in 6, displace 1-3 horizontal bands.
                if hash01(frame, 11) > 0.17 * amount {
                    continue;
                }
                let bands = 1 + (hash01(frame, 12) * 3.0) as u32;
                let mut tmp = vec![0u8; w * 4];
                for b in 0..bands {
                    let y0 = (hash01(frame, 20 + b) * h as f32) as usize;
                    let bh = ((4.0 + hash01(frame, 30 + b) * 60.0) * unit) as usize;
                    let shift = ((hash01(frame, 40 + b) - 0.5) * 50.0 * unit * amount) as isize;
                    for y in y0..(y0 + bh).min(h) {
                        let row = &mut data[y * w * 4..(y + 1) * w * 4];
                        tmp.copy_from_slice(row);
                        for x in 0..w {
                            let sx = (x as isize - shift).rem_euclid(w as isize) as usize;
                            row[x * 4..x * 4 + 4].copy_from_slice(&tmp[sx * 4..sx * 4 + 4]);
                        }
                    }
                }
            }
            PostFx::Grain { amount, size, fps } => {
                let amp = (amount * 255.0) as i32;
                let tick = (t * fps.max(1.0)).floor() as u32;
                let seed = hash(tick.wrapping_add(7919));
                let cell = (size * unit).round().max(1.0) as usize;
                let cols = w / cell + 1;
                for y in 0..h {
                    let cy = (y / cell) * cols;
                    let row = &mut data[y * w * 4..(y + 1) * w * 4];
                    for (x, px) in row.chunks_exact_mut(4).enumerate() {
                        let n = (hash((cy + x / cell) as u32 ^ seed) & 0xFF) as i32 - 128;
                        let d = (n * amp) >> 7;
                        px[0] = (px[0] as i32 + d).clamp(0, 255) as u8;
                        px[1] = (px[1] as i32 + d).clamp(0, 255) as u8;
                        px[2] = (px[2] as i32 + d).clamp(0, 255) as u8;
                    }
                }
            }
            PostFx::TrackingBand { period } => {
                let p = (t / period).fract();
                let center = (p * 1.3 - 0.15) * h as f32;
                let half = 40.0 * unit;
                let y0 = (center - half).max(0.0) as usize;
                let y1 = ((center + half).max(0.0) as usize).min(h);
                for y in y0..y1 {
                    let d = 1.0 - ((y as f32 - center).abs() / half);
                    let shift = (d * 14.0 * unit) as usize;
                    let row = &mut data[y * w * 4..(y + 1) * w * 4];
                    if shift > 0 && shift < w {
                        row.copy_within(0..(w - shift) * 4, shift * 4);
                    }
                    for (x, px) in row.chunks_exact_mut(4).enumerate() {
                        let n = (hash((y * w + x) as u32 ^ frame.wrapping_mul(31)) & 0x3F) as f32;
                        let add = (d * (20.0 + n)) as u32;
                        px[0] = (px[0] as u32 + add).min(255) as u8;
                        px[1] = (px[1] as u32 + add).min(255) as u8;
                        px[2] = (px[2] as u32 + add).min(255) as u8;
                    }
                }
            }
        }
    }
}
