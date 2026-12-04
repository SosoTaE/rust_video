//! QA tooling: contact sheets built from frames extracted out of the *encoded* MP4s (so they show
//! exactly what viewers get), ffprobe checks, and the HTML gallery.

use crate::encode::ffmpeg_bin;
use crate::layers::text::label_sprite;
use crate::render::blit;
use anyhow::{anyhow, bail, Context, Result};
use rayon::prelude::*;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use tiny_skia::Pixmap;

fn ffprobe_bin() -> String {
    std::env::var("FFPROBE").unwrap_or_else(|_| "ffprobe".into())
}

pub fn collect_mp4s(inputs: &[PathBuf]) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for i in inputs {
        if i.is_dir() {
            if let Ok(rd) = std::fs::read_dir(i) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.extension().map(|x| x == "mp4").unwrap_or(false) {
                        v.push(p);
                    }
                }
            }
        } else {
            v.push(i.clone());
        }
    }
    v.sort();
    v
}

pub struct Probe {
    pub duration: f32,
    pub w: u32,
    pub h: u32,
    pub has_audio: bool,
    pub audio_duration: f32,
    pub size: u64,
    pub vcodec: String,
    pub pix_fmt: String,
}

pub fn probe(p: &Path) -> Result<Probe> {
    let out = Command::new(ffprobe_bin())
        .args(["-v", "error", "-show_entries", "format=duration,size:stream=codec_type,codec_name,width,height,pix_fmt,duration", "-of", "json"])
        .arg(p)
        .output()
        .context("cannot run ffprobe")?;
    if !out.status.success() {
        bail!("ffprobe failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    let v: Value = serde_json::from_slice(&out.stdout)?;
    let f = |x: &Value| x.as_str().and_then(|s| s.parse::<f32>().ok()).unwrap_or(0.0);
    let mut pr = Probe {
        duration: f(&v["format"]["duration"]),
        size: v["format"]["size"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0),
        w: 0,
        h: 0,
        has_audio: false,
        audio_duration: 0.0,
        vcodec: String::new(),
        pix_fmt: String::new(),
    };
    for s in v["streams"].as_array().cloned().unwrap_or_default() {
        match s["codec_type"].as_str() {
            Some("video") => {
                pr.w = s["width"].as_u64().unwrap_or(0) as u32;
                pr.h = s["height"].as_u64().unwrap_or(0) as u32;
                pr.vcodec = s["codec_name"].as_str().unwrap_or("").into();
                pr.pix_fmt = s["pix_fmt"].as_str().unwrap_or("").into();
            }
            Some("audio") => {
                pr.has_audio = true;
                pr.audio_duration = f(&s["duration"]);
            }
            _ => {}
        }
    }
    Ok(pr)
}

/// Extract one frame at time `t`, scaled to `w` x `h`, as a premultiplied (opaque) pixmap.
fn grab(p: &Path, t: f32, w: u32, h: u32) -> Result<Pixmap> {
    let out = Command::new(ffmpeg_bin())
        .args(["-v", "error", "-ss", &format!("{:.3}", t)])
        .arg("-i")
        .arg(p)
        .args(["-frames:v", "1", "-vf", &format!("scale={}:{}:flags=area", w, h), "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .output()
        .context("cannot run ffmpeg")?;
    let need = (w * h * 4) as usize;
    if out.stdout.len() < need {
        bail!("frame grab failed for {} at {:.2}s: {}", p.display(), t, String::from_utf8_lossy(&out.stderr));
    }
    Pixmap::from_vec(out.stdout[..need].to_vec(), tiny_skia::IntSize::from_wh(w, h).unwrap()).ok_or_else(|| anyhow!("bad frame"))
}

pub fn contact_sheet(inputs: &[PathBuf], out: &Path, n_frames: usize, cell: u32) -> Result<()> {
    let files = collect_mp4s(inputs);
    if files.is_empty() {
        bail!("no mp4 files found");
    }
    let fracs: Vec<f32> = if n_frames == 5 {
        vec![0.0, 0.25, 0.5, 0.75, 0.95]
    } else {
        (0..n_frames).map(|i| i as f32 / n_frames.max(1) as f32).collect()
    };
    let cell_h = (cell as f32 * 16.0 / 9.0).round() as u32 & !1;
    let label_h = 26u32;
    let pad = 6u32;
    let row_h = label_h + cell_h + pad;
    let sheet_w = pad + n_frames as u32 * (cell + pad);
    let (font, _) = crate::fonts::resolve(&["segoeuib.ttf".into(), "DejaVuSans-Bold.ttf".into()])?;
    let rows: Vec<Result<Vec<(Pixmap, u32)>>> = files
        .par_iter()
        .map(|f| {
            let pr = probe(f)?;
            let land = pr.w > pr.h;
            let (fw, fh) = if land { (cell, ((cell as f32 * pr.h as f32 / pr.w as f32).round() as u32) & !1) } else { (cell, cell_h) };
            fracs
                .iter()
                .map(|fr| {
                    let t = (pr.duration * fr).min(pr.duration - 0.05).max(0.0);
                    let pm = grab(f, t, fw, fh)?;
                    Ok((pm, if land { (cell_h - fh) / 2 } else { 0 }))
                })
                .collect()
        })
        .collect();
    let mut sheet = Pixmap::new(sheet_w, pad + rows.len() as u32 * row_h).unwrap();
    sheet.fill(tiny_skia::Color::from_rgba8(24, 24, 28, 255));
    for (ri, (f, row)) in files.iter().zip(rows).enumerate() {
        let y0 = pad + ri as u32 * row_h;
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        let (sp, w, lh) = label_sprite(&font, &name, 17.0, crate::color::Rgba::new(0.9, 0.9, 0.92, 1.0), 0.0, false);
        blit(&mut sheet, &sp.pix, (pad as f32 + w / 2.0 - sp.ox) as i32, (y0 as f32 + 2.0 + lh / 2.0 - sp.oy) as i32, 1.0);
        match row {
            Ok(cells) => {
                for (ci, (pm, dy)) in cells.iter().enumerate() {
                    let x = pad + ci as u32 * (cell + pad);
                    blit(&mut sheet, pm, x as i32, (y0 + label_h + dy) as i32, 1.0);
                }
            }
            Err(e) => eprintln!("contact sheet: {}: {:#}", name, e),
        }
    }
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    sheet.save_png(out).map_err(|e| anyhow!("{}", e))?;
    Ok(())
}

pub fn probe_dir(dir: &Path) -> Result<()> {
    let files = collect_mp4s(&[dir.to_path_buf()]);
    let results: Vec<(PathBuf, Result<Probe>)> = files.par_iter().map(|f| (f.clone(), probe(f))).collect();
    let mut csv = String::from("video,duration_s,width,height,orientation,vcodec,pix_fmt,audio,audio_duration_s,size_kb,status,issues\n");
    let mut bad = 0;
    for (f, r) in &results {
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        match r {
            Ok(p) => {
                let mut issues = Vec::new();
                if !(12.0..=20.5).contains(&p.duration) {
                    issues.push(format!("duration {:.2}s outside 12-20s", p.duration));
                }
                if !((p.w == 1080 && p.h == 1920) || (p.w == 1920 && p.h == 1080)) {
                    issues.push(format!("resolution {}x{}", p.w, p.h));
                }
                if !p.has_audio {
                    issues.push("no audio stream".into());
                } else if (p.audio_duration - p.duration).abs() > 0.15 {
                    issues.push(format!("audio {:.2}s vs video {:.2}s", p.audio_duration, p.duration));
                }
                if p.size < 50_000 {
                    issues.push(format!("tiny file ({} bytes)", p.size));
                }
                if p.vcodec != "h264" || p.pix_fmt != "yuv420p" {
                    issues.push(format!("codec {} {}", p.vcodec, p.pix_fmt));
                }
                if !issues.is_empty() {
                    bad += 1;
                }
                csv += &format!(
                    "{},{:.2},{},{},{},{},{},{},{:.2},{},{},\"{}\"\n",
                    name,
                    p.duration,
                    p.w,
                    p.h,
                    if p.w > p.h { "landscape" } else { "portrait" },
                    p.vcodec,
                    p.pix_fmt,
                    p.has_audio,
                    p.audio_duration,
                    p.size / 1024,
                    if issues.is_empty() { "ok" } else { "FAIL" },
                    issues.join("; ")
                );
            }
            Err(e) => {
                bad += 1;
                csv += &format!("{},,,,,,,,,,FAIL,\"{}\"\n", name, e);
            }
        }
    }
    std::fs::write(dir.join("qa_probe.csv"), &csv)?;
    println!("probed {} videos: {} ok, {} with issues -> {}", results.len(), results.len() - bad, bad, dir.join("qa_probe.csv").display());
    if bad > 0 {
        for l in csv.lines().filter(|l| l.contains("FAIL")) {
            println!("  {}", l);
        }
    }
    Ok(())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

pub fn gallery(root: &Path, out: &Path, specs: &Path, html: &Path) -> Result<()> {
    let html_dir = html.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(html_dir)?;
    let rel = |p: &Path| -> String {
        // Relative path from the gallery folder (both live under the engine root).
        let a: Vec<_> = html_dir.components().collect();
        let b: Vec<_> = p.components().collect();
        let common = a.iter().zip(b.iter()).take_while(|(x, y)| x == y).count();
        let mut s = String::new();
        for _ in common..a.len() {
            s += "../";
        }
        let tail: Vec<String> = b[common..].iter().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
        s.push_str(&tail.join("/"));
        s
    };
    let mut items = Vec::new();
    let mut spec_files: Vec<PathBuf> = std::fs::read_dir(specs)?.flatten().map(|e| e.path()).filter(|p| p.extension().map(|x| x == "json").unwrap_or(false)).collect();
    spec_files.sort();
    let mut niches: Vec<(String, String)> = Vec::new();
    let mut styles: Vec<(String, String)> = Vec::new();
    for sp in &spec_files {
        let stem = sp.file_stem().unwrap().to_string_lossy().to_string();
        let mp4 = out.join(format!("{}.mp4", stem));
        if !mp4.exists() {
            continue;
        }
        let v: Value = serde_json::from_str(&std::fs::read_to_string(sp)?)?;
        let m = &v["meta"];
        let niche = m["niche"].as_str().unwrap_or("other").to_string();
        let niche_label = m["niche_label"].as_str().unwrap_or(&niche).to_string();
        let style = v["style"].as_str().map(|s| s.to_string()).or_else(|| v["style"]["preset"].as_str().map(|s| s.to_string())).unwrap_or_default();
        let style_label = crate::style::load(&root.join("styles"), &style, None).map(|s| s.label).unwrap_or(style.clone());
        if !niches.iter().any(|n| n.0 == niche) {
            niches.push((niche.clone(), niche_label.clone()));
        }
        if !styles.iter().any(|n| n.0 == style) {
            styles.push((style.clone(), style_label.clone()));
        }
        let thumb = out.join("thumbs").join(format!("{}.png", stem));
        let land = v["canvas"]["w"].as_u64().unwrap_or(1080) > v["canvas"]["h"].as_u64().unwrap_or(1920);
        let dur: f64 = v["scenes"].as_array().map(|a| a.iter().map(|s| s["duration"].as_f64().unwrap_or(0.0)).sum()).unwrap_or(0.0);
        items.push(format!(
            r#"<figure class="card{land}" data-niche="{niche}" data-style="{style}"><video src="{src}" poster="{poster}" preload="none" muted loop playsinline controls></video><figcaption><b>{title}</b><span>#{idx} · {nl} · {sl} · {dur:.1}s{lo}</span></figcaption></figure>"#,
            land = if land { " land" } else { "" },
            niche = esc(&niche),
            style = esc(&style),
            src = esc(&rel(&mp4)),
            poster = esc(&rel(&thumb)),
            title = esc(m["title"].as_str().unwrap_or(&stem)),
            idx = m["index"].as_u64().unwrap_or(0),
            nl = esc(&niche_label),
            sl = esc(&style_label),
            dur = dur,
            lo = if land { " · 16:9" } else { "" },
        ));
    }
    let buttons = |kind: &str, list: &[(String, String)]| -> String {
        let mut s = format!(r#"<button class="on" data-kind="{}" data-val="*">All</button>"#, kind);
        for (k, l) in list {
            s += &format!(r#"<button data-kind="{}" data-val="{}">{}</button>"#, kind, esc(k), esc(l));
        }
        s
    };
    let page = format!(
        r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Video Engine Gallery</title>
<style>
:root{{--bg:#111214;--fg:#ecebe8;--mut:#9a9aa2;--acc:#ffcf4a}}
*{{box-sizing:border-box}}body{{margin:0;background:var(--bg);color:var(--fg);font:15px/1.4 system-ui,-apple-system,Segoe UI,sans-serif}}
header{{position:sticky;top:0;z-index:2;background:#111214ee;backdrop-filter:blur(8px);padding:16px 24px;border-bottom:1px solid #26272b}}
h1{{margin:0 0 4px;font-size:20px}}.sub{{color:var(--mut);margin-bottom:10px}}
.row{{display:flex;flex-wrap:wrap;gap:6px;margin:6px 0;align-items:center}}.row label{{color:var(--mut);width:52px}}
button{{background:#202126;color:var(--fg);border:1px solid #303137;border-radius:999px;padding:5px 12px;cursor:pointer;font:inherit;font-size:13px}}
button.on{{background:var(--acc);color:#111;border-color:var(--acc)}}
main{{display:grid;grid-template-columns:repeat(auto-fill,minmax(210px,1fr));gap:18px;padding:22px 24px}}
.card{{margin:0;background:#1a1b1f;border-radius:12px;overflow:hidden;border:1px solid #26272b}}
.card.land{{grid-column:span 2}}
video{{display:block;width:100%;aspect-ratio:9/16;background:#000;object-fit:cover}}.land video{{aspect-ratio:16/9}}
figcaption{{padding:8px 10px 10px}}figcaption b{{display:block;font-size:14px}}figcaption span{{color:var(--mut);font-size:12px}}
.hidden{{display:none}}#count{{color:var(--mut)}}
</style></head><body>
<header><h1>Video Engine — {n} videos</h1><div class="sub">10 niches × 10 styles, rendered from JSON specs by a from-scratch Rust engine. Click a video to play. <span id="count"></span></div>
<div class="row"><label>Niche</label>{nb}</div><div class="row"><label>Style</label>{sb}</div></header>
<main>{items}</main>
<script>
const sel={{niche:'*',style:'*'}};
function apply(){{let n=0;document.querySelectorAll('.card').forEach(c=>{{const ok=(sel.niche==='*'||c.dataset.niche===sel.niche)&&(sel.style==='*'||c.dataset.style===sel.style);c.classList.toggle('hidden',!ok);if(ok)n++;else{{const v=c.querySelector('video');v.pause();}}}});document.getElementById('count').textContent=n+' shown';}}
document.querySelectorAll('header button').forEach(b=>b.addEventListener('click',()=>{{const k=b.dataset.kind;sel[k]=b.dataset.val;document.querySelectorAll('button[data-kind="'+k+'"]').forEach(x=>x.classList.toggle('on',x===b));apply();}}));
document.querySelectorAll('video').forEach(v=>{{v.addEventListener('mouseenter',()=>v.play().catch(()=>{{}}));v.addEventListener('mouseleave',()=>v.pause());}});
apply();
</script></body></html>"#,
        n = items.len(),
        nb = buttons("niche", &niches),
        sb = buttons("style", &styles),
        items = items.join("\n")
    );
    std::fs::write(html, page)?;
    println!("gallery with {} videos -> {}", items.len(), html.display());
    Ok(())
}
