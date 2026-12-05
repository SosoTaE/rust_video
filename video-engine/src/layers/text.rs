//! Text blocks: layout + rasterised word/line sprites arranged in a node tree that supports
//! block / line / word / char (typewriter) animation, plus glow, drop shadow and highlight slabs.

use super::{apply_enter, BuildCtx, EnterSpec};
use crate::color::Rgba;
use crate::effects;
use crate::render::{Fill, Grow, Node, NodeKind, Reveal, Sprite};
use crate::text::{self, Align, Layout, TextFill, TextStyle};
use crate::timeline::{key, Easing, Prop};
use fontdue::Font;
use std::sync::Arc;
use tiny_skia::Pixmap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Split {
    Block,
    Lines,
    Words,
    Chars,
}

impl Split {
    pub fn parse(s: &str) -> Split {
        match s {
            "lines" | "line" => Split::Lines,
            "words" | "word" => Split::Words,
            "chars" | "typewriter" | "char" => Split::Chars,
            _ => Split::Block,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Highlight {
    None,
    /// Solid slab behind each line.
    Box,
    /// Highlighter swipe that grows behind each line.
    Marker,
}

#[derive(Clone)]
pub struct TextOpts {
    pub font: Arc<Font>,
    pub size: f32,
    pub fill: TextFill,
    pub align: Align,
    pub max_w: f32,
    pub max_h: f32,
    pub max_lines: usize,
    pub min_size: f32,
    pub uppercase: bool,
    pub tracking: f32,
    pub line_height: f32,
    pub glow: Option<(Rgba, f32, f32)>,
    pub shadow: Option<(Rgba, f32, f32, f32)>,
    pub fit_lines: bool,
    pub line_colors: Vec<Rgba>,
    pub highlight: Highlight,
    pub highlight_color: Rgba,
    pub split: Split,
    /// Rich-text markup (`*emphasis*`, `x^2`, `H_2O`, `{color|text}`): Some(emphasis colour) when on.
    pub markup: Option<Rgba>,
}

impl TextOpts {
    pub fn new(font: Arc<Font>, size: f32, color: Rgba, max_w: f32) -> TextOpts {
        TextOpts {
            font,
            size,
            fill: TextFill::Solid(color),
            align: Align::Center,
            max_w,
            max_h: f32::INFINITY,
            max_lines: 6,
            min_size: size * 0.45,
            uppercase: false,
            tracking: 0.0,
            line_height: 1.1,
            glow: None,
            shadow: None,
            fit_lines: false,
            line_colors: vec![],
            highlight: Highlight::None,
            highlight_color: Rgba::BLACK,
            split: Split::Block,
            markup: None,
        }
    }
    pub fn style(&self) -> TextStyle {
        TextStyle {
            font: self.font.clone(),
            size: self.size,
            tracking: self.tracking,
            line_height: self.line_height,
            uppercase: self.uppercase,
            attrs: None,
        }
    }
}

pub struct TextBlock {
    pub node: Node,
    pub w: f32,
    pub h: f32,
    /// Time at which the last piece finished entering.
    pub end: f32,
    pub size: f32,
}

/// Recoloured, blurred copy of a sprite (glow or shadow).
pub fn halo(sp: &Sprite, color: Rgba, radius: f32) -> Sprite {
    let pad = (radius * 2.0).ceil() as i32 + 2;
    let w = sp.pix.width() as i32 + pad * 2;
    let h = sp.pix.height() as i32 + pad * 2;
    let mut pm = Pixmap::new(w as u32, h as u32).unwrap();
    {
        let src = sp.pix.data();
        let sw = sp.pix.width() as usize;
        let dst = pm.data_mut();
        for y in 0..sp.pix.height() as usize {
            for x in 0..sw {
                let a = src[(y * sw + x) * 4 + 3] as f32 / 255.0 * color.a;
                if a <= 0.0 {
                    continue;
                }
                let o = (((y + pad as usize) * w as usize) + x + pad as usize) * 4;
                dst[o] = (color.r * a * 255.0) as u8;
                dst[o + 1] = (color.g * a * 255.0) as u8;
                dst[o + 2] = (color.b * a * 255.0) as u8;
                dst[o + 3] = (a * 255.0) as u8;
            }
        }
    }
    effects::blur(&mut pm, radius);
    Sprite {
        soft: true,
        pix: pm,
        ox: sp.ox + pad as f32,
        oy: sp.oy + pad as f32,
    }
}

fn word_nodes(sp: Sprite, opts: &TextOpts, x: f32, y: f32, ctx: &BuildCtx) -> Vec<Node> {
    let mut v = Vec::new();
    if let Some((c, dx, dy, blur)) = opts.shadow {
        let s = halo(&sp, c, blur * ctx.unit);
        v.push(Node::sprite(Arc::new(s), x + dx * ctx.unit, y + dy * ctx.unit));
    }
    if let Some((c, r, strength)) = opts.glow {
        let g = Arc::new(halo(&sp, c, r * ctx.unit));
        let mut k = strength;
        while k > 0.01 {
            v.push(Node::sprite(g.clone(), x, y).with_opacity(k.min(1.0)));
            k -= 1.0;
        }
    }
    v.push(Node::sprite(Arc::new(sp), x, y));
    v
}

/// Build a laid-out text block centred on its own origin.
/// Warn about characters the font cannot draw (they render as '?'): emoji, rare symbols.
pub fn check_glyphs(font: &Font, s: &str, ctx: &BuildCtx) {
    let clean = text::sanitize(font, s);
    let missing: String = s.chars().zip(clean.chars()).filter(|(a, b)| *b == '?' && *a != '?').map(|(a, _)| a).collect();
    if !missing.is_empty() {
        ctx.warn(format!("font has no glyph for {:?} in \"{}\" (drawn as '?'); use an icon layer or plain text", missing, s));
    }
}

/// Rich-text attributes of a laid-out line (words joined by single spaces), if the text is rich.
fn line_attrs(style: &TextStyle, line: &text::Line) -> Option<Vec<text::Attr>> {
    style.attrs.as_ref()?;
    let mut v = Vec::new();
    for (i, w) in line.words.iter().enumerate() {
        if i > 0 {
            v.push(text::Attr::default());
        }
        v.extend(text::attrs_at(style, w.start, w.text.chars().count()).unwrap_or_default());
    }
    Some(v)
}

pub fn text_block(text: &str, opts: &TextOpts, enter: &EnterSpec, ctx: &BuildCtx) -> TextBlock {
    let mut style = opts.style();
    let plain;
    let text = match opts.markup {
        None => text,
        Some(emph) => match text::parse_markup(text, emph, &|c| ctx.color(c)) {
            Ok((t, attrs)) => {
                style.attrs = Some(Arc::new(attrs));
                plain = t;
                plain.as_str()
            }
            Err(e) => {
                ctx.warn(format!("text markup: {e}; drawn as plain text"));
                text
            }
        },
    };
    check_glyphs(&opts.font, text, ctx);
    let mut layout: Layout = if opts.fit_lines {
        let mut l = text::fit_lines(&style, text, opts.max_w, opts.size, 11);
        if l.height > opts.max_h {
            let k = opts.max_h / l.height;
            text::scale_layout(&mut l, k);
        }
        l
    } else {
        text::fit(&style, text, opts.max_w, opts.max_h, opts.max_lines, opts.min_size)
    };
    if layout.lines.is_empty() {
        layout.height = 0.0;
    }
    let bw = layout.width;
    let bh = layout.height;
    let mut lines_nodes = Vec::new();
    let mut piece = 0usize;
    let mut end = enter.at;
    let n_lines = layout.lines.len();
    let total_chars: f32 = layout.lines.iter().map(|l| line_text(l).chars().count() as f32).sum();
    for (li, line) in layout.lines.iter().enumerate() {
        let line_style = TextStyle {
            size: line.size,
            ..style.clone()
        };
        let fill = if !opts.line_colors.is_empty() {
            TextFill::Solid(opts.line_colors[li % opts.line_colors.len()])
        } else {
            opts.fill.clone()
        };
        // Line centre relative to block centre.
        let lx = match opts.align {
            Align::Left => -bw / 2.0 + line.width / 2.0,
            Align::Center => 0.0,
            Align::Right => bw / 2.0 - line.width / 2.0,
        };
        let ly = -bh / 2.0 + line.y + line.line_h / 2.0;
        let mut children = Vec::new();
        if opts.highlight != Highlight::None {
            let padx = line.size * 0.18;
            let hw = line.width + padx * 2.0;
            let hh = if opts.highlight == Highlight::Box {
                line.line_h * 0.98
            } else {
                line.line_h * 0.5
            };
            let hy = if opts.highlight == Highlight::Box { 0.0 } else { line.line_h * 0.12 };
            let mut bar = Node::new(
                NodeKind::Bar {
                    w: hw,
                    h: hh,
                    radius: if opts.highlight == Highlight::Marker { hh * 0.2 } else { 0.0 },
                    fill: Fill::Solid(opts.highlight_color),
                    grow: Grow::Right,
                },
                0.0,
                hy,
            );
            // The slab appears with the first piece of its line (word, line or block).
            let t0 = match opts.split {
                Split::Words => enter.at + piece as f32 * enter.stagger,
                Split::Lines => enter.at + li as f32 * enter.stagger,
                Split::Chars => end.max(enter.at),
                Split::Block => enter.at,
            };
            bar.anim.set_track(
                Prop::Progress,
                vec![key(t0, 0.0, Easing::Linear), key(t0 + enter.dur * 0.8, 1.0, Easing::EaseOut)],
            );
            if enter.kind == "cut" || enter.kind == "slam" {
                bar.anim.set_track(Prop::Progress, vec![key(t0, 0.0, Easing::Linear), key(t0 + 0.001, 1.0, Easing::Hold)]);
            }
            children.push(bar);
        }
        let la = line_attrs(&style, line);
        if opts.split == Split::Chars {
            let s = text::raster_rich(&line_style, &line_text(line), la.as_deref(), line.size, line.line_h, &fill);
            let mut nodes = word_nodes(s, opts, 0.0, 0.0, ctx);
            let chars = line_text(line).chars().count() as f32;
            let t0 = end.max(enter.at);
            // typewriter: a fixed time per character, hard edge. write (handwriting): the
            // enter's `dur` shared between lines by character count, feathered edge.
            let (t1, mode) = if enter.kind == "write" {
                (t0 + enter.dur * chars / total_chars.max(1.0), Reveal::Soft)
            } else {
                (t0 + chars * (enter.stagger * 0.5).clamp(0.02, 0.06), Reveal::Hard)
            };
            for n in nodes.iter_mut() {
                if let NodeKind::Sprite { reveal, .. } = &mut n.kind {
                    *reveal = mode;
                }
                n.anim.set_track(Prop::Progress, vec![key(t0, 0.0, Easing::Linear), key(t1, 1.0, Easing::Linear)]);
            }
            children.extend(nodes);
            end = t1;
        } else if opts.split == Split::Words {
            for w in &line.words {
                let wa = text::attrs_at(&style, w.start, w.text.chars().count());
                let s = text::raster_rich(&line_style, &w.text, wa.as_deref(), line.size, line.line_h, &fill);
                let wx = -line.width / 2.0 + w.x + w.w / 2.0;
                let mut g = Node::group(wx, 0.0, word_nodes(s, opts, 0.0, 0.0, ctx));
                let at = enter.at + piece as f32 * enter.stagger;
                apply_enter(&mut g.anim, &enter.kind, at, enter.dur, enter.ease, ctx.unit, line.line_h);
                end = end.max(at + enter.dur);
                piece += 1;
                children.push(g);
            }
        } else {
            // One sprite per line (fewer draw calls), animated per line or as a block.
            let s = text::raster_rich(&line_style, &line_text(line), la.as_deref(), line.size, line.line_h, &fill);
            children.extend(word_nodes(s, opts, 0.0, 0.0, ctx));
        }
        let mut ln = Node::group(lx, ly, children);
        if opts.split == Split::Lines {
            let at = enter.at + li as f32 * enter.stagger;
            apply_enter(&mut ln.anim, &enter.kind, at, enter.dur, enter.ease, ctx.unit, line.line_h);
            end = end.max(at + enter.dur);
        }
        lines_nodes.push(ln);
        let _ = n_lines;
    }
    let mut node = Node::group(0.0, 0.0, lines_nodes);
    if opts.split == Split::Block {
        apply_enter(&mut node.anim, &enter.kind, enter.at, enter.dur, enter.ease, ctx.unit, bh);
        end = enter.at + enter.dur;
    }
    if layout.overflow {
        ctx.warn(format!("text does not fit even at minimum size: \"{}\"", text));
    }
    TextBlock {
        node,
        w: bw,
        h: bh,
        end,
        size: layout.size,
    }
}

fn line_text(line: &text::Line) -> String {
    line.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// Single-line label sprite (no wrapping), e.g. chart labels, badges.
pub fn label_sprite(font: &Arc<Font>, s: &str, size: f32, color: Rgba, tracking: f32, upper: bool) -> (Arc<Sprite>, f32, f32) {
    let st = TextStyle {
        font: font.clone(),
        size,
        tracking,
        line_height: 1.0,
        uppercase: upper,
        attrs: None,
    };
    let t = text::sanitize(font, s);
    let t = if upper { t.to_uppercase() } else { t };
    let lh = text::natural_line_h(font, size);
    let w = text::advance(font, &t, size, tracking);
    let sp = text::raster_run(&st, &t, size, lh, &TextFill::Solid(color));
    (Arc::new(sp), w, lh)
}

/// `label_sprite` for already-prepared text with optional rich-text attributes.
pub fn label_rich(font: &Arc<Font>, t: &str, attrs: Option<&[text::Attr]>, size: f32, color: Rgba, tracking: f32) -> (Arc<Sprite>, f32, f32) {
    let Some(a) = attrs else {
        return label_sprite(font, t, size, color, tracking, false);
    };
    let st = TextStyle { font: font.clone(), size, tracking, line_height: 1.0, uppercase: false, attrs: None };
    let lh = text::natural_line_h(font, size);
    let w = text::advance_rich(font, t, a, size, tracking);
    let sp = text::raster_rich(&st, t, Some(a), size, lh, &TextFill::Solid(color));
    (Arc::new(sp), w, lh)
}

/// Width in pixels of a single-line label, as `label_sprite` would draw it.
pub fn measure(font: &Arc<Font>, s: &str, size: f32) -> f32 {
    text::advance(font, &text::sanitize(font, s), size, 0.0)
}

/// Like `label_sprite` but shrinks the size until the text fits `max_w`.
pub fn label_fit(font: &Arc<Font>, s: &str, size: f32, max_w: f32, color: Rgba, tracking: f32, upper: bool) -> (Arc<Sprite>, f32, f32) {
    let t = text::sanitize(font, s);
    let t = if upper { t.to_uppercase() } else { t };
    let mut px = size;
    while px > size * 0.4 && text::advance(font, &t, px, tracking) > max_w {
        px *= 0.93;
    }
    label_sprite(font, &t, px, color, tracking, false)
}

