//! Captions: timed subtitles over the whole video, from inline cues or an SRT file, with optional
//! word-by-word highlighting (the "karaoke" look of short-form video).

use crate::layers::{self, BuildCtx};
use crate::render::{Fill, Node, NodeKind};
use crate::timeline::{key, Easing, Prop};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct Cue {
    pub start: f32,
    pub end: f32,
    pub text: String,
    /// Start time of each word (same count as the words of `text`), if known.
    pub words: Option<Vec<f32>>,
}

fn srt_time(s: &str) -> Result<f32> {
    // 00:01:02,345 (or with '.')
    let s = s.trim().replace('.', ",");
    let (hms, ms) = s.split_once(',').unwrap_or((&s, "0"));
    let p: Vec<&str> = hms.split(':').collect();
    if p.len() != 3 {
        bail!("bad SRT time '{}'", s);
    }
    let n = |x: &str| x.trim().parse::<f32>().map_err(|_| anyhow!("bad SRT time '{}'", s));
    // "345" (SRT) and "2" (from "3.2") are both fractions of a second.
    let frac = format!("0.{}", ms.trim()).parse::<f32>().map_err(|_| anyhow!("bad SRT time '{}'", s))?;
    Ok(n(p[0])? * 3600.0 + n(p[1])? * 60.0 + n(p[2])? + frac)
}

pub fn parse_srt(text: &str) -> Result<Vec<Cue>> {
    let mut cues = Vec::new();
    let norm = text.replace("\r\n", "\n");
    for (bi, block) in norm.split("\n\n").enumerate() {
        let lines: Vec<&str> = block.lines().filter(|l| !l.trim().is_empty()).collect();
        if lines.is_empty() {
            continue;
        }
        let ti = lines.iter().position(|l| l.contains("-->")).ok_or_else(|| anyhow!("SRT block {} has no 'start --> end' line", bi + 1))?;
        let (a, b) = lines[ti].split_once("-->").unwrap();
        let txt = lines[ti + 1..].join(" ");
        // Strip simple tags like <i>.
        let mut clean = String::new();
        let mut in_tag = false;
        for ch in txt.chars() {
            match ch {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => clean.push(c),
                _ => {}
            }
        }
        cues.push(Cue { start: srt_time(a)?, end: srt_time(b.split_whitespace().next().unwrap_or(""))?, text: clean.trim().to_string(), words: None });
    }
    Ok(cues)
}

pub const CAPTION_KEYS: &[&str] = &[
    "cues", "srt", "y", "size", "font", "color", "highlight", "box", "mode", "max_width", "uppercase", "pop", "note",
];

/// Build caption nodes (global time) for the plan's overlay.
pub fn build(v: &Value, ctx: &BuildCtx, spec_dir: &Path, video_dur: f32) -> Result<Vec<Node>> {
    let m = v.as_object().ok_or_else(|| anyhow!("captions must be an object {{\"cues\": [...]}} or {{\"srt\": \"file.srt\"}}"))?;
    for k in m.keys() {
        if !CAPTION_KEYS.contains(&k.as_str()) {
            bail!("captions: unknown key '{}'{}. Keys: {}", k, crate::spec::suggest(k, CAPTION_KEYS.iter().copied()), CAPTION_KEYS.join(", "));
        }
    }
    let mut cues = match (m.get("cues"), m.get("srt").and_then(|s| s.as_str())) {
        (Some(c), None) => {
            let arr = c.as_array().ok_or_else(|| anyhow!("captions.cues must be an array"))?;
            let mut out = Vec::new();
            for (i, c) in arr.iter().enumerate() {
                let p = format!("captions.cues[{}]", i);
                let o = c.as_object().ok_or_else(|| anyhow!("{} must be an object {{\"start\", \"end\", \"text\"}}", p))?;
                for k in o.keys() {
                    if !["start", "end", "text", "words"].contains(&k.as_str()) {
                        bail!("{}: unknown key '{}' (start, end, text, words)", p, k);
                    }
                }
                let num = |k: &str| o.get(k).and_then(|v| v.as_f64()).map(|v| v as f32).ok_or_else(|| anyhow!("{} needs numeric '{}'", p, k));
                let text = o.get("text").and_then(|t| t.as_str()).ok_or_else(|| anyhow!("{} needs 'text'", p))?.to_string();
                let words = match o.get("words") {
                    None => None,
                    Some(w) => Some(serde_json::from_value::<Vec<f32>>(w.clone()).map_err(|_| anyhow!("{}.words must be an array of start times (one per word)", p))?),
                };
                out.push(Cue { start: num("start")?, end: num("end")?, text, words });
            }
            out
        }
        (None, Some(f)) => {
            let path = if Path::new(f).is_absolute() { f.into() } else { spec_dir.join(f) };
            let txt = std::fs::read_to_string(&path).with_context(|| format!("captions: cannot read {}", path.display()))?;
            parse_srt(&txt).with_context(|| format!("captions: {}", path.display()))?
        }
        (Some(_), Some(_)) => bail!("captions: give either 'cues' or 'srt', not both"),
        (None, None) => bail!("captions: needs 'cues' or 'srt'"),
    };
    cues.retain(|c| !c.text.trim().is_empty());
    let num = |k: &str, d: f32| -> Result<f32> {
        match m.get(k) {
            None => Ok(d),
            Some(v) => v.as_f64().map(|x| x as f32).ok_or_else(|| anyhow!("captions.{} must be a number", k)),
        }
    };
    let s = |k: &str, d: &str| -> String { m.get(k).and_then(|v| v.as_str()).unwrap_or(d).to_string() };
    let u = ctx.unit;
    let size = num("size", 62.0)? * u;
    let y = num("y", 0.78)? * ctx.h;
    let max_w = num("max_width", 0.84)? * ctx.w;
    let font = ctx.fonts.get(&s("font", "accent"))?;
    let color = ctx.color(&s("color", "#FFFFFF"))?;
    let hi = ctx.color(&s("highlight", "accent"))?;
    let box_c = s("box", "#000000@0.55");
    let box_fill = if box_c == "none" { None } else { Some(ctx.color(&box_c)?) };
    let mode = s("mode", "word");
    if !["word", "line"].contains(&mode.as_str()) {
        bail!("captions.mode must be word or line");
    }
    let upper = m.get("uppercase").and_then(|b| b.as_bool()).unwrap_or(false);
    let pop = m.get("pop").and_then(|b| b.as_bool()).unwrap_or(true);
    let space = crate::text::advance(&font, " ", size, 0.0);
    let mut nodes = Vec::new();
    for (ci, cue) in cues.iter().enumerate() {
        let p = format!("captions cue {} ({:.2}s)", ci + 1, cue.start);
        if cue.end <= cue.start {
            bail!("{}: end must be after start", p);
        }
        if cue.start >= video_dur {
            ctx.warn(format!("{} starts after the video ends", p));
            continue;
        }
        let txt = crate::text::sanitize(&font, &cue.text);
        let txt = if upper { txt.to_uppercase() } else { txt };
        crate::layers::text::check_glyphs(&font, &txt, ctx);
        let words: Vec<&str> = txt.split_whitespace().collect();
        // Word start times: given, or spread over the cue by character count.
        let times: Vec<f32> = match &cue.words {
            Some(w) if w.len() == words.len() => w.clone(),
            Some(w) => bail!("{}: 'words' has {} times but the text has {} words", p, w.len(), words.len()),
            None => {
                let total: usize = words.iter().map(|w| w.chars().count() + 1).sum();
                let span = (cue.end - cue.start) * 0.92;
                let mut acc = 0usize;
                words
                    .iter()
                    .map(|w| {
                        let t = cue.start + span * acc as f32 / total.max(1) as f32;
                        acc += w.chars().count() + 1;
                        t
                    })
                    .collect()
            }
        };
        // Wrap into lines.
        let sprites: Vec<_> = words
            .iter()
            .map(|w| {
                let (n, ww, lh) = crate::layers::text::label_sprite(&font, w, size, color, 0.0, false);
                let h = if mode == "word" { Some(crate::layers::text::label_sprite(&font, w, size, hi, 0.0, false).0) } else { None };
                (n, h, ww, lh)
            })
            .collect();
        let mut lines: Vec<Vec<usize>> = vec![vec![]];
        let mut lw = 0.0;
        for (i, s) in sprites.iter().enumerate() {
            let add = if lines.last().unwrap().is_empty() { s.2 } else { space + s.2 };
            if lw + add > max_w && !lines.last().unwrap().is_empty() {
                lines.push(vec![i]);
                lw = s.2;
            } else {
                lines.last_mut().unwrap().push(i);
                lw += add;
            }
        }
        if lines.len() > 2 {
            ctx.warn(format!("{}: {} lines; keep cues to about 6 words so they fit on 1-2 lines", p, lines.len()));
        }
        let lh = sprites.first().map(|s| s.3).unwrap_or(size) * 1.05;
        let total_h = lh * lines.len() as f32;
        let mut kids = Vec::new();
        let mut widest: f32 = 0.0;
        let mut word_nodes = Vec::new();
        for (li, line) in lines.iter().enumerate() {
            let w: f32 = line.iter().map(|&i| sprites[i].2).sum::<f32>() + space * (line.len().saturating_sub(1)) as f32;
            widest = widest.max(w);
            let mut x = -w / 2.0;
            let ly = -total_h / 2.0 + lh * (li as f32 + 0.5);
            for &i in line {
                let (n, h, ww, _) = &sprites[i];
                let cx = x + ww / 2.0;
                let mut nn = Node::sprite(n.clone(), cx, ly);
                if let Some(h) = h {
                    let (t0, t1) = (times[i], times.get(i + 1).copied().unwrap_or(cue.end));
                    // The plain word hides while its highlighted twin is shown (no double image
                    // when the highlight pops bigger).
                    nn.anim.add_keys(Prop::Opacity, &[key(t0 - 0.001, 1.0, Easing::Linear), key(t0, 0.0, Easing::Hold), key(t1 - 0.001, 0.0, Easing::Linear), key(t1, 1.0, Easing::Hold)]);
                    let mut hn = Node::sprite(h.clone(), cx, ly);
                    hn.start = t0;
                    hn.end = t1;
                    if pop {
                        hn.anim.add_keys(Prop::Scale, &[key(t0, 1.1, Easing::Linear), key(t0 + 0.14, 1.0, Easing::EaseOut)]);
                    }
                    word_nodes.push(nn);
                    word_nodes.push(hn);
                } else {
                    word_nodes.push(nn);
                }
                x += ww + space;
            }
        }
        if let Some(bc) = box_fill {
            let (pw, ph) = (widest + size * 0.7, total_h + size * 0.35);
            if let Some(path) = crate::render::rrect_path(-pw / 2.0, -ph / 2.0, pw, ph, size * 0.28) {
                kids.push(Node::new(
                    NodeKind::Shape { paths: vec![path], boil_fps: 0.0, fill: Some(Fill::Solid(bc)), stroke: None, draw_on: false, length: 0.0, even_odd: false },
                    0.0,
                    0.0,
                ));
            }
        }
        kids.extend(word_nodes);
        let mut g = Node::group(ctx.w / 2.0, y, kids);
        g.start = cue.start;
        g.end = cue.end.min(video_dur + 1.0);
        layers::apply_enter(&mut g.anim, "fade", cue.start, 0.1, Easing::EaseOut, u, total_h);
        nodes.push(g);
    }
    Ok(nodes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srt_parses() {
        let c = parse_srt("1\r\n00:00:01,000 --> 00:00:02,500\r\nHello <i>there</i>\r\nfriend\r\n\r\n2\n00:00:03.2 --> 00:00:04,000\nBye\n").unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].text, "Hello there friend");
        assert!((c[0].end - 2.5).abs() < 1e-4);
        assert!((c[1].start - 3.2).abs() < 1e-4);
    }
}
