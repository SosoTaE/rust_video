//! Text layout and rasterisation: measuring with kerning + tracking, greedy wrapping with line
//! balancing, auto-shrink to fit a box, per-line "fit to width" layout (kinetic type), and
//! rasterising runs into premultiplied RGBA sprites. Everything here runs at compile time, never
//! per frame: frames only blit the cached sprites.

use crate::color::Rgba;
use crate::render::Sprite;
use fontdue::Font;
use std::sync::Arc;
use tiny_skia::Pixmap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Align {
    Left,
    Center,
    Right,
}

impl Align {
    pub fn parse(s: &str) -> Align {
        match s {
            "left" | "start" => Align::Left,
            "right" | "end" => Align::Right,
            _ => Align::Center,
        }
    }
}

#[derive(Clone, Debug)]
pub enum TextFill {
    Solid(Rgba),
    /// Vertical gradient across the line box, top to bottom.
    Vertical(Vec<Rgba>),
}

impl TextFill {
    fn at(&self, t: f32) -> Rgba {
        match self {
            TextFill::Solid(c) => *c,
            TextFill::Vertical(stops) => {
                if stops.len() == 1 {
                    return stops[0];
                }
                let t = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
                let i = (t.floor() as usize).min(stops.len() - 2);
                stops[i].lerp(stops[i + 1], t - i as f32)
            }
        }
    }
}

#[derive(Clone)]
pub struct TextStyle {
    pub font: Arc<Font>,
    pub size: f32,
    /// Extra letter spacing in em.
    pub tracking: f32,
    /// Line height as a multiple of the font's natural line height.
    pub line_height: f32,
    pub uppercase: bool,
}

#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    /// Left edge relative to the line's left edge.
    pub x: f32,
    pub w: f32,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub words: Vec<Word>,
    pub width: f32,
    /// Top of the line box relative to the block top.
    pub y: f32,
    /// Size used for this line (differs per line in fit-lines mode).
    pub size: f32,
    pub line_h: f32,
}

#[derive(Clone, Debug)]
pub struct Layout {
    pub lines: Vec<Line>,
    pub width: f32,
    pub height: f32,
    pub size: f32,
    /// True when the text could not be made to fit even at the minimum size.
    pub overflow: bool,
}

/// Replace characters the font cannot draw with ASCII look-alikes so nothing renders as tofu.
pub fn sanitize(font: &Font, s: &str) -> String {
    s.chars()
        .map(|c| {
            if c == ' ' || c == '\n' || font.lookup_glyph_index(c) != 0 {
                return c;
            }
            match c {
                '\u{2018}' | '\u{2019}' | '\u{2032}' => '\'',
                '\u{201C}' | '\u{201D}' | '\u{2033}' => '"',
                '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
                '\u{2026}' => '.',
                '\u{00A0}' => ' ',
                '\u{2022}' | '\u{00B7}' => '*',
                '\u{2192}' => '>',
                _ => '?',
            }
        })
        .collect()
}

pub fn line_metrics(font: &Font, px: f32) -> (f32, f32) {
    match font.horizontal_line_metrics(px) {
        Some(m) => (m.ascent, m.descent),
        None => (px * 0.8, -px * 0.2),
    }
}

/// Natural line height at `px` (ascent - descent), before the style multiplier.
pub fn natural_line_h(font: &Font, px: f32) -> f32 {
    let (a, d) = line_metrics(font, px);
    a - d
}

pub fn advance(font: &Font, s: &str, px: f32, tracking: f32) -> f32 {
    let mut w = 0.0;
    let mut prev: Option<char> = None;
    let mut n = 0;
    for c in s.chars() {
        if let Some(p) = prev {
            w += font.horizontal_kern(p, c, px).unwrap_or(0.0);
        }
        w += font.metrics(c, px).advance_width;
        prev = Some(c);
        n += 1;
    }
    if n > 1 {
        w += tracking * px * (n - 1) as f32;
    }
    w
}

fn prepare(style: &TextStyle, text: &str) -> String {
    let t = sanitize(&style.font, text);
    if style.uppercase {
        t.to_uppercase()
    } else {
        t
    }
}

/// Greedy wrap of `paragraphs` (split on '\n') at `max_w`.
fn wrap(style: &TextStyle, px: f32, text: &str, max_w: f32) -> Vec<Vec<(String, f32)>> {
    let space = advance(&style.font, " ", px, 0.0) + style.tracking * px;
    let mut lines: Vec<Vec<(String, f32)>> = Vec::new();
    for para in text.split('\n') {
        let mut cur: Vec<(String, f32)> = Vec::new();
        let mut cur_w = 0.0;
        for word in para.split_whitespace() {
            let w = advance(&style.font, word, px, style.tracking);
            let add = if cur.is_empty() { w } else { space + w };
            if !cur.is_empty() && cur_w + add > max_w {
                lines.push(std::mem::take(&mut cur));
                cur_w = w;
                cur.push((word.to_string(), w));
            } else {
                cur_w += add;
                cur.push((word.to_string(), w));
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    lines
}

fn build_layout(style: &TextStyle, px: f32, lines: Vec<Vec<(String, f32)>>) -> Layout {
    let space = advance(&style.font, " ", px, 0.0) + style.tracking * px;
    let lh = natural_line_h(&style.font, px) * style.line_height;
    let mut out = Vec::new();
    let mut maxw: f32 = 0.0;
    for (i, l) in lines.into_iter().enumerate() {
        let mut x = 0.0;
        let mut words = Vec::new();
        for (j, (t, w)) in l.into_iter().enumerate() {
            if j > 0 {
                x += space;
            }
            words.push(Word { text: t, x, w });
            x += w;
        }
        maxw = maxw.max(x);
        out.push(Line {
            words,
            width: x,
            y: i as f32 * lh,
            size: px,
            line_h: lh,
        });
    }
    let n = out.len() as f32;
    Layout {
        lines: out,
        width: maxw,
        height: n * lh,
        size: px,
        overflow: false,
    }
}

/// Wrap at `max_w`, then re-wrap at the narrowest width that keeps the same line count so the
/// lines come out balanced (no single orphan word on the last line).
pub fn layout(style: &TextStyle, text: &str, px: f32, max_w: f32, balance: bool) -> Layout {
    let text = prepare(style, text);
    let lines = wrap(style, px, &text, max_w);
    let n = lines.len();
    if !balance || n < 2 || text.contains('\n') {
        return build_layout(style, px, lines);
    }
    let (mut lo, mut hi) = (max_w * 0.4, max_w);
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        if wrap(style, px, &text, mid).len() <= n {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    build_layout(style, px, wrap(style, px, &text, hi + 0.5))
}

/// Largest size <= style.size (down to `min_size`) at which the text fits `max_w` x `max_h`
/// within `max_lines`, with no single word wider than the box.
pub fn fit(
    style: &TextStyle,
    text: &str,
    max_w: f32,
    max_h: f32,
    max_lines: usize,
    min_size: f32,
) -> Layout {
    let mut px = style.size;
    loop {
        let l = layout(style, text, px, max_w, true);
        let widest = l
            .lines
            .iter()
            .flat_map(|l| l.words.iter())
            .map(|w| w.w)
            .fold(0.0f32, f32::max);
        let ok = widest <= max_w && l.lines.len() <= max_lines.max(1) && l.height <= max_h;
        if ok {
            return l;
        }
        let next = px * 0.93;
        if next < min_size {
            let mut l = l;
            l.overflow = true;
            return l;
        }
        px = next;
    }
}

/// Kinetic-type layout: split into short lines (1-3 words) and size each line so it fills `max_w`
/// (capped at `max_size`). Returns lines stacked top to bottom.
pub fn fit_lines(
    style: &TextStyle,
    text: &str,
    max_w: f32,
    max_size: f32,
    target_chars: usize,
) -> Layout {
    let text = prepare(style, text);
    let words: Vec<&str> = text.split_whitespace().collect();
    // Group words into lines of roughly `target_chars` characters.
    let mut groups: Vec<Vec<&str>> = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    let mut cur_len = 0;
    for w in words {
        let l = w.chars().count();
        if !cur.is_empty() && (cur_len + 1 + l > target_chars || cur.len() >= 3) {
            groups.push(std::mem::take(&mut cur));
            cur_len = 0;
        }
        cur_len += if cur.is_empty() { l } else { l + 1 };
        cur.push(w);
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    // Avoid a lonely short last line by merging it with the previous one when it is tiny.
    if groups.len() >= 2 {
        let last_len: usize = groups.last().unwrap().iter().map(|w| w.len()).sum();
        let prev_cnt = groups[groups.len() - 2].len();
        if last_len <= 3 && prev_cnt < 3 {
            let last = groups.pop().unwrap();
            groups.last_mut().unwrap().extend(last);
        }
    }
    let mut lines = Vec::new();
    let mut y = 0.0;
    let mut maxw: f32 = 0.0;
    let mut min_px = max_size;
    for g in groups {
        let joined = g.join(" ");
        let w1 = advance(&style.font, &joined, 100.0, style.tracking);
        let px = (max_w / w1.max(1.0) * 100.0).min(max_size);
        min_px = min_px.min(px);
        let space = advance(&style.font, " ", px, 0.0) + style.tracking * px;
        let lh = natural_line_h(&style.font, px) * style.line_height;
        let mut x = 0.0;
        let mut ws = Vec::new();
        for (j, w) in g.iter().enumerate() {
            if j > 0 {
                x += space;
            }
            let ww = advance(&style.font, w, px, style.tracking);
            ws.push(Word {
                text: w.to_string(),
                x,
                w: ww,
            });
            x += ww;
        }
        maxw = maxw.max(x);
        lines.push(Line {
            words: ws,
            width: x,
            y,
            size: px,
            line_h: lh,
        });
        y += lh;
    }
    Layout {
        lines,
        width: maxw,
        height: y,
        size: min_px,
        overflow: false,
    }
}

/// Scale a whole layout (used when a fit-lines block must shrink to fit vertically).
pub fn scale_layout(l: &mut Layout, k: f32) {
    for line in &mut l.lines {
        line.y *= k;
        line.size *= k;
        line.line_h *= k;
        line.width *= k;
        for w in &mut line.words {
            w.x *= k;
            w.w *= k;
        }
    }
    l.width *= k;
    l.height *= k;
    l.size *= k;
}

/// Rasterise one run of text into a sprite anchored at the centre of its box
/// (`w` x `line_h`, baseline placed like the layout's line box).
pub fn raster_run(style: &TextStyle, s: &str, px: f32, line_h: f32, fill: &TextFill) -> Sprite {
    let font = &style.font;
    let w = advance(font, s, px, style.tracking).max(1.0);
    let (asc, desc) = line_metrics(font, px);
    let pad = (px * 0.3).ceil() as i32 + 2;
    let pw = w.ceil() as i32 + pad * 2;
    let ph = line_h.ceil() as i32 + pad * 2;
    let mut pix = Pixmap::new(pw.max(1) as u32, ph.max(1) as u32).unwrap();
    let natural = asc - desc;
    let top = pad as f32 + (line_h - natural) / 2.0;
    let baseline = top + asc;
    let stride = pw as usize;
    let data = pix.data_mut();
    let mut pen = 0.0f32;
    let mut prev: Option<char> = None;
    for c in s.chars() {
        if let Some(p) = prev {
            pen += font.horizontal_kern(p, c, px).unwrap_or(0.0);
        }
        let (m, bmp) = font.rasterize(c, px);
        let gx = (pad as f32 + pen + m.xmin as f32).round() as i32;
        let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
        for row in 0..m.height as i32 {
            let y = gy + row;
            if y < 0 || y >= ph {
                continue;
            }
            let ty = ((y as f32 - top) / natural.max(1.0)).clamp(0.0, 1.0);
            let col = fill.at(ty);
            for cx in 0..m.width as i32 {
                let x = gx + cx;
                if x < 0 || x >= pw {
                    continue;
                }
                let cov = bmp[(row * m.width as i32 + cx) as usize] as f32 / 255.0;
                if cov <= 0.0 {
                    continue;
                }
                let a = cov * col.a;
                let i = (y as usize * stride + x as usize) * 4;
                let old_a = data[i + 3] as f32 / 255.0;
                if a > old_a {
                    data[i] = (col.r * a * 255.0 + 0.5) as u8;
                    data[i + 1] = (col.g * a * 255.0 + 0.5) as u8;
                    data[i + 2] = (col.b * a * 255.0 + 0.5) as u8;
                    data[i + 3] = (a * 255.0 + 0.5) as u8;
                }
            }
        }
        pen += m.advance_width + style.tracking * px;
        prev = Some(c);
    }
    Sprite {
        soft: false,
        ox: pad as f32 + w / 2.0,
        oy: pad as f32 + line_h / 2.0,
        pix,
    }
}
