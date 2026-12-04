//! Render a compiled plan to MP4: synthesise the WAV, spawn ffmpeg (raw RGBA on stdin + WAV),
//! render frames in parallel chunks with rayon and stream them to ffmpeg in order from a writer
//! thread. Frame buffers are recycled through a channel, so steady state allocates nothing.

use crate::audio;
use crate::compile::Compiled;
use crate::spec::Spec;
use anyhow::{anyhow, bail, Context, Result};
use rayon::prelude::*;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Instant;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

#[derive(Clone, Debug)]
pub struct EncodeOpts {
    pub preset: String,
    pub crf: u32,
    /// x264 threads (0 = ffmpeg default).
    pub threads: usize,
    /// Fraction of the video at which the thumbnail is taken.
    pub thumb_at: f32,
    pub thumb_dir: Option<PathBuf>,
    pub keep_wav: bool,
}

impl Default for EncodeOpts {
    fn default() -> Self {
        EncodeOpts {
            preset: "veryfast".into(),
            crf: 20,
            threads: 0,
            thumb_at: 0.12,
            thumb_dir: None,
            keep_wav: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RenderStats {
    pub frames: u32,
    pub duration: f32,
    pub wall_secs: f32,
    pub fps: f32,
    pub audio_secs: f32,
}

pub fn ffmpeg_bin() -> String {
    std::env::var("FFMPEG").unwrap_or_else(|_| "ffmpeg".into())
}

pub fn save_scaled_png(rgba: &[u8], w: u32, h: u32, target_w: u32, path: &Path) -> Result<()> {
    let src = Pixmap::from_vec(rgba.to_vec(), tiny_skia::IntSize::from_wh(w, h).unwrap()).ok_or_else(|| anyhow!("bad frame"))?;
    let k = target_w as f32 / w as f32;
    let th = ((h as f32 * k).round() as u32).max(1);
    let mut dst = Pixmap::new(target_w, th).unwrap();
    // Two-step downscale keeps thumbnails from aliasing.
    let mid_w = (target_w * 2).min(w);
    let km = mid_w as f32 / w as f32;
    let mut mid = Pixmap::new(mid_w, ((h as f32 * km).round() as u32).max(1)).unwrap();
    let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
    mid.draw_pixmap(0, 0, src.as_ref(), &paint, Transform::from_scale(km, km), None);
    let k2 = target_w as f32 / mid_w as f32;
    dst.draw_pixmap(0, 0, mid.as_ref(), &paint, Transform::from_scale(k2, k2), None);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    dst.save_png(path).map_err(|e| anyhow!("save png {}: {}", path.display(), e))
}

pub fn render_video(c: &Compiled, spec: &Spec, out: &Path, opts: &EncodeOpts) -> Result<RenderStats> {
    let plan = &c.plan;
    let t_start = Instant::now();
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    // Audio first (fast), so ffmpeg can mux in one pass.
    let wav = out.with_extension("wav");
    let synth = spec.audio.synth.unwrap_or(!plan.tracks.iter().any(|t| t.role == audio::Role::Music));
    let audio_on = spec.audio.enabled && (synth || !plan.tracks.is_empty());
    let ta = Instant::now();
    if audio_on {
        let cuts: Vec<f32> = plan.scenes.iter().skip(1).map(|s| s.start).collect();
        audio::render(
            &audio::AudioParams {
                music: &c.style.music,
                bpm: spec.audio.bpm.unwrap_or(c.style.music.bpm),
                seed: c.seed,
                duration: plan.frames as f32 / plan.fps as f32,
                volume: spec.audio.volume,
                sfx: spec.audio.sfx,
                cuts,
                synth,
                tracks: &plan.tracks,
                duck: spec.audio.duck.clamp(0.0, 1.0),
            },
            &wav,
        )?;
    }
    let audio_secs = ta.elapsed().as_secs_f32();
    let mut cmd = Command::new(ffmpeg_bin());
    cmd.args(["-y", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba"])
        .args(["-s", &format!("{}x{}", plan.w, plan.h), "-r", &plan.fps.to_string(), "-i", "-"]);
    if audio_on {
        cmd.arg("-i").arg(&wav);
    }
    cmd.args(["-map", "0:v"]);
    if audio_on {
        cmd.args(["-map", "1:a", "-c:a", "aac", "-b:a", "160k"]);
    }
    cmd.args(["-c:v", "libx264", "-preset", &opts.preset, "-crf", &opts.crf.to_string(), "-pix_fmt", "yuv420p"]);
    // Bitrate ceiling: CRF alone lets high-entropy frames (grain, noise, particles) balloon to
    // ~90 Mbps. 12 Mbps is well above what social platforms re-encode to.
    cmd.args(["-maxrate", "12M", "-bufsize", "24M"]);
    if opts.threads > 0 {
        cmd.args(["-threads", &opts.threads.to_string()]);
    }
    // No -t: the frame count defines the length (and -t made ffmpeg close stdin before the last
    // frame arrived, failing the writer with a broken pipe). The WAV is exactly as long.
    cmd.args(["-movflags", "+faststart"]);
    cmd.arg(out);
    cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    let mut child = cmd.spawn().with_context(|| format!("cannot start ffmpeg ('{}'). Is it on PATH? Set FFMPEG=/path/to/ffmpeg", ffmpeg_bin()))?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });

    let frame_bytes = (plan.w * plan.h * 4) as usize;
    let chunk = (rayon::current_num_threads() * 2).clamp(4, 48);
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(chunk * 2);
    let (ret_tx, ret_rx) = mpsc::channel::<Vec<u8>>();
    let writer = std::thread::spawn(move || -> std::io::Result<()> {
        let discard = std::env::var_os("VE_NO_ENCODE").is_some();
        for buf in rx {
            if !discard {
                stdin.write_all(&buf)?;
            }
            let _ = ret_tx.send(buf);
        }
        stdin.flush()?;
        Ok(())
    });
    let thumb_frame = ((plan.frames as f32 * opts.thumb_at) as u32).min(plan.frames.saturating_sub(1));
    let mut pool: Vec<Vec<u8>> = Vec::new();
    let mut f0 = 0u32;
    let mut send_err = false;
    let mut prof = (0.0f64, 0.0f64);
    while f0 < plan.frames {
        let n = chunk.min((plan.frames - f0) as usize);
        while let Ok(b) = ret_rx.try_recv() {
            pool.push(b);
        }
        let mut bufs: Vec<Vec<u8>> = (0..n).map(|_| pool.pop().unwrap_or_else(|| vec![0u8; frame_bytes])).collect();
        let tr = std::time::Instant::now();
        bufs.par_iter_mut().enumerate().for_each(|(k, buf)| plan.render_frame(f0 + k as u32, buf));
        prof.0 += tr.elapsed().as_secs_f64();
        let ts = std::time::Instant::now();
        for (k, buf) in bufs.into_iter().enumerate() {
            let f = f0 + k as u32;
            if f == thumb_frame {
                if let Some(td) = &opts.thumb_dir {
                    let name = out.file_stem().unwrap().to_string_lossy().to_string();
                    let _ = save_scaled_png(&buf, plan.w, plan.h, if plan.w > plan.h { 480 } else { 270 }, &td.join(format!("{}.png", name)));
                }
            }
            if tx.send(buf).is_err() {
                send_err = true;
                break;
            }
        }
        prof.1 += ts.elapsed().as_secs_f64();
        if send_err {
            break;
        }
        f0 += n as u32;
    }
    drop(tx);
    if std::env::var_os("VE_PROFILE").is_some() {
        eprintln!("[profile] render {:.2}s, blocked sending to encoder {:.2}s, loop ended at {:.2}s", prof.0, prof.1, t_start.elapsed().as_secs_f64());
    }
    let wres = writer.join().map_err(|_| anyhow!("writer thread panicked"))?;
    let status = child.wait()?;
    let err = err_thread.join().unwrap_or_default();
    if audio_on && !opts.keep_wav {
        let _ = std::fs::remove_file(&wav);
    }
    if !status.success() || wres.is_err() {
        bail!("ffmpeg failed for {} ({}): {}", out.display(), status, err.trim());
    }
    let wall = t_start.elapsed().as_secs_f32();
    Ok(RenderStats {
        frames: plan.frames,
        duration: plan.duration,
        wall_secs: wall,
        fps: plan.frames as f32 / wall.max(1e-3),
        audio_secs,
    })
}

/// Render selected frames to PNG (no encoding) for quick inspection.
pub fn preview(c: &Compiled, frames: &[u32], out_dir: &Path, name: &str) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(out_dir)?;
    let plan = &c.plan;
    let results: Vec<Result<PathBuf>> = frames
        .par_iter()
        .map(|&f| {
            let f = f.min(plan.frames.saturating_sub(1));
            let mut buf = vec![0u8; (plan.w * plan.h * 4) as usize];
            plan.render_frame(f, &mut buf);
            let pm = Pixmap::from_vec(buf, tiny_skia::IntSize::from_wh(plan.w, plan.h).unwrap()).unwrap();
            let p = out_dir.join(format!("{}_f{:04}.png", name, f));
            pm.save_png(&p).map_err(|e| anyhow!("{}", e))?;
            Ok(p)
        })
        .collect();
    results.into_iter().collect()
}
