//! Media input: video clips and audio files, decoded by ffmpeg.
//!
//! Video frames are streamed from an ffmpeg child process already scaled to the layer's box and
//! resampled to one decoded frame per output frame. Rendering asks for frames roughly in order (a
//! chunk of frames is rendered in parallel, then the next chunk), so each stream keeps a small
//! window of decoded frames and only restarts the decoder (with a fast, accurate `-ss` seek) when a
//! request falls outside it, for example in a loop, a preview or a backwards jump.

use anyhow::{anyhow, bail, Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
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

fn probe_cache() -> &'static Mutex<HashMap<PathBuf, MediaInfo>> {
    static C: OnceLock<Mutex<HashMap<PathBuf, MediaInfo>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Probe many files at once (each ffprobe launch costs ~0.3 s on Windows, mostly process start-up),
/// filling the cache that `probe` reads. Failures are ignored here and reported by `probe`.
pub fn probe_all(paths: Vec<PathBuf>) {
    let todo: Vec<PathBuf> = {
        let c = probe_cache().lock().unwrap();
        let mut v: Vec<PathBuf> = paths.into_iter().filter(|p| !c.contains_key(p)).collect();
        v.sort();
        v.dedup();
        v
    };
    if todo.len() < 2 {
        return;
    }
    std::thread::scope(|s| {
        for p in &todo {
            s.spawn(move || {
                let _ = probe(p);
            });
        }
    });
}

/// ffprobe a media file (cached per path for the life of the process).
pub fn probe(path: &Path) -> Result<MediaInfo> {
    if let Some(i) = probe_cache().lock().unwrap().get(path) {
        return Ok(i.clone());
    }
    let info = probe_uncached(path)?;
    probe_cache().lock().unwrap().insert(path.to_path_buf(), info.clone());
    Ok(info)
}

fn probe_uncached(path: &Path) -> Result<MediaInfo> {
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
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// How far below the newest request frames are still kept. Rendering works in chunks of at most
/// 48 frames, so every frame of the current chunk stays in the cache.
const LAG: u64 = 48;
/// A request this far beyond the decoder's position restarts it with a seek instead of decoding through.
const SKIP: u64 = 90;

/// One decoded frame: YUV 4:2:0 from the pipe, converted to RGBA once by the first render thread
/// that needs it. Moving YUV through the pipe is 2.7x fewer bytes than RGBA, and the conversion runs
/// in parallel on the render threads instead of serially in the decoder.
struct Slot {
    yuv: Vec<u8>,
    rgba: OnceLock<Option<Arc<Pixmap>>>,
}

struct StreamState {
    cache: BTreeMap<u64, Arc<Slot>>,
    /// Index of the next frame the decoder thread will deliver.
    next: u64,
    /// Bumped to make the decoder thread restart at `next`.
    gen: u64,
    /// Frames below this may be evicted; the decoder stays within `window` frames above it.
    low: u64,
    /// Frame index where the source ran out (frames at or beyond it don't exist).
    end: Option<u64>,
    running: bool,
    failed: bool,
    stop: bool,
}

struct Inner {
    path: PathBuf,
    /// Decoded frame size (the layer's box for `cover`, the fitted size for `contain`).
    w: u32,
    h: u32,
    /// Source seconds per decoded frame = speed / fps.
    step: f64,
    trim: f64,
    window: u64,
    cover: bool,
    label: String,
    st: Mutex<StreamState>,
    cv: Condvar,
    /// Recycled frame buffers. Allocating and freeing megabytes per frame costs page faults and,
    /// on Windows, cross-core TLB flushes that stall every render thread.
    free_yuv: Mutex<Vec<Vec<u8>>>,
    free_rgba: Mutex<Vec<Vec<u8>>>,
}

/// A video clip decoded ahead of the renderer by a background thread that reads an ffmpeg pipe.
/// Render threads only wait for the frame they need; the decoder runs up to `window` frames ahead.
pub struct VideoStream {
    /// Decoded frames available from `trim` to the end of the source.
    pub frames: u64,
    pub looped: bool,
    inner: Arc<Inner>,
}

impl Drop for VideoStream {
    fn drop(&mut self) {
        if let Ok(mut st) = self.inner.st.lock() {
            st.stop = true;
        }
        self.inner.cv.notify_all();
    }
}

impl Inner {
    fn spawn(&self, from: u64) -> Result<Decoder> {
        let fps = 1.0 / self.step;
        let vf = if self.cover {
            format!("fps={:.6},scale={}:{}:force_original_aspect_ratio=increase:flags=bicubic:{},crop={}:{}", fps, self.w, self.h, YUV_OUT, self.w, self.h)
        } else {
            format!("fps={:.6},scale={}:{}:flags=bicubic:{}", fps, self.w, self.h, YUV_OUT)
        };
        let ss = self.trim + from as f64 * self.step;
        let mut cmd = Command::new(crate::encode::ffmpeg_bin());
        cmd.args(["-v", "error", "-nostdin", "-ss", &format!("{:.4}", ss)])
            .arg("-i")
            .arg(&self.path)
            .args(["-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "yuv420p", "pipe:1"])
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        // Above-normal priority: the renderer keeps every core busy, and a starved decoder stalls
        // every render thread that needs its next frame (this halves read latency under load).
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0000_8000); // ABOVE_NORMAL_PRIORITY_CLASS
        }
        cmd.stdout(Stdio::piped());
        let mut child = cmd.spawn().with_context(|| "cannot start ffmpeg to decode video")?;
        let out = child.stdout.take().ok_or_else(|| anyhow!("no decoder stdout"))?;
        Ok(Decoder { child, out })
    }

    /// Return an evicted frame's buffers to the pools (unless a render thread still holds them).
    fn recycle(&self, slot: Arc<Slot>) {
        let Ok(slot) = Arc::try_unwrap(slot) else { return };
        if let Some(Some(pm)) = slot.rgba.into_inner() {
            if let Ok(pm) = Arc::try_unwrap(pm) {
                let mut f = self.free_rgba.lock().unwrap();
                if f.len() < 64 {
                    f.push(pm.take());
                }
            }
        }
        let mut f = self.free_yuv.lock().unwrap();
        if f.len() < 64 {
            f.push(slot.yuv);
        }
    }

    /// The decoder thread: reads frames from ffmpeg (outside the lock) into the cache.
    fn run(self: Arc<Inner>) {
        let bytes = self.w as usize * self.h as usize * 3 / 2;
        let mut dec: Option<Decoder> = None;
        let mut my_gen = u64::MAX;
        loop {
            let (from, gen) = {
                let mut st = self.st.lock().unwrap();
                loop {
                    if st.stop {
                        return;
                    }
                    if st.gen != my_gen || (dec.is_some() && st.next < st.low + self.window) {
                        break;
                    }
                    st = self.cv.wait(st).unwrap();
                }
                (st.next, st.gen)
            };
            if gen != my_gen {
                drop(dec.take()); // stop the old ffmpeg before starting the new one
                if debug() {
                    eprintln!("[media] {}: decoder (re)start at frame {}", self.label, from);
                }
                match self.spawn(from) {
                    Ok(d) => dec = Some(d),
                    Err(e) => {
                        eprintln!("warning: {}: {}", self.label, e);
                        self.st.lock().unwrap().failed = true;
                        self.cv.notify_all();
                        return;
                    }
                }
                my_gen = gen;
            }
            let Some(d) = dec.as_mut() else { continue };
            let mut buf = self.free_yuv.lock().unwrap().pop().unwrap_or_else(|| vec![0u8; bytes]);
            let ok = d.out.read_exact(&mut buf).is_ok();
            let mut st = self.st.lock().unwrap();
            if st.gen != my_gen {
                continue; // a restart was requested while reading; this frame belongs to the old position
            }
            if !ok {
                let idx = st.next;
                st.end = Some(st.end.map_or(idx, |e| e.min(idx)));
                dec = None;
            } else {
                let idx = st.next;
                st.next += 1;
                st.cache.insert(idx, Arc::new(Slot { yuv: buf, rgba: OnceLock::new() }));
                let low = st.low;
                let mut evicted = Vec::new();
                while let Some((&first, _)) = st.cache.first_key_value() {
                    if first >= low && st.cache.len() as u64 <= self.window {
                        break;
                    }
                    evicted.extend(st.cache.remove(&first));
                }
                drop(st);
                for slot in evicted {
                    self.recycle(slot);
                }
                self.cv.notify_all();
                continue;
            }
            drop(st);
            self.cv.notify_all();
        }
    }
}

/// ffmpeg converts to full-range BT.601 YUV whatever the source's matrix, so one conversion fits all.
const YUV_OUT: &str = "out_color_matrix=bt601:out_range=full";

/// One full-range BT.601 pixel to RGB (16.16 fixed point: 1.402, 0.344136, 0.714136, 1.772).
#[inline(always)]
fn yuv_px(y: u8, u: u8, v: u8) -> [u8; 3] {
    let y = ((y as i32) << 16) + 32768;
    let (u, v) = (u as i32 - 128, v as i32 - 128);
    [
        ((y + 91881 * v) >> 16).clamp(0, 255) as u8,
        ((y - 22554 * u - 46802 * v) >> 16).clamp(0, 255) as u8,
        ((y + 116130 * u) >> 16).clamp(0, 255) as u8,
    ]
}

/// The Y, U and V planes of a w x h 4:2:0 frame (w and h even).
fn planes(yuv: &[u8], w: usize, h: usize) -> Option<(&[u8], &[u8], &[u8])> {
    let (ys, cs) = (w * h, (w / 2) * (h / 2));
    if yuv.len() < ys + 2 * cs {
        return None;
    }
    let (yp, rest) = yuv.split_at(ys);
    let (up, vp) = rest.split_at(cs);
    Some((yp, up, &vp[..cs]))
}

/// Convert a YUV frame to an opaque RGBA pixmap.
fn yuv420_to_pixmap(yuv: &[u8], w: u32, h: u32, mut out: Vec<u8>) -> Option<Pixmap> {
    let (wu, hu) = (w as usize, h as usize);
    let (yp, up, vp) = planes(yuv, wu, hu)?;
    let cw = wu / 2;
    out.resize(wu * hu * 4, 0);
    for (row, dst) in out.chunks_exact_mut(wu * 4).enumerate() {
        let yr = &yp[row * wu..row * wu + wu];
        let c = (row / 2) * cw;
        let (ur, vr) = (&up[c..c + cw], &vp[c..c + cw]);
        for (x, px) in dst.chunks_exact_mut(4).enumerate() {
            let [r, g, b] = yuv_px(yr[x], ur[x / 2], vr[x / 2]);
            px.copy_from_slice(&[r, g, b, 255]);
        }
    }
    Pixmap::from_vec(out, IntSize::from_wh(w, h)?)
}

fn debug() -> bool {
    std::env::var_os("VE_DEBUG_MEDIA").is_some()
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
        // One render chunk (LAG) plus read-ahead, capped by memory. Cached frames are YUV
        // (1.5 bytes/px); budget ~400 MB, about 128 frames at 1080x1920.
        let yuv = (w as usize * h as usize * 3 / 2).max(1);
        let window = (400_000_000 / yuv).clamp(LAG as usize + 48, 256) as u64;
        let inner = Arc::new(Inner {
            path,
            w,
            h,
            step,
            trim: trim as f64,
            window,
            cover,
            label,
            st: Mutex::new(StreamState { cache: BTreeMap::new(), next: 0, gen: 0, low: 0, end: None, running: false, failed: false, stop: false }),
            cv: Condvar::new(),
            free_yuv: Mutex::new(Vec::new()),
            free_rgba: Mutex::new(Vec::new()),
        });
        Ok(VideoStream { frames, looped, inner })
    }

    /// Decoded frame size (the layer's box for `cover`, the fitted size for `contain`).
    pub fn size(&self) -> (u32, u32) {
        (self.inner.w, self.inner.h)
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

    /// Wait for decoded frame `k` (already mapped with `index_for`).
    fn slot(&self, k: u64) -> Option<Arc<Slot>> {
        let inner = &self.inner;
        let mut st = inner.st.lock().unwrap();
        if !st.running {
            st.running = true;
            st.next = k;
            st.low = k.saturating_sub(LAG);
            st.gen += 1;
            let th = inner.clone();
            if let Err(e) = std::thread::Builder::new().name("video-decode".into()).spawn(move || th.run()) {
                eprintln!("warning: {}: cannot start decoder thread: {}", inner.label, e);
                st.failed = true;
            }
        }
        loop {
            // Past the real end (the duration estimate was long): use the last real frame.
            let k = match st.end {
                Some(end) if k >= end => end.saturating_sub(1),
                _ => k,
            };
            if let Some(slot) = st.cache.get(&k) {
                return Some(slot.clone());
            }
            if st.failed || st.end == Some(0) {
                return None;
            }
            if k < st.next || k > st.next + SKIP {
                // Evicted, behind the decoder, or far ahead: restart there.
                st.next = k;
                st.low = k.saturating_sub(LAG);
                st.gen += 1;
                let keep = st.cache.split_off(&k.saturating_sub(LAG));
                let old = std::mem::replace(&mut st.cache, keep);
                for (_, slot) in old {
                    inner.recycle(slot);
                }
                inner.cv.notify_all();
            } else if k.saturating_sub(LAG) > st.low {
                st.low = k.saturating_sub(LAG);
                inner.cv.notify_all();
            }
            st = inner.cv.wait(st).unwrap();
        }
    }

    /// Decoded frame `k` as RGBA, converted once and shared (for transformed or rounded drawing).
    pub fn frame(&self, k: u64) -> Option<Arc<Pixmap>> {
        let slot = self.slot(k)?;
        let inner = &self.inner;
        slot.rgba
            .get_or_init(|| {
                let buf = inner.free_rgba.lock().unwrap().pop().unwrap_or_else(|| vec![0u8; inner.w as usize * inner.h as usize * 4]);
                yuv420_to_pixmap(&slot.yuv, inner.w, inner.h, buf).map(Arc::new)
            })
            .clone()
    }

    /// Draw frame `k` untransformed with its top-left at (dx, dy), converting YUV straight into the
    /// canvas: one pass over memory instead of convert-then-blit. Returns false if there's no frame.
    pub fn draw_direct(&self, k: u64, dst: &mut Pixmap, dx: i32, dy: i32, opacity: f32) -> bool {
        let Some(slot) = self.slot(k) else { return false };
        if let Some(Some(pm)) = slot.rgba.get() {
            crate::render::blit(dst, pm, dx, dy, opacity);
            return true;
        }
        let (w, h) = (self.inner.w as i32, self.inner.h as i32);
        let Some((yp, up, vp)) = planes(&slot.yuv, w as usize, h as usize) else { return false };
        let (dw, dh) = (dst.width() as i32, dst.height() as i32);
        let (x0, y0, x1, y1) = (dx.max(0), dy.max(0), (dx + w).min(dw), (dy + h).min(dh));
        if x0 >= x1 || y0 >= y1 {
            return true;
        }
        let op = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
        if op == 0 {
            return true;
        }
        let cw = (w / 2) as usize;
        let d = dst.data_mut();
        for y in y0..y1 {
            let sy = (y - dy) as usize;
            let yr = &yp[sy * w as usize..(sy + 1) * w as usize];
            let c = (sy / 2) * cw;
            let (ur, vr) = (&up[c..c + cw], &vp[c..c + cw]);
            let row = &mut d[((y * dw + x0) * 4) as usize..((y * dw + x1) * 4) as usize];
            for (i, px) in row.chunks_exact_mut(4).enumerate() {
                let sx = (x0 - dx) as usize + i;
                let [r, g, b] = yuv_px(yr[sx], ur[sx / 2], vr[sx / 2]);
                if op >= 256 {
                    px.copy_from_slice(&[r, g, b, 255]);
                } else {
                    // Source-over of an opaque pixel at opacity op/256 (premultiplied destination).
                    let k = 256 - op;
                    px[0] = ((r as u32 * op + px[0] as u32 * k) >> 8) as u8;
                    px[1] = ((g as u32 * op + px[1] as u32 * k) >> 8) as u8;
                    px[2] = ((b as u32 * op + px[2] as u32 * k) >> 8) as u8;
                    px[3] = ((255 * op + px[3] as u32 * k) >> 8) as u8;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn yuv_conversion() {
        // Mid-grey, pure-ish red and white in full-range BT.601.
        assert_eq!(yuv_px(128, 128, 128), [128, 128, 128]);
        assert_eq!(yuv_px(255, 128, 128), [255, 255, 255]);
        let [r, g, b] = yuv_px(76, 85, 255);
        assert!(r > 250 && g < 5 && b < 5, "{r} {g} {b}");
    }
}
