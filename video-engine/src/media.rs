//! Media input: video clips and audio files, decoded by ffmpeg.
//!
//! Video frames are streamed from an ffmpeg child process already scaled to the layer's box and
//! resampled to one decoded frame per output frame. Rendering asks for frames roughly in order (a
//! chunk of frames is rendered in parallel, then the next chunk), so each stream keeps a small
//! window of decoded frames and only restarts the decoder (with a fast, accurate `-ss` seek) when a
//! request falls outside it, for example in a loop, a preview or a backwards jump.

use anyhow::{anyhow, bail, Context, Result};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use tiny_skia::{IntSize, Pixmap};

fn ffprobe_bin() -> String {
    std::env::var("FFPROBE").unwrap_or_else(|_| "ffprobe".into())
}

#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub duration: f32,
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub has_audio: bool,
}

pub fn probe(path: &Path) -> Result<MediaInfo> {
    if !path.exists() {
        bail!("media file not found: {}", path.display());
    }
    let out = Command::new(ffprobe_bin())
        .args(["-v", "error", "-show_entries", "format=duration:stream=codec_type,width,height", "-of", "json"])
        .arg(path)
        .output()
        .with_context(|| "cannot run ffprobe (set FFPROBE=/path/to/ffprobe)")?;
    if !out.status.success() {
        bail!("ffprobe cannot read {}: {}", path.display(), String::from_utf8_lossy(&out.stderr).trim());
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let duration = v["format"]["duration"].as_str().and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
    let mut info = MediaInfo { duration, width: 0, height: 0, has_video: false, has_audio: false };
    for s in v["streams"].as_array().cloned().unwrap_or_default() {
        match s["codec_type"].as_str() {
            Some("video") if !info.has_video => {
                info.has_video = true;
                info.width = s["width"].as_u64().unwrap_or(0) as u32;
                info.height = s["height"].as_u64().unwrap_or(0) as u32;
            }
            Some("audio") => info.has_audio = true,
            _ => {}
        }
    }
    Ok(info)
}

/// Decode `dur` seconds of audio starting at `trim` (None = to the end) to 44.1 kHz stereo f32.
pub fn decode_audio(path: &Path, trim: f32, dur: Option<f32>, tempo: f32) -> Result<(Vec<f32>, Vec<f32>)> {
    let mut cmd = Command::new(crate::encode::ffmpeg_bin());
    cmd.args(["-v", "error", "-nostdin"]);
    if trim > 0.0 {
        cmd.args(["-ss", &format!("{:.4}", trim)]);
    }
    if let Some(d) = dur {
        cmd.args(["-t", &format!("{:.4}", d * tempo)]);
    }
    cmd.arg("-i").arg(path).arg("-vn");
    if (tempo - 1.0).abs() > 1e-3 {
        // atempo accepts 0.5..2 per instance; chain for larger factors.
        let mut f = tempo;
        let mut chain = Vec::new();
        while f > 2.0 {
            chain.push("atempo=2.0".to_string());
            f /= 2.0;
        }
        while f < 0.5 {
            chain.push("atempo=0.5".to_string());
            f /= 0.5;
        }
        chain.push(format!("atempo={:.5}", f));
        cmd.args(["-af", &chain.join(",")]);
    }
    cmd.args(["-f", "f32le", "-ac", "2", "-ar", &crate::audio::SR.to_string(), "pipe:1"]);
    let out = cmd.output().with_context(|| "cannot run ffmpeg to decode audio")?;
    if !out.status.success() {
        bail!("ffmpeg cannot decode audio from {}: {}", path.display(), String::from_utf8_lossy(&out.stderr).trim());
    }
    let n = out.stdout.len() / 8;
    let (mut l, mut r) = (Vec::with_capacity(n), Vec::with_capacity(n));
    for c in out.stdout.chunks_exact(8) {
        l.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        r.push(f32::from_le_bytes([c[4], c[5], c[6], c[7]]));
    }
    Ok((l, r))
}

struct Decoder {
    child: Child,
    out: ChildStdout,
    /// Index of the next frame the pipe will deliver.
    next: u64,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct StreamState {
    dec: Option<Decoder>,
    cache: BTreeMap<u64, Arc<Pixmap>>,
    /// Frame index where the source ran out (frames at or beyond it don't exist).
    end: Option<u64>,
}

pub struct VideoStream {
    pub path: PathBuf,
    /// Decoded frame size (the layer's box for `cover`, the fitted size for `contain`).
    pub w: u32,
    pub h: u32,
    /// Source seconds per decoded frame = speed / fps.
    step: f64,
    trim: f64,
    /// Decoded frames available from `trim` to the end of the source.
    pub frames: u64,
    pub looped: bool,
    window: usize,
    cover: bool,
    state: Mutex<StreamState>,
    label: String,
}

impl VideoStream {
    #[allow(clippy::too_many_arguments)]
    pub fn new(path: PathBuf, info: &MediaInfo, w: u32, h: u32, cover: bool, fps: u32, speed: f32, trim: f32, looped: bool, label: String) -> Result<VideoStream> {
        if !info.has_video || info.width == 0 {
            bail!("{} has no video stream", path.display());
        }
        if trim >= info.duration {
            bail!("trim {:.2}s is past the end of {} ({:.2}s)", trim, path.display(), info.duration);
        }
        let step = speed as f64 / fps as f64;
        let frames = (((info.duration - trim) as f64) / step).floor().max(1.0) as u64;
        // Enough to cover one render chunk (<= 48 frames in flight) plus margin, capped by memory.
        let bytes = (w as usize * h as usize * 4).max(1);
        let window = (600_000_000 / bytes).clamp(56, 160);
        Ok(VideoStream {
            path,
            w,
            h,
            step,
            trim: trim as f64,
            frames,
            looped,
            window,
            cover,
            state: Mutex::new(StreamState { dec: None, cache: BTreeMap::new(), end: None }),
            label,
        })
    }

    fn spawn(&self, from: u64) -> Result<Decoder> {
        let fps = 1.0 / self.step;
        let vf = if self.cover {
            format!("fps={:.6},scale={}:{}:force_original_aspect_ratio=increase:flags=bicubic,crop={}:{}", fps, self.w, self.h, self.w, self.h)
        } else {
            format!("fps={:.6},scale={}:{}:flags=bicubic", fps, self.w, self.h)
        };
        let ss = self.trim + from as f64 * self.step;
        let mut child = Command::new(crate::encode::ffmpeg_bin())
            .args(["-v", "error", "-nostdin", "-ss", &format!("{:.4}", ss)])
            .arg("-i")
            .arg(&self.path)
            .args(["-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| "cannot start ffmpeg to decode video")?;
        let out = child.stdout.take().ok_or_else(|| anyhow!("no decoder stdout"))?;
        Ok(Decoder { child, out, next: from })
    }

    /// Map a decoded-frame index request onto the source (looping or holding the last frame).
    pub fn index_for(&self, k: i64) -> u64 {
        let k = k.max(0) as u64;
        if self.looped {
            k % self.frames.max(1)
        } else {
            k.min(self.frames.saturating_sub(1))
        }
    }

    /// The decoded frame `k` (already mapped with `index_for`).
    pub fn frame(&self, k: u64) -> Option<Arc<Pixmap>> {
        let mut st = self.state.lock().unwrap();
        if let Some(p) = st.cache.get(&k) {
            return Some(p.clone());
        }
        if let Some(end) = st.end {
            if k >= end {
                // Past the real end (the duration estimate was long): hold the last frame.
                return st.cache.range(..end).next_back().map(|(_, p)| p.clone());
            }
        }
        let need_restart = match &st.dec {
            None => true,
            Some(d) => k < d.next || k > d.next + 90,
        };
        if need_restart {
            if std::env::var_os("VE_DEBUG_MEDIA").is_some() {
                eprintln!("[media] {}: (re)start decoder at frame {} (was at {:?})", self.label, k, st.dec.as_ref().map(|d| d.next));
            }
            st.dec = None;
            match self.spawn(k) {
                Ok(d) => st.dec = Some(d),
                Err(e) => {
                    eprintln!("warning: {}: {}", self.label, e);
                    return None;
                }
            }
        }
        let bytes = self.w as usize * self.h as usize * 4;
        loop {
            let Some(d) = st.dec.as_mut() else { return None };
            let idx = d.next;
            let mut buf = vec![0u8; bytes];
            if d.out.read_exact(&mut buf).is_err() {
                // End of stream.
                st.end = Some(idx);
                st.dec = None;
                return st.cache.range(..=k).next_back().map(|(_, p)| p.clone());
            }
            d.next += 1;
            let pm = Arc::new(Pixmap::from_vec(buf, IntSize::from_wh(self.w, self.h)?)?);
            st.cache.insert(idx, pm.clone());
            while st.cache.len() > self.window {
                let first = *st.cache.keys().next().unwrap();
                st.cache.remove(&first);
            }
            if idx == k {
                return Some(pm);
            }
        }
    }
}
