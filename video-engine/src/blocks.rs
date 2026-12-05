//! Semantic layers ("headline", "bullet_list", "stat_counter", ...) expanded into primitive nodes,
//! styled by the active preset, plus the auto layout that stacks them in a safe area (two columns
//! in landscape when a scene mixes a visual block with text).

use crate::color::Rgba;
use crate::layers::text::{self as lt, label_fit, label_sprite, text_block, Highlight, Split, TextOpts};
use crate::layers::{self, apply_enter, icon_node, shape, shape_node, BuildCtx, EnterSpec};
use crate::render::{Fill, Grow, Node, NodeKind, StrokeStyle};
use crate::spec::LayerSpec;
use crate::text::{self, Align, TextFill};
use crate::timeline::{key, Ambient, Easing, Prop};
use anyhow::{bail, Result};
use std::sync::Arc;

pub struct Block {
    pub node: Node,
    pub w: f32,
    pub h: f32,
    /// Time the block finished its entrance (used to pace the next block).
    pub end: f32,
}

const VISUAL: &[&str] = &["stat_counter", "bar_chart", "line_chart", "pie_chart", "icon", "progress_bar"];

pub fn is_visual(ty: &str) -> bool {
    VISUAL.contains(&ty)
}

/// Accumulates children top to bottom; `finish` recentres them on y = 0.
struct Stack {
    nodes: Vec<Node>,
    y: f32,
    w: f32,
}

impl Stack {
    fn new() -> Stack {
        Stack { nodes: vec![], y: 0.0, w: 0.0 }
    }
    fn push(&mut self, mut n: Node, w: f32, h: f32, gap: f32) {
        if !self.nodes.is_empty() {
            self.y += gap;
        }
        n.base.y += self.y + h / 2.0;
        self.y += h;
        self.w = self.w.max(w);
        self.nodes.push(n);
    }
    fn finish(mut self) -> (Vec<Node>, f32, f32) {
        let h = self.y;
        for n in &mut self.nodes {
            n.base.y -= h / 2.0;
        }
        (self.nodes, self.w, h)
    }
}

fn align(ctx: &BuildCtx) -> Align {
    Align::parse(&ctx.style.typo.align)
}

/// x of an item of width `iw` inside a block of width `bw` under the style's alignment.
fn ax(a: Align, bw: f32, iw: f32) -> f32 {
    match a {
        Align::Left => -bw / 2.0 + iw / 2.0,
        Align::Center => 0.0,
        Align::Right => bw / 2.0 - iw / 2.0,
    }
}

fn enter_at(ctx: &BuildCtx, at: f32) -> Result<EnterSpec> {
    EnterSpec::from_style(ctx.style, at)
}

fn heading_fill(ctx: &BuildCtx, color_override: Option<&str>) -> Result<TextFill> {
    let t = &ctx.style.typo;
    if let Some(c) = color_override {
        return Ok(TextFill::Solid(ctx.color(c)?));
    }
    if !t.heading_fill.is_empty() {
        let cols: Result<Vec<Rgba>> = t.heading_fill.iter().map(|c| ctx.color(c)).collect();
        return Ok(TextFill::Vertical(cols?));
    }
    Ok(TextFill::Solid(ctx.color(&t.heading_color)?))
}

fn heading_opts(ctx: &BuildCtx, size: f32, max_w: f32, color: Option<&str>) -> Result<TextOpts> {
    let t = &ctx.style.typo;
    let mut o = TextOpts::new(ctx.fonts.heading.clone(), size, Rgba::WHITE, max_w);
    o.fill = heading_fill(ctx, color)?;
    o.align = align(ctx);
    o.uppercase = t.heading_upper;
    o.tracking = t.heading_tracking;
    o.line_height = t.line_height;
    o.max_lines = 5;
    o.fit_lines = t.heading_mode == "fit_lines";
    o.line_colors = t.line_colors.iter().map(|c| ctx.color(c)).collect::<Result<_>>()?;
    if let Some(g) = &t.glow {
        o.glow = Some((ctx.color(&g.color)?, g.radius, g.strength));
    }
    if let Some(s) = &t.shadow {
        o.shadow = Some((ctx.color(&s.color)?, s.dx, s.dy, s.blur));
    }
    o.highlight = match t.highlight.as_str() {
        "box" => Highlight::Box,
        "marker" => Highlight::Marker,
        _ => Highlight::None,
    };
    o.highlight_color = ctx.color(&t.highlight_color)?;
    o.split = Split::parse(&ctx.style.motion.split);
    o.markup = markup(ctx)?;
    Ok(o)
}

/// Emphasis colour when the style turns rich-text markup on.
fn markup(ctx: &BuildCtx) -> Result<Option<Rgba>> {
    let t = &ctx.style.typo;
    Ok(if t.markup { Some(ctx.color(&t.emphasis_color)?) } else { None })
}

fn body_opts(ctx: &BuildCtx, size: f32, max_w: f32, color: &str) -> Result<TextOpts> {
    let t = &ctx.style.typo;
    let mut o = TextOpts::new(ctx.fonts.body.clone(), size, ctx.color(color)?, max_w);
    o.align = align(ctx);
    o.tracking = t.body_tracking;
    o.line_height = 1.18;
    o.max_lines = 4;
    // No drop shadow on body copy: at small sizes it reads as blur.
    let _ = t;
    o.markup = markup(ctx)?;
    Ok(o)
}

/// Opacity keyframes that blink a node on and off (cursor).
fn blink(n: &mut Node, from: f32, until: f32) {
    let mut keys = vec![key(from, 1.0, Easing::Hold)];
    let mut t = from;
    let mut on = true;
    while t < until {
        t += 0.45;
        on = !on;
        keys.push(key(t, if on { 1.0 } else { 0.0 }, Easing::Hold));
    }
    n.anim.add_keys(Prop::Opacity, &keys);
}

/// Kicker/eyebrow label above a headline, drawn according to `decor.kicker`.
fn kicker(ctx: &BuildCtx, text: &str, scale: f32, max_w: f32, at: f32) -> Result<(Node, f32, f32)> {
    let st = ctx.style;
    let u = ctx.unit;
    let size = st.typo.kicker_size * u * scale;
    let upper = st.typo.kicker_upper;
    let tr = st.typo.kicker_tracking;
    let kind = st.decor.kicker.as_str();
    let txt = if kind == "prompt" { format!("> {}", text) } else { text.to_string() };
    let (fg, bg) = match kind {
        "pill" => (ctx.color("on_accent")?, Some(ctx.color("accent")?)),
        "box" => (ctx.color("bg")?, Some(ctx.color("text")?)),
        _ => (ctx.color("accent")?, None),
    };
    let (sp, w, h) = label_fit(&ctx.fonts.accent, &txt, size, max_w * 0.9, fg, tr, upper);
    let mut children = Vec::new();
    let (mut bw, mut bh) = (w, h);
    match kind {
        "pill" | "box" => {
            let padx = size * 0.8;
            let pady = size * 0.4;
            bw = w + padx * 2.0;
            bh = h + pady * 2.0;
            let radius = if kind == "pill" { bh / 2.0 } else { 0.0 };
            let polys = vec![shape::Poly { pts: shape::rrect_pts(-bw / 2.0, -bh / 2.0, bw, bh, radius), closed: true }];
            children.push(shape_node(&polys, Some(Fill::Solid(bg.unwrap())), None, st.decor.sketchy, false, ctx));
            children.push(Node::sprite(sp.clone(), 0.0, 0.0));
        }
        "lines" => {
            let lw = 70.0 * u * scale;
            let gap = size * 0.7;
            bw = w + 2.0 * (lw + gap);
            let col = ctx.color("accent")?;
            for side in [-1.0f32, 1.0] {
                let cx = side * (w / 2.0 + gap + lw / 2.0);
                let mut bar = Node::new(NodeKind::Bar { w: lw, h: 2.0 * u, radius: 0.0, fill: Fill::Solid(col), grow: Grow::Center }, cx, 0.0);
                bar.anim.set_track(Prop::Progress, vec![key(at, 0.0, Easing::Linear), key(at + 1.0, 1.0, Easing::EaseInOutSine)]);
                children.push(bar);
            }
            children.push(Node::sprite(sp.clone(), 0.0, 0.0));
        }
        "circled" => {
            let pts = shape::circle_pts(0.0, 0.0, w / 2.0 + size * 0.9, h / 2.0 + size * 0.5, 48);
            let polys = vec![shape::Poly { pts, closed: true }];
            let mut c = shape_node(&polys, None, Some(StrokeStyle { color: ctx.color("accent")?, width: 3.5 * u }), true, true, ctx);
            c.anim.set_track(Prop::Progress, vec![key(at + 0.2, 0.0, Easing::Linear), key(at + 0.9, 1.0, Easing::EaseInOut)]);
            bw = w + size * 2.0;
            bh = h + size * 1.2;
            children.push(Node::sprite(sp.clone(), 0.0, 0.0));
            children.push(c);
        }
        "neon" => {
            let g = Arc::new(lt::halo(&sp, ctx.color("accent")?, 14.0 * u));
            children.push(Node::sprite(g, 0.0, 0.0));
            children.push(Node::sprite(sp.clone(), 0.0, 0.0));
        }
        "prompt" => {
            children.push(Node::sprite(sp.clone(), 0.0, 0.0));
            let (cur, cw, _) = label_sprite(&ctx.fonts.accent, "_", size, fg, 0.0, false);
            let mut c = Node::sprite(cur, w / 2.0 + cw * 0.7, 0.0);
            blink(&mut c, at, ctx.scene_dur + 1.0);
            bw += cw * 1.4;
            children.push(c);
        }
        _ => children.push(Node::sprite(sp.clone(), 0.0, 0.0)),
    }
    let mut n = Node::group(0.0, 0.0, children);
    let e = enter_at(ctx, at)?;
    let kind_e = if e.kind == "typewriter" { "fade".to_string() } else { e.kind.clone() };
    apply_enter(&mut n.anim, &kind_e, at, e.dur, e.ease, u, bh);
    Ok((n, bw, bh))
}

/// Decoration under a headline (`decor.underline`).
fn underline(ctx: &BuildCtx, heading_w: f32, scale: f32, at: f32) -> Result<Option<(Node, f32, f32)>> {
    let u = ctx.unit;
    let st = ctx.style;
    let acc = ctx.color("accent")?;
    Ok(match st.decor.underline.as_str() {
        "bar" => {
            let (w, h) = (120.0 * u * scale, 10.0 * u * scale);
            let mut b = Node::new(NodeKind::Bar { w, h, radius: h / 2.0, fill: Fill::Solid(acc), grow: Grow::Right }, 0.0, 0.0);
            b.anim.set_track(Prop::Progress, vec![key(at, 0.0, Easing::Linear), key(at + 0.6, 1.0, Easing::EaseOut)]);
            Some((b, w, h))
        }
        "rule" => {
            let w = (heading_w * 0.5).max(160.0 * u);
            let h = 2.0 * u;
            let mut b = Node::new(NodeKind::Bar { w, h, radius: 0.0, fill: Fill::Solid(acc), grow: Grow::Center }, 0.0, 0.0);
            b.anim.set_track(Prop::Progress, vec![key(at, 0.0, Easing::Linear), key(at + 1.2, 1.0, Easing::EaseInOutSine)]);
            Some((b, w, h))
        }
        "scribble" => {
            let w = (heading_w * 0.8).max(200.0 * u);
            let h = 26.0 * u;
            let pts: Vec<(f32, f32)> = (0..=30)
                .map(|i| {
                    let t = i as f32 / 30.0;
                    (-w / 2.0 + w * t, (t * std::f32::consts::TAU * 3.0).sin() * h * 0.25 + (t - 0.5) * h * 0.4)
                })
                .collect();
            let polys = vec![shape::Poly { pts, closed: false }];
            let mut n = shape_node(&polys, None, Some(StrokeStyle { color: acc, width: 6.0 * u }), true, true, ctx);
            n.anim.set_track(Prop::Progress, vec![key(at, 0.0, Easing::Linear), key(at + 0.7, 1.0, Easing::EaseInOut)]);
            Some((n, w, h))
        }
        "neon" => {
            let w = (heading_w * 0.7).max(200.0 * u);
            let h = 6.0 * u;
            let mut kids = Vec::new();
            for (k, hh, a) in [(0, h * 4.0, 0.18), (1, h * 2.0, 0.35), (2, h, 1.0)] {
                let _ = k;
                let mut b = Node::new(NodeKind::Bar { w, h: hh, radius: hh / 2.0, fill: Fill::Solid(acc.mul_alpha(a)), grow: Grow::Center }, 0.0, 0.0);
                b.anim.set_track(Prop::Progress, vec![key(at, 0.0, Easing::Linear), key(at + 0.5, 1.0, Easing::EaseOut)]);
                kids.push(b);
            }
            Some((Node::group(0.0, 0.0, kids), w, h * 4.0))
        }
        _ => None,
    })
}

fn size_factor(s: Option<String>) -> f32 {
    match s.as_deref() {
        Some("xl") => 1.22,
        Some("m") => 0.8,
        Some("s") => 0.62,
        _ => 1.0,
    }
}

fn build_headline(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, max_h: f32, scale: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let mut stack = Stack::new();
    let mut t = at;
    let mut end = at;
    if let Some(k) = ls.s("kicker")? {
        let (n, w, h) = kicker(ctx, &k, scale, col_w, t)?;
        let x = ax(a, col_w, w);
        let mut n = n;
        n.base.x = x;
        stack.push(n, w, h, 0.0);
        t += 0.12;
    }
    let size = st.typo.heading_size * u * scale * size_factor(ls.s("size")?);
    let mut o = heading_opts(ctx, size, col_w, ls.s("color")?.as_deref())?;
    if let Some(al) = ls.s("align")? {
        o.align = Align::parse(&al);
    }
    if let Some(sp) = ls.s("animate")? {
        o.split = Split::parse(&sp);
    }
    o.max_h = max_h * 0.62;
    let e = enter_at(ctx, t)?;
    let tb = text_block(&ls.req_s("text")?, &o, &e, ctx);
    end = end.max(tb.end);
    let gap_k = 26.0 * u * scale;
    let mut hn = tb.node;
    hn.base.x = ax(o.align, col_w, tb.w);
    stack.push(hn, tb.w, tb.h, gap_k);
    if let Some((mut n, w, h)) = underline(ctx, tb.w, scale, (tb.end - 0.2).max(t + 0.2))? {
        n.base.x = ax(a, col_w, w);
        stack.push(n, w, h, 30.0 * u * scale);
    }
    if let Some(sub) = ls.s("sub")? {
        let mut bo = body_opts(ctx, st.typo.body_size * u * scale, col_w * 0.95, "muted")?;
        bo.align = o.align;
        bo.max_lines = 3;
        let mut e2 = enter_at(ctx, (tb.end - st.motion.duration * 0.4).max(t + 0.15))?;
        if e2.kind == "typewriter" {
            e2.kind = "fade".into();
        }
        if e2.kind == "slam" {
            e2.kind = "cut".into();
        }
        let sb = text_block(&sub, &bo, &e2, ctx);
        end = end.max(sb.end);
        let mut sn = sb.node;
        sn.base.x = ax(bo.align, col_w, sb.w);
        stack.push(sn, sb.w, sb.h, 34.0 * u * scale);
    }
    let (nodes, w, h) = stack.finish();
    let bw = if a == Align::Center { w } else { col_w };
    Ok(Block { node: Node::group(0.0, 0.0, nodes), w: bw, h, end })
}

fn build_paragraph(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, scale: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let size = st.typo.body_size * ctx.unit * scale * size_factor(ls.s("size")?) * 1.1;
    let mut o = body_opts(ctx, size, col_w, ls.s("color")?.as_deref().unwrap_or("text"))?;
    o.max_lines = 6;
    if let Some(al) = ls.s("align")? {
        o.align = Align::parse(&al);
    }
    let mut e = enter_at(ctx, at)?;
    if e.kind == "typewriter" {
        o.split = Split::Chars;
    } else {
        o.split = Split::Lines;
    }
    let tb = text_block(&ls.req_s("text")?, &o, &e, ctx);
    e.at = at;
    let mut n = tb.node;
    n.base.x = ax(o.align, col_w, tb.w);
    let bw = if o.align == Align::Center { tb.w } else { col_w };
    Ok(Block { node: Node::group(0.0, 0.0, vec![n]), w: bw, h: tb.h, end: tb.end })
}

/// Bullet marker for item `i`, `size` = row text size.
fn marker(ctx: &BuildCtx, i: usize, size: f32, numbered: bool) -> Result<(Node, f32)> {
    let st = ctx.style;
    let u = ctx.unit;
    let acc = ctx.color("accent")?;
    let kind = if numbered && !["dot_num", "square_num", "number"].contains(&st.decor.bullet.as_str()) {
        "dot_num"
    } else {
        st.decor.bullet.as_str()
    };
    let d = size * 0.95;
    Ok(match kind {
        "check" => {
            let disk = shape_node(&[shape::Poly { pts: shape::circle_pts(0.0, 0.0, d / 2.0, d / 2.0, 48), closed: true }], Some(Fill::Solid(acc)), None, st.decor.sketchy, false, ctx);
            let ic = icon_node("check", d * 0.6, ctx.color("on_accent")?, ctx)?;
            (Node::group(0.0, 0.0, vec![disk, ic]), d)
        }
        "dot_num" | "square_num" => {
            let (bg, fg) = if kind == "dot_num" { (acc, ctx.color("on_accent")?) } else { (ctx.color("text")?, ctx.color("bg")?) };
            let pts = if kind == "dot_num" { shape::circle_pts(0.0, 0.0, d / 2.0, d / 2.0, 48) } else { shape::rrect_pts(-d / 2.0, -d / 2.0, d, d, 0.0) };
            let disk = shape_node(&[shape::Poly { pts, closed: true }], Some(Fill::Solid(bg)), None, st.decor.sketchy, false, ctx);
            let (sp, _, _) = label_sprite(&ctx.fonts.heading, &format!("{}", i + 1), d * 0.62, fg, 0.0, false);
            (Node::group(0.0, 0.0, vec![disk, Node::sprite(sp, 0.0, 0.0)]), d)
        }
        "number" => {
            let (sp, w, _) = label_sprite(&ctx.fonts.heading, &format!("{:02}", i + 1), size * 1.1, acc, 0.0, false);
            (Node::sprite(sp, 0.0, 0.0), w)
        }
        "diamond" => {
            let s = d * 0.36;
            let pts = vec![(0.0, -s), (s, 0.0), (0.0, s), (-s, 0.0)];
            (shape_node(&[shape::Poly { pts, closed: true }], None, Some(StrokeStyle { color: acc, width: 2.0 * u }), false, false, ctx), d * 0.8)
        }
        "chevron" => {
            let (sp, w, _) = label_sprite(&ctx.fonts.accent, ">", size, acc, 0.0, false);
            (Node::sprite(sp, 0.0, 0.0), w)
        }
        "triangle" => {
            let r = d * 0.32;
            let pts = vec![(-r * 0.6, -r), (r, 0.0), (-r * 0.6, r)];
            let tri = shape_node(&[shape::Poly { pts: pts.clone(), closed: true }], Some(Fill::Solid(acc)), None, false, false, ctx);
            let glow = shape_node(&[shape::Poly { pts, closed: true }], None, Some(StrokeStyle { color: acc.mul_alpha(0.35), width: 10.0 * u }), false, false, ctx);
            (Node::group(0.0, 0.0, vec![glow, tri]), d * 0.7)
        }
        "checkbox" => {
            let s = d * 0.8;
            let bx = shape_node(&[shape::Poly { pts: shape::rrect_pts(-s / 2.0, -s / 2.0, s, s, 0.0), closed: true }], None, Some(StrokeStyle { color: ctx.color("text")?, width: 3.5 * u }), true, false, ctx);
            let pts = vec![(-s * 0.3, 0.0), (-s * 0.05, s * 0.28), (s * 0.55, -s * 0.5)];
            let ck = shape_node(&[shape::Poly { pts, closed: false }], None, Some(StrokeStyle { color: acc, width: 6.0 * u }), true, true, ctx);
            (Node::group(0.0, 0.0, vec![bx, ck]), s)
        }
        "glass_dot" => {
            let r = d * 0.22;
            let dot = shape_node(&[shape::Poly { pts: shape::circle_pts(0.0, 0.0, r, r, 32), closed: true }], Some(Fill::Solid(acc)), Some(StrokeStyle { color: Rgba::WHITE.with_alpha(0.7), width: 3.0 * u }), false, false, ctx);
            (dot, d * 0.6)
        }
        _ => {
            // dash
            let (w, h) = (d * 0.7, (6.0 * u).max(d * 0.1));
            (Node::new(NodeKind::Bar { w, h, radius: h / 2.0, fill: Fill::Solid(acc), grow: Grow::Right }, 0.0, 0.0), w)
        }
    })
}

fn build_bullets(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, scale: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let items: Vec<String> = ls.get::<Vec<serde_json::Value>>("items")?.unwrap_or_default().iter().map(|v| match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }).collect();
    if items.is_empty() {
        bail!("{}: items must not be empty", ls.path);
    }
    if items.len() > 6 {
        ctx.warn(format!("bullet_list has {} items; more than 5 is hard to read", items.len()));
    }
    let numbered = ls.b("numbered", false)?;
    let mut stack = Stack::new();
    let mut t = at;
    if let Some(title) = ls.s("title")? {
        let mut o = heading_opts(ctx, st.typo.heading_size * u * scale * 0.7, col_w, None)?;
        o.fit_lines = false;
        o.line_colors.clear();
        o.max_lines = 2;
        o.split = Split::Block;
        let mut e = enter_at(ctx, t)?;
        if e.kind == "typewriter" {
            e.kind = "fade".into();
        }
        let tb = text_block(&title, &o, &e, ctx);
        let mut n = tb.node;
        n.base.x = ax(a, col_w, tb.w);
        stack.push(n, tb.w, tb.h, 0.0);
        t += 0.25;
    }
    let size = st.typo.body_size * u * scale * 1.3;
    let row_gap = 30.0 * u * scale;
    let mut rows = Vec::new();
    let mut max_row_w: f32 = 0.0;
    let mut end = t;
    let step = (st.motion.block_stagger * 1.1).max(0.18);
    for (i, it) in items.iter().enumerate() {
        let (m, mw) = marker(ctx, i, size, numbered)?;
        let mgap = size * 0.55;
        let mut o = body_opts(ctx, size, col_w - mw - mgap, "text")?;
        o.align = Align::Left;
        o.max_lines = 2;
        o.shadow = None;
        let rt = t + i as f32 * step;
        let mut e = enter_at(ctx, rt)?;
        if e.kind == "typewriter" {
            o.split = Split::Chars;
        }
        e.at = rt;
        let tb = text_block(it, &o, &EnterSpec { kind: "none".into(), ..e.clone() }, ctx);
        let rw = mw + mgap + tb.w;
        let rh = tb.h.max(mw);
        let mut mnode = m;
        mnode.base.x = -rw / 2.0 + mw / 2.0;
        // Align the marker with the first line when the item wraps.
        let line_h = crate::text::natural_line_h(&ctx.fonts.body, tb.size) * o.line_height;
        mnode.base.y = if tb.h > line_h * 1.3 { -tb.h / 2.0 + line_h / 2.0 } else { 0.0 };
        let mut tnode = tb.node;
        tnode.base.x = -rw / 2.0 + mw + mgap + tb.w / 2.0;
        let kind = if e.kind == "typewriter" { "fade".to_string() } else { e.kind.clone() };
        let mut row = Node::group(0.0, 0.0, vec![mnode, tnode]);
        apply_enter(&mut row.anim, &kind, rt, e.dur, e.ease, u, rh);
        end = end.max(tb.end.max(rt + e.dur));
        max_row_w = max_row_w.max(rw);
        rows.push((row, rw, rh));
    }
    // Rows share a left edge; the list is centred (center styles) or flush left.
    let list_w = if a == Align::Center { max_row_w } else { col_w };
    for (i, (mut row, rw, rh)) in rows.into_iter().enumerate() {
        row.base.x = -list_w / 2.0 + rw / 2.0;
        stack.push(row, list_w, rh, if i == 0 { 34.0 * u * scale } else { row_gap });
    }
    let (nodes, w, h) = stack.finish();
    Ok(Block { node: Node::group(0.0, 0.0, nodes), w: if a == Align::Center { w } else { col_w }, h, end })
}

fn counter_node(ctx: &BuildCtx, size: f32, color: Rgba, from: f64, to: f64, decimals: usize, prefix: &str, suffix: &str, thousands: bool, al: i8) -> (Node, Option<Node>) {
    let cd = layers::counter_data(&ctx.fonts.heading, size, color, "", from, to, decimals, prefix, suffix, thousands, al, false, 0.0);
    let glow = ctx.style.typo.glow.as_ref().map(|g| {
        let gc = ctx.color(&g.color).unwrap_or(color);
        let glyphs = cd.glyphs.iter().map(|(c, sp, w)| (*c, Arc::new(lt::halo(sp, gc, g.radius * ctx.unit)), *w)).collect();
        let gd = crate::render::CounterData { glyphs, digit_w: cd.digit_w, from, to, decimals, prefix: prefix.into(), suffix: suffix.into(), thousands, align: al, timecode: false };
        Node::new(NodeKind::Counter(Arc::new(gd)), 0.0, 0.0)
    });
    (Node::new(NodeKind::Counter(Arc::new(cd)), 0.0, 0.0), glow)
}

fn fmt_width(ctx: &BuildCtx, size: f32, to: f64, decimals: usize, prefix: &str, suffix: &str) -> f32 {
    let f = &ctx.fonts.heading;
    let digits = format!("{:.*}", decimals, to.abs());
    let dw = (0..10).map(|d| crate::text::advance(f, &d.to_string(), size, 0.0)).fold(0.0f32, f32::max);
    let n_digits = digits.chars().filter(|c| c.is_ascii_digit()).count() as f32;
    let commas = if to.abs() >= 10000.0 { ((to.abs().log10().floor() as usize) / 3) as f32 } else { 0.0 };
    n_digits * dw
        + crate::text::advance(f, prefix, size, 0.0)
        + crate::text::advance(f, suffix, size, 0.0)
        + commas * crate::text::advance(f, ",", size, 0.0)
        + if decimals > 0 { crate::text::advance(f, ".", size, 0.0) } else { 0.0 }
}

fn build_stat(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, scale: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let to = ls.get::<f64>("value")?.unwrap();
    let from = ls.get::<f64>("from")?.unwrap_or(0.0);
    let decimals = ls.get::<usize>("decimals")?.unwrap_or(0).min(4);
    let prefix = ls.s("prefix")?.unwrap_or_default();
    let suffix = ls.s("suffix")?.unwrap_or_default();
    let thousands = ls.b("thousands", to.abs() >= 10000.0)?;
    let mut size = st.typo.stat_size * u * scale;
    let maxw = col_w * 0.96;
    let w0 = fmt_width(ctx, size, to, decimals, &prefix, &suffix);
    if w0 > maxw {
        size *= maxw / w0;
    }
    let nw = fmt_width(ctx, size, to, decimals, &prefix, &suffix);
    let color = match st.typo.heading_fill.first() {
        Some(_) if st.typo.heading_fill.len() > 1 => ctx.color(&st.typo.heading_fill[st.typo.heading_fill.len() / 2])?,
        _ => ctx.color("accent")?,
    };
    let al: i8 = if a == Align::Left { -1 } else { 0 };
    let (mut cn, glow) = counter_node(ctx, size, color, from, to, decimals, &prefix, &suffix, thousands, al);
    let cdur = ls.f("count_duration", st.motion.count_duration)?;
    let count_keys = vec![key(at, 0.0, Easing::Linear), key(at + cdur, 1.0, Easing::EaseOut)];
    cn.anim.set_track(Prop::Progress, count_keys.clone());
    let nh = crate::text::natural_line_h(&ctx.fonts.heading, size) * 0.92;
    let mut num_children = Vec::new();
    if let Some(mut g) = glow {
        g.anim.set_track(Prop::Progress, count_keys);
        num_children.push(g);
    }
    num_children.push(cn);
    let mut num = Node::group(if a == Align::Left { -col_w / 2.0 } else { 0.0 }, 0.0, num_children);
    let e = enter_at(ctx, at)?;
    let kind = if e.kind == "typewriter" { "fade".to_string() } else { e.kind.clone() };
    apply_enter(&mut num.anim, &kind, at, e.dur, e.ease, u, nh);
    let mut stack = Stack::new();
    stack.push(num, nw, nh, 0.0);
    let mut end = at + cdur;
    if let Some(label) = ls.s("label")? {
        let mut o = body_opts(ctx, st.typo.body_size * u * scale * 1.05, col_w, "muted")?;
        o.max_lines = 2;
        let mut e2 = enter_at(ctx, at + 0.35)?;
        if e2.kind == "typewriter" {
            o.split = Split::Chars;
            e2.kind = "fade".into();
        }
        if e2.kind == "slam" {
            e2.kind = "cut".into();
        }
        let tb = text_block(&label, &o, &e2, ctx);
        end = end.max(tb.end);
        let mut n = tb.node;
        n.base.x = ax(a, col_w, tb.w);
        stack.push(n, tb.w, tb.h, 14.0 * u * scale);
    }
    let (nodes, w, h) = stack.finish();
    Ok(Block { node: Node::group(0.0, 0.0, nodes), w: if a == Align::Center { w.max(nw) } else { col_w }, h, end })
}

fn build_quote(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, max_h: f32, scale: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let mut stack = Stack::new();
    let qsize = st.typo.heading_size * u * scale * 1.5;
    let qchar = if ctx.fonts.heading.lookup_glyph_index('\u{201C}') != 0 { "\u{201C}" } else { "\"" };
    let (qs, qw, qh) = label_sprite(&ctx.fonts.heading, qchar, qsize, ctx.color("accent")?, 0.0, false);
    let mut qn = Node::sprite(qs, ax(a, col_w, qw), qh * 0.18);
    let e = enter_at(ctx, at)?;
    apply_enter(&mut qn.anim, "pop", at, e.dur, Easing::BackOut, u, qh);
    stack.push(qn, qw, qh * 0.55, 0.0);
    let mut o = heading_opts(ctx, st.typo.heading_size * u * scale * 0.74, col_w, None)?;
    o.fit_lines = false;
    o.line_colors.clear();
    o.max_h = max_h * 0.6;
    o.max_lines = 6;
    if o.split == Split::Block {
        o.split = Split::Lines;
    }
    let tb = text_block(&ls.req_s("text")?, &o, &enter_at(ctx, at + 0.15)?, ctx);
    let mut tn = tb.node;
    tn.base.x = ax(a, col_w, tb.w);
    stack.push(tn, tb.w, tb.h, 10.0 * u * scale);
    let mut end = tb.end;
    if let Some(author) = ls.s("author")? {
        let (sp, w, h) = label_fit(&ctx.fonts.accent, &format!("- {}", author), st.typo.kicker_size * u * scale, col_w, ctx.color("muted")?, st.typo.kicker_tracking, st.typo.kicker_upper);
        let mut n = Node::sprite(sp, ax(a, col_w, w), 0.0);
        apply_enter(&mut n.anim, "fade", tb.end, 0.5, Easing::EaseOut, u, h);
        end = tb.end + 0.5;
        stack.push(n, w, h, 36.0 * u * scale);
    }
    let (nodes, w, h) = stack.finish();
    Ok(Block { node: Node::group(0.0, 0.0, nodes), w: if a == Align::Center { w } else { col_w }, h, end })
}

fn build_cta(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, scale: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let kind = st.decor.button.as_str();
    let size = st.typo.heading_size * u * scale * 0.72;
    let text = ls.req_s("text")?;
    let (fg, fill, stroke): (Rgba, Option<Rgba>, Option<(Rgba, f32)>) = match kind {
        "pill" | "block" => (ctx.color("on_accent")?, Some(ctx.color("accent")?), None),
        "brutal" => (ctx.color("on_accent")?, Some(ctx.color("accent")?), Some((ctx.color("text")?, 6.0 * u))),
        "outline" => (ctx.color("accent")?, None, Some((ctx.color("accent")?, 2.0 * u))),
        "sketch" => (ctx.color("text")?, Some(ctx.color("accent")?.mul_alpha(0.35)), Some((ctx.color("text")?, 4.0 * u))),
        "neon" => (ctx.color("text")?, None, Some((ctx.color("accent")?, 4.0 * u))),
        "inverted" => (ctx.color("bg")?, Some(ctx.color("text")?), None),
        "glass" => (ctx.color("text")?, None, None),
        _ => (ctx.color("accent")?, None, None), // underline
    };
    let with_arrow = matches!(kind, "pill" | "brutal" | "underline" | "block" | "glass");
    let upper = st.typo.heading_upper || kind == "outline";
    let tracking = if kind == "outline" { 0.06 } else { st.typo.heading_tracking.max(0.0) };
    // Fit the whole button (padding + arrow + label) into the column: padding and arrow scale
    // with the type size, so shrinking only the label can leave a button wider than the canvas.
    let label = {
        lt::check_glyphs(&ctx.fonts.heading, &text, ctx);
        let t = text::sanitize(&ctx.fonts.heading, &text);
        if upper { t.to_uppercase() } else { t }
    };
    // Rich text: on a button filled with the emphasis colour, *emphasis* keeps the label colour.
    let (label, attrs) = match markup(ctx)? {
        None => (label, None),
        Some(emph) => {
            let emph = if fill == Some(emph) { fg } else { emph };
            match text::parse_markup(&label, emph, &|c| ctx.color(c)) {
                Ok((t, a)) => (t, Some(a)),
                Err(e) => {
                    ctx.warn(format!("cta markup: {e}; drawn as plain text"));
                    (label, None)
                }
            }
        }
    };
    let label_w = |s: f32| match &attrs {
        None => text::advance(&ctx.fonts.heading, &label, s, tracking),
        Some(a) => text::advance_rich(&ctx.fonts.heading, &label, a, s, tracking),
    };
    let chrome = |s: f32| {
        let arrow = if with_arrow { s * 0.9 } else { 0.0 };
        let padx = match kind {
            "underline" => 0.0,
            "outline" => s * 0.6,
            _ => s * 0.9,
        };
        (arrow, padx)
    };
    let mut size = size;
    let floor = size * 0.3;
    loop {
        let (arrow, padx) = chrome(size);
        if size <= floor || label_w(size) + arrow + padx * 2.0 <= col_w {
            break;
        }
        size *= 0.94;
    }
    // Shrinking is normal (kinetic's base CTA size is 166u); it only matters once the button
    // text is smaller than body copy.
    if size < st.typo.body_size * u * scale {
        ctx.warn(format!("cta text \"{}\" is too long for this style: button text shrunk to {:.0}u, below body size (keep CTAs to 2-4 short words)", text, size / u));
    }
    let (arrow_w, padx) = chrome(size);
    let pady = if kind == "underline" { size * 0.1 } else { size * 0.55 };
    let (sp, tw, th) = lt::label_rich(&ctx.fonts.heading, &label, attrs.as_deref(), size, fg, tracking);
    let content_w = tw + arrow_w;
    let bw = if kind == "block" { col_w } else { content_w + padx * 2.0 };
    let bh = th + pady * 2.0;
    let mut kids = Vec::new();
    let radius = match kind {
        "pill" | "glass" => bh / 2.0,
        "sketch" | "neon" => bh * 0.25,
        _ => 0.0,
    };
    if kind == "brutal" {
        let off = 16.0 * u;
        let pts = shape::rrect_pts(-bw / 2.0 + off, -bh / 2.0 + off, bw, bh, 0.0);
        kids.push(shape_node(&[shape::Poly { pts, closed: true }], Some(Fill::Solid(ctx.color("text")?)), None, false, false, ctx));
    }
    if kind == "glass" {
        kids.push(Node::new(NodeKind::Glass { w: bw, h: bh, radius, tint: Rgba::WHITE.with_alpha(0.16), border: Rgba::WHITE.with_alpha(0.55), blur: st.card.blur * u }, 0.0, 0.0));
    }
    if kind == "neon" {
        let pts = shape::rrect_pts(-bw / 2.0, -bh / 2.0, bw, bh, radius);
        let acc = ctx.color("accent")?;
        for (wd, al) in [(22.0, 0.12), (11.0, 0.3)] {
            kids.push(shape_node(&[shape::Poly { pts: pts.clone(), closed: true }], None, Some(StrokeStyle { color: acc.mul_alpha(al), width: wd * u }), false, false, ctx));
        }
    }
    if fill.is_some() || stroke.is_some() {
        let pts = shape::rrect_pts(-bw / 2.0, -bh / 2.0, bw, bh, radius);
        kids.push(shape_node(
            &[shape::Poly { pts, closed: true }],
            fill.map(Fill::Solid),
            stroke.map(|(c, w)| StrokeStyle { color: c, width: w }),
            st.decor.sketchy,
            false,
            ctx,
        ));
    }
    let tx = -content_w / 2.0 + tw / 2.0;
    if kind == "neon" {
        let g = Arc::new(lt::halo(&sp, ctx.color("accent")?, 12.0 * u));
        kids.push(Node::sprite(g, tx, 0.0));
    }
    kids.push(Node::sprite(sp, tx, 0.0));
    if with_arrow {
        let mut ar = icon_node("arrow", arrow_w * 0.62, fg, ctx)?;
        ar.base.x = content_w / 2.0 - arrow_w * 0.36;
        ar.anim.ambient = Some(Ambient::Float { amp: 0.0, period: 1.0, phase: 0.0 });
        ar.anim.add_keys(Prop::Dx, &[key(at + 0.6, -8.0 * u, Easing::Linear), key(at + 1.0, 6.0 * u, Easing::EaseInOut), key(at + 1.4, 0.0, Easing::EaseInOut)]);
        kids.push(ar);
    }
    if kind == "underline" {
        let mut b = Node::new(NodeKind::Bar { w: content_w, h: 4.0 * u, radius: 2.0 * u, fill: Fill::Solid(ctx.color("accent")?), grow: Grow::Right }, 0.0, th / 2.0 + 8.0 * u);
        b.anim.set_track(Prop::Progress, vec![key(at + 0.3, 0.0, Easing::Linear), key(at + 0.9, 1.0, Easing::EaseOut)]);
        kids.push(b);
    }
    let mut button = Node::group(ax(a, col_w, bw), 0.0, kids);
    let e = enter_at(ctx, at)?;
    let ekind = if e.kind == "typewriter" { "fade".to_string() } else { e.kind.clone() };
    apply_enter(&mut button.anim, &ekind, at, e.dur, e.ease, u, bh);
    if kind != "outline" && kind != "underline" {
        // Gentle pulse once settled; the pulse starts at scale 1 so it never jumps.
        button.anim.ambient = Some(Ambient::Pulse { amount: 0.035, period: 1.1, phase: 0.0 });
    }
    if kind == "inverted" {
        blink_soft(&mut button, at + e.dur + 0.4, ctx.scene_dur + 1.0);
    }
    let mut stack = Stack::new();
    let mut outer = Vec::new();
    if st.decor.cta_confetti {
        let cols: Vec<Rgba> = ["accent", "accent2", "accent3", "text"].iter().map(|c| ctx.color(c)).collect::<Result<_>>()?;
        let ps = layers::particles::Particles {
            kind: layers::particles::PKind::Confetti,
            count: 70,
            area: (-10.0, -10.0, 20.0, 20.0),
            colors: cols,
            size: (14.0 * u, 26.0 * u),
            speed: 1500.0 * u,
            angle: -90.0,
            spread: 300.0,
            seed: ctx.seed.wrapping_add(5),
            twinkle: 0.0,
            burst: true,
            gravity: 1400.0 * u,
            life: 2.2,
            t0: at + e.dur * 0.6,
        };
        outer.push(Node::new(NodeKind::Particles(Arc::new(ps)), ax(a, col_w, bw), 0.0));
    }
    let mut end = at + e.dur;
    let mut first = Node::group(0.0, 0.0, outer);
    first.children.push(button);
    stack.push(first, bw, bh, 0.0);
    if let Some(sub) = ls.s("sub")? {
        let (sp, w, h) = label_fit(&ctx.fonts.accent, &sub, st.typo.body_size * u * scale * 0.95, col_w, ctx.color("muted")?, st.typo.kicker_tracking * 0.5, false);
        let mut n = Node::sprite(sp, ax(a, col_w, w), 0.0);
        apply_enter(&mut n.anim, "fade_up", at + 0.35, 0.5, Easing::EaseOut, u, h);
        end = at + 0.85;
        stack.push(n, w, h, 34.0 * u * scale);
    }
    let (nodes, w, h) = stack.finish();
    Ok(Block { node: Node::group(0.0, 0.0, nodes), w: if a == Align::Center { w } else { col_w }, h, end })
}

fn blink_soft(n: &mut Node, from: f32, until: f32) {
    let mut keys = Vec::new();
    let mut t = from;
    while t < until {
        keys.push(key(t, 1.0, Easing::Hold));
        keys.push(key(t + 0.6, 0.55, Easing::Hold));
        t += 1.0;
    }
    n.anim.add_keys(Prop::Opacity, &keys);
}

/// Chart value label: thousands separators, currency symbols in front ("$1,890"), other units
/// after ("120g", "600ms", "40 %" stays as written).
fn fmt_val(v: f64, decimals: usize, unit: &str) -> String {
    let raw = format!("{:.*}", decimals, v.abs());
    let (int, frac) = raw.split_once('.').map(|(a, b)| (a.to_string(), format!(".{}", b))).unwrap_or((raw.clone(), String::new()));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 && int.len() > 3 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let num = format!("{}{}{}", if v < 0.0 { "-" } else { "" }, grouped, frac);
    let u = unit.trim();
    if matches!(u, "$" | "€" | "£" | "¥" | "₹" | "US$" | "C$" | "A$") {
        format!("{}{}", u, num)
    } else {
        format!("{}{}", num, unit)
    }
}

fn build_chart(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, max_h: f32, scale: f32, at: f32) -> Result<Block> {
    #[derive(serde::Deserialize)]
    struct Bar {
        label: String,
        value: f64,
    }
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let bars: Vec<Bar> = ls.get("bars")?.unwrap_or_default();
    if bars.is_empty() || bars.len() > 8 {
        bail!("{}: bars must have 1..8 entries", ls.path);
    }
    let unit = ls.s("unit")?.unwrap_or_default();
    let decimals = ls.get::<usize>("decimals")?.unwrap_or_else(|| if bars.iter().all(|b| b.value.fract() == 0.0) { 0 } else { 1 });
    let mut stack = Stack::new();
    let t = chart_title(ls, ctx, col_w, scale, at, &mut stack)?;
    let cw = col_w.min(920.0 * u);
    let chart_h = (560.0 * u * scale).min(max_h * 0.55);
    let n = bars.len() as f32;
    let slot = cw / n;
    let bw = slot * 0.62;
    let maxv = bars.iter().map(|b| b.value).fold(0.0f64, f64::max).max(1e-9);
    let lab_size = st.typo.kicker_size * u * scale * 1.05;
    let val_size = st.typo.kicker_size * u * scale * 1.25;
    let val_h = crate::text::natural_line_h(&ctx.fonts.accent, val_size);
    let lab_h = crate::text::natural_line_h(&ctx.fonts.body, lab_size);
    let total_h = val_h + 12.0 * u + chart_h + 16.0 * u + lab_h;
    let base_y = -total_h / 2.0 + val_h + 12.0 * u + chart_h; // baseline relative to chart group centre
    let ease = Easing::parse(&st.motion.easing)?;
    let mut kids = Vec::new();
    let text_c = ctx.color("text")?;
    // Gridlines and baseline.
    for k in 1..=3 {
        let gy = base_y - chart_h * k as f32 / 3.0;
        kids.push(Node::new(NodeKind::Bar { w: cw, h: 1.5 * u, radius: 0.0, fill: Fill::Solid(text_c.mul_alpha(0.10)), grow: Grow::Right }, 0.0, gy));
    }
    let mut base = Node::new(NodeKind::Bar { w: cw, h: 3.0 * u, radius: 0.0, fill: Fill::Solid(text_c.mul_alpha(0.45)), grow: Grow::Right }, 0.0, base_y);
    base.anim.set_track(Prop::Progress, vec![key(t, 0.0, Easing::Linear), key(t + 0.5, 1.0, Easing::EaseOut)]);
    kids.push(base);
    let max_i = bars.iter().enumerate().max_by(|x, y| x.1.value.partial_cmp(&y.1.value).unwrap()).map(|x| x.0).unwrap_or(0);
    let mut end = t;
    let radius = (st.card.radius * u * 0.4).min(bw * 0.3);
    for (i, b) in bars.iter().enumerate() {
        let cx = -cw / 2.0 + slot * (i as f32 + 0.5);
        let bh = (chart_h * (b.value / maxv) as f32).max(4.0 * u);
        let col = if i == max_i { ctx.color("accent")? } else { ctx.color("accent2")? };
        let bt = t + 0.2 + i as f32 * 0.14;
        let grow_d = 0.8;
        let bar_node = if st.decor.sketchy {
            let pts = shape::rrect_pts(-bw / 2.0, -bh, bw, bh, 0.0);
            let s = shape_node(&[shape::Poly { pts, closed: true }], Some(Fill::Solid(col.mul_alpha(0.55))), Some(StrokeStyle { color: text_c, width: 3.5 * u }), true, false, ctx);
            let mut g = Node::group(cx, base_y, vec![s]);
            g.anim.set_track(Prop::ScaleY, vec![key(bt, 0.0, Easing::Linear), key(bt + grow_d, 1.0, ease)]);
            g
        } else {
            let mut bnode = Node::new(NodeKind::Bar { w: bw, h: bh, radius, fill: Fill::Solid(col), grow: Grow::Up }, cx, base_y - bh / 2.0);
            bnode.anim.set_track(Prop::Progress, vec![key(bt, 0.0, Easing::Linear), key(bt + grow_d, 1.0, ease)]);
            bnode
        };
        kids.push(bar_node);
        let (vs, _, _) = label_fit(&ctx.fonts.accent, &fmt_val(b.value, decimals, &unit), val_size, slot * 0.98, text_c, 0.0, false);
        let mut vn = Node::sprite(vs, cx, base_y - bh - 12.0 * u - val_h / 2.0);
        apply_enter(&mut vn.anim, "fade_up", bt + grow_d * 0.7, 0.4, Easing::EaseOut, u * 0.4, val_h);
        kids.push(vn);
        let (ls_, _, _) = label_fit(&ctx.fonts.body, &b.label, lab_size, slot * 0.96, ctx.color("muted")?, 0.0, false);
        let mut ln = Node::sprite(ls_, cx, base_y + 16.0 * u + lab_h / 2.0);
        apply_enter(&mut ln.anim, "fade", bt, 0.4, Easing::EaseOut, u, lab_h);
        kids.push(ln);
        end = end.max(bt + grow_d);
    }
    let chart = Node::group(ax(a, col_w, cw), 0.0, kids);
    stack.push(chart, cw, total_h, 36.0 * u * scale);
    let (nodes, w, h) = stack.finish();
    Ok(Block { node: Node::group(0.0, 0.0, nodes), w: if a == Align::Center { w } else { col_w }, h, end })
}

/// A chart's optional `title` (smaller heading, 2 lines max). Returns when the chart itself starts.
fn chart_title(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, scale: f32, at: f32, stack: &mut Stack) -> Result<f32> {
    let Some(title) = ls.s("title")? else { return Ok(at) };
    let mut o = heading_opts(ctx, ctx.style.typo.heading_size * ctx.unit * scale * 0.56, col_w, None)?;
    o.fit_lines = false;
    o.line_colors.clear();
    o.max_lines = 2;
    o.split = Split::Block;
    let mut e = enter_at(ctx, at)?;
    if e.kind == "typewriter" {
        e.kind = "fade".into();
    }
    let tb = text_block(&title, &o, &e, ctx);
    let mut n = tb.node;
    n.base.x = ax(align(ctx), col_w, tb.w);
    stack.push(n, tb.w, tb.h, 0.0);
    Ok(at + 0.3)
}

/// Series colours in order: accent, accent2, accent3, text.
fn series_color(ctx: &BuildCtx, i: usize, given: Option<&str>) -> Result<Rgba> {
    match given {
        Some(c) => ctx.color(c),
        None => ctx.color(["accent", "accent2", "accent3", "text"][i % 4]),
    }
}

/// A stroke-only (or fill-only) path node from svgpath subpaths, drawn on by `progress`.
fn sub_node(subs: Vec<layers::svgpath::Sub>, fill: Option<Fill>, stroke: Option<StrokeStyle>, draw_on: bool, butt: bool) -> Node {
    let mp = crate::render::MorphPath { b: subs.clone(), a: subs, fill, stroke, even_odd: false, draw_on, dash: None, arrow: 0.0, butt };
    Node::new(NodeKind::Morph(Arc::new(mp)), 0.0, 0.0)
}

fn dot_node(x: f32, y: f32, r: f32, c: Rgba) -> Option<Node> {
    let path = crate::render::rrect_path(-r, -r, 2.0 * r, 2.0 * r, r)?;
    Some(Node::new(NodeKind::Shape { paths: vec![path], boil_fps: 0.0, fill: Some(Fill::Solid(c)), stroke: None, draw_on: false, length: 0.0, even_odd: false }, x, y))
}

/// A legend row of (colour dot, label) items, centred, wrapping onto several rows if needed.
fn legend(ctx: &BuildCtx, items: &[(Rgba, String)], size: f32, max_w: f32, at: f32) -> (Node, f32, f32) {
    let u = ctx.unit;
    let muted = ctx.color("text").unwrap_or(Rgba::WHITE);
    let dot = size * 0.32;
    let gap = size * 1.1;
    let sprites: Vec<_> = items.iter().map(|(c, s)| (*c, label_fit(&ctx.fonts.body, s, size, max_w * 0.9, muted, 0.0, false))).collect();
    let mut rows: Vec<Vec<usize>> = vec![vec![]];
    let mut rw = 0.0;
    for (i, (_, (_, w, _))) in sprites.iter().enumerate() {
        let iw = dot * 2.0 + size * 0.4 + w;
        if rw + iw > max_w && !rows.last().unwrap().is_empty() {
            rows.push(vec![]);
            rw = 0.0;
        }
        rows.last_mut().unwrap().push(i);
        rw += iw + gap;
    }
    let lh = sprites.iter().map(|s| s.1 .2).fold(size, f32::max) * 1.25;
    let mut kids = Vec::new();
    let mut widest: f32 = 0.0;
    for (ri, row) in rows.iter().enumerate() {
        let row_w: f32 = row.iter().map(|&i| dot * 2.0 + size * 0.4 + sprites[i].1 .1).sum::<f32>() + gap * (row.len() as f32 - 1.0);
        widest = widest.max(row_w);
        let mut x = -row_w / 2.0;
        let y = (ri as f32 + 0.5) * lh - lh * rows.len() as f32 / 2.0;
        for &i in row {
            let (c, (sp, w, _)) = &sprites[i];
            let mut parts = Vec::new();
            if let Some(d) = dot_node(x + dot, y, dot, *c) {
                parts.push(d);
            }
            parts.push(Node::sprite(sp.clone(), x + dot * 2.0 + size * 0.4 + w / 2.0, y));
            let mut g = Node::group(0.0, 0.0, parts);
            apply_enter(&mut g.anim, "fade", at + i as f32 * 0.08, 0.4, Easing::EaseOut, u, lh);
            kids.push(g);
            x += dot * 2.0 + size * 0.4 + w + gap;
        }
    }
    (Node::group(0.0, 0.0, kids), widest, lh * rows.len() as f32)
}

/// `line_chart`: one or more series drawn on as lines (smooth by default), with an area fill for a
/// single series, x labels, gridlines with value ticks, and the last value called out.
fn build_line_chart(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, max_h: f32, scale: f32, at: f32) -> Result<Block> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Series {
        #[serde(default)]
        name: Option<String>,
        values: Vec<f64>,
        #[serde(default)]
        color: Option<String>,
    }
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let series: Vec<Series> = match (ls.get::<Vec<Series>>("series")?, ls.get::<Vec<f64>>("values")?) {
        (Some(s), None) => s,
        (None, Some(v)) => vec![Series { name: None, values: v, color: ls.s("color")? }],
        (Some(_), Some(_)) => bail!("{}: give either 'values' (one line) or 'series' (several), not both", ls.path),
        (None, None) => bail!("{}: needs 'values': [..] or 'series': [{{\"name\", \"values\"}}, ..]", ls.path),
    };
    if series.is_empty() || series.len() > 4 {
        bail!("{}: series must have 1..4 entries", ls.path);
    }
    let n = series[0].values.len();
    if !(2..=60).contains(&n) || series.iter().any(|s| s.values.len() != n) {
        bail!("{}: every series needs the same number of values (2..60)", ls.path);
    }
    let labels: Vec<String> = ls.get("labels")?.unwrap_or_default();
    if !labels.is_empty() && labels.len() != n {
        bail!("{}: 'labels' has {} entries but the series have {} values", ls.path, labels.len(), n);
    }
    let unit = ls.s("unit")?.unwrap_or_default();
    let all = series.iter().flat_map(|s| s.values.iter().copied());
    let (dmin, dmax) = all.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let decimals = ls.get::<usize>("decimals")?.unwrap_or_else(|| if series.iter().all(|s| s.values.iter().all(|v| v.fract() == 0.0)) { 0 } else { 1 });
    let lo = ls.get::<f64>("min")?.unwrap_or(dmin.min(0.0));
    let mut hi = ls.get::<f64>("max")?.unwrap_or(dmax);
    if hi <= lo {
        hi = lo + 1.0;
    }
    let smooth = ls.b("smooth", true)?;
    let area = ls.b("area", series.len() == 1)?;

    let mut stack = Stack::new();
    let t = chart_title(ls, ctx, col_w, scale, at, &mut stack)?;
    let text_c = ctx.color("text")?;
    let muted = ctx.color("muted")?;
    let lab_size = st.typo.kicker_size * u * scale * 1.0;
    let tick_size = st.typo.kicker_size * u * scale * 0.85;
    let val_size = st.typo.kicker_size * u * scale * 1.35;
    if series.iter().any(|s| s.name.is_some()) && series.len() > 1 {
        let items: Vec<(Rgba, String)> = series.iter().enumerate().map(|(i, s)| Ok((series_color(ctx, i, s.color.as_deref())?, s.name.clone().unwrap_or_default()))).collect::<Result<_>>()?;
        let (mut ln, lw, lh) = legend(ctx, &items, lab_size, col_w, t);
        ln.base.x = ax(a, col_w, lw);
        stack.push(ln, lw, lh, 24.0 * u * scale);
    }
    let cw = col_w.min(920.0 * u);
    let chart_h = (520.0 * u * scale).min(max_h * 0.5);
    let lab_h = crate::text::natural_line_h(&ctx.fonts.body, lab_size);
    let val_h = crate::text::natural_line_h(&ctx.fonts.accent, val_size);
    let top_pad = val_h + 16.0 * u;
    let total_h = top_pad + chart_h + if labels.is_empty() { 0.0 } else { 16.0 * u + lab_h };
    let base_y = -total_h / 2.0 + top_pad + chart_h;
    // Inset the plot so the end label and first point have room. Several series are labelled
    // directly, to the right of their end points.
    let multi = series.len() > 1;
    let end_w = if multi {
        series.iter().map(|s| crate::text::advance(&ctx.fonts.accent, &fmt_val(s.values[n - 1], decimals, &unit), val_size, 0.0)).fold(0.0f32, f32::max) + 26.0 * u
    } else {
        12.0 * u
    };
    let (px0, px1) = (-cw / 2.0 + 12.0 * u, cw / 2.0 - end_w);
    let xs: Vec<f32> = (0..n).map(|i| px0 + (px1 - px0) * i as f32 / (n - 1) as f32).collect();
    let ymap = |v: f64| base_y - chart_h * ((v - lo) / (hi - lo)) as f32;
    let ease = Easing::parse(&st.motion.easing)?;
    let mut kids = Vec::new();
    for k in 0..=3 {
        let v = lo + (hi - lo) * k as f64 / 3.0;
        let gy = ymap(v);
        let (w_, c_) = if k == 0 && lo == 0.0 { (3.0, text_c.mul_alpha(0.45)) } else { (1.5, text_c.mul_alpha(0.10)) };
        let mut g = Node::new(NodeKind::Bar { w: cw, h: w_ * u, radius: 0.0, fill: Fill::Solid(c_), grow: Grow::Right }, 0.0, gy);
        g.anim.set_track(Prop::Progress, vec![key(t, 0.0, Easing::Linear), key(t + 0.5, 1.0, Easing::EaseOut)]);
        kids.push(g);
        if k > 0 {
            let (sp, w, h) = label_fit(&ctx.fonts.body, &fmt_val(v, decimals, &unit), tick_size, cw * 0.3, muted, 0.0, false);
            let mut tn = Node::sprite(sp, -cw / 2.0 + w / 2.0, gy - h / 2.0 - 4.0 * u);
            apply_enter(&mut tn.anim, "fade", t + 0.2, 0.4, Easing::EaseOut, u, h);
            kids.push(tn);
        }
    }
    if !labels.is_empty() {
        // Thin the labels so they never collide.
        let widest = labels.iter().map(|l| crate::text::advance(&ctx.fonts.body, l, lab_size, 0.0)).fold(0.0f32, f32::max);
        let step = ((widest * 1.3) / ((px1 - px0) / (n - 1) as f32)).ceil().max(1.0) as usize;
        let mut shown: Vec<usize> = (0..n).step_by(step).collect();
        if shown.last() != Some(&(n - 1)) {
            // Always label the last point; drop its neighbour if they'd touch.
            if xs[n - 1] - xs[*shown.last().unwrap()] < widest * 1.3 {
                shown.pop();
            }
            shown.push(n - 1);
        }
        for &i in &shown {
            let l = &labels[i];
            let (sp, w, _) = label_fit(&ctx.fonts.body, l, lab_size, cw * 0.3, muted, 0.0, false);
            let x = xs[i].clamp(-cw / 2.0 + w / 2.0, cw / 2.0 - w / 2.0);
            let mut ln = Node::sprite(sp, x, base_y + 16.0 * u + lab_h / 2.0);
            apply_enter(&mut ln.anim, "fade", t + 0.1 + 0.6 * i as f32 / n as f32, 0.4, Easing::EaseOut, u, lab_h);
            kids.push(ln);
        }
    }
    let draw_d = 1.6;
    let mut end = t;
    let mut ends = Vec::new();
    for (si, s) in series.iter().enumerate() {
        let col = series_color(ctx, si, s.color.as_deref())?;
        let pts: Vec<(f32, f32)> = s.values.iter().enumerate().map(|(i, &v)| (xs[i], ymap(v))).collect();
        let line = if smooth {
            layers::svgpath::through_points(&pts, false)
        } else {
            let mut d = format!("M {} {}", pts[0].0, pts[0].1);
            for p in &pts[1..] {
                d.push_str(&format!(" L {} {}", p.0, p.1));
            }
            layers::svgpath::parse(&d)?
        };
        let t0 = t + 0.3 + si as f32 * 0.35;
        if area {
            let mut sub = line.clone();
            if let Some(first) = sub.first_mut() {
                let (lx, _) = pts[n - 1];
                let fx = pts[0].0;
                let seg = |a: (f32, f32), b: (f32, f32)| [a, b, b];
                let last = first.cubics.last().map(|c| c[2]).unwrap_or(first.start);
                first.cubics.push(seg(last, (lx, base_y)));
                first.cubics.push(seg((lx, base_y), (fx, base_y)));
                first.cubics.push(seg((fx, base_y), first.start));
                first.closed = true;
            }
            let fill = Fill::Linear { x0: 0.0, y0: ymap(hi), x1: 0.0, y1: base_y, stops: vec![(0.0, col.mul_alpha(0.32)), (1.0, col.mul_alpha(0.02))] };
            let mut an = sub_node(sub, Some(fill), None, false, false);
            an.anim.set_track(Prop::Opacity, vec![key(t0 + draw_d * 0.5, 0.0, Easing::Linear), key(t0 + draw_d + 0.3, 1.0, Easing::EaseOut)]);
            kids.push(an);
        }
        let mut ln = sub_node(line, None, Some(StrokeStyle { color: col, width: 7.0 * u * scale }), true, false);
        ln.anim.set_track(Prop::Progress, vec![key(t0, 0.0, Easing::Linear), key(t0 + draw_d, 1.0, ease)]);
        kids.push(ln);
        // End dot and value.
        let (ex, ey) = pts[n - 1];
        let te = t0 + draw_d;
        if let Some(mut d) = dot_node(ex, ey, 11.0 * u * scale, col) {
            apply_enter(&mut d.anim, "pop", te - 0.1, 0.4, Easing::BackOut, u, 22.0 * u);
            kids.push(d);
        }
        let (sp, w, _) = label_fit(&ctx.fonts.accent, &fmt_val(s.values[n - 1], decimals, &unit), val_size, cw * 0.4, if series.len() == 1 { text_c } else { col }, 0.0, false);
        if multi {
            ends.push((ey, sp, ex + 22.0 * u + w / 2.0, te));
        } else {
            ends.push((ey - 22.0 * u - val_h / 2.0, sp, (ex - w / 2.0 + 10.0 * u).min(cw / 2.0 - w / 2.0), te));
        }
        end = end.max(te + 0.4);
    }
    // End values: keep them from overlapping (several series often end close together).
    ends.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    let min_gap = val_h * 0.95;
    for i in 1..ends.len() {
        if ends[i].0 - ends[i - 1].0 < min_gap {
            ends[i].0 = ends[i - 1].0 + min_gap;
        }
    }
    for (y, sp, x, te) in ends {
        let mut vn = Node::sprite(sp, x, y);
        apply_enter(&mut vn.anim, "fade_up", te, 0.4, Easing::EaseOut, u * 0.4, val_h);
        kids.push(vn);
    }
    let chart = Node::group(ax(a, col_w, cw), 0.0, kids);
    stack.push(chart, cw, total_h, 30.0 * u * scale);
    let (nodes, w, h) = stack.finish();
    Ok(Block { node: Node::group(0.0, 0.0, nodes), w: if a == Align::Center { w } else { col_w }, h, end })
}

/// `pie_chart`: slices sweep in clockwise from 12 o'clock as thick arcs (a donut by default), with a
/// centre label and a legend with percentages.
fn build_pie_chart(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, max_h: f32, scale: f32, at: f32) -> Result<Block> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Slice {
        label: String,
        value: f64,
        #[serde(default)]
        color: Option<String>,
    }
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let slices: Vec<Slice> = ls.get("slices")?.unwrap_or_default();
    if slices.is_empty() || slices.len() > 8 {
        bail!("{}: slices must have 1..8 entries", ls.path);
    }
    if slices.iter().any(|s| s.value < 0.0) {
        bail!("{}: slice values must be >= 0", ls.path);
    }
    let total: f64 = slices.iter().map(|s| s.value).sum();
    if total <= 0.0 {
        bail!("{}: slice values add up to 0", ls.path);
    }
    let hole = match ls.obj.get("donut") {
        None | Some(serde_json::Value::Bool(true)) => 0.58,
        Some(serde_json::Value::Bool(false)) => 0.0,
        Some(v) => v.as_f64().map(|x| x as f32).filter(|x| (0.0..0.9).contains(x)).ok_or_else(|| anyhow::anyhow!("{}: donut must be true/false or a hole size 0..0.9", ls.path))?,
    };
    let unit = ls.s("unit")?.unwrap_or_default();
    let decimals = ls.get::<usize>("decimals")?.unwrap_or(0);
    let show_values = ls.s("show")?.as_deref() == Some("value");

    let mut stack = Stack::new();
    let t = chart_title(ls, ctx, col_w, scale, at, &mut stack)?;
    let text_c = ctx.color("text")?;
    let lab_size = st.typo.kicker_size * u * scale * 1.1;
    let r = (300.0 * u * scale).min(max_h * 0.26).min(col_w * 0.4);
    let (mid, width) = (r * (1.0 + hole) / 2.0, r * (1.0 - hole));
    let gap = if slices.len() > 1 { (5.0 * u / mid).min(0.05) } else { 0.0 };
    let sweep_d = 1.4;
    let mut kids = Vec::new();
    // Faint track under the slices.
    if hole > 0.0 {
        let ring = layers::svgpath::arc(0.0, 0.0, mid, 0.0, std::f32::consts::TAU);
        let mut tn = sub_node(vec![ring], None, Some(StrokeStyle { color: text_c.mul_alpha(0.08), width }), false, true);
        apply_enter(&mut tn.anim, "fade", t, 0.4, Easing::EaseOut, u, r);
        kids.push(tn);
    }
    let mut acc = 0.0f64;
    let mut items = Vec::new();
    let start = -std::f32::consts::FRAC_PI_2;
    let biggest = slices.iter().enumerate().max_by(|x, y| x.1.value.partial_cmp(&y.1.value).unwrap()).map(|x| x.0).unwrap_or(0);
    for (i, sl) in slices.iter().enumerate() {
        let f0 = (acc / total) as f32;
        acc += sl.value;
        let f1 = (acc / total) as f32;
        let col = series_color(ctx, i, sl.color.as_deref())?;
        items.push((col, format!("{}  {}", sl.label, if show_values { fmt_val(sl.value, decimals, &unit) } else { format!("{:.*}%", decimals, sl.value / total * 100.0) })));
        let (a0, a1) = (start + f0 * std::f32::consts::TAU + gap / 2.0, start + f1 * std::f32::consts::TAU - gap / 2.0);
        if a1 <= a0 {
            continue;
        }
        let mut sn = sub_node(vec![layers::svgpath::arc(0.0, 0.0, mid, a0, a1)], None, Some(StrokeStyle { color: col, width }), true, true);
        let (t0, t1) = (t + 0.2 + sweep_d * f0, t + 0.2 + sweep_d * f1);
        sn.anim.set_track(Prop::Progress, vec![key(t0, 0.0, Easing::Linear), key(t1.max(t0 + 0.05), 1.0, Easing::Linear)]);
        kids.push(sn);
    }
    let te = t + 0.2 + sweep_d;
    if hole > 0.3 {
        // Centre: the given text, or the biggest slice's share.
        let (big, small) = match ls.s("center")? {
            Some(c) => (c, None),
            None => (format!("{:.*}%", decimals, slices[biggest].value / total * 100.0), Some(slices[biggest].label.clone())),
        };
        let inner = r * hole * 1.6;
        let (bs, _, bh) = label_fit(&ctx.fonts.heading, &big, st.typo.heading_size * u * scale * 0.75, inner, text_c, 0.0, false);
        let mut parts = vec![];
        let small_h = st.typo.kicker_size * u * scale * 1.2;
        let off = if small.is_some() { small_h * 0.6 } else { 0.0 };
        parts.push(Node::sprite(bs, 0.0, -off));
        if let Some(sm) = small {
            let (ss, _, _) = label_fit(&ctx.fonts.body, &sm, st.typo.kicker_size * u * scale, inner, ctx.color("muted")?, 0.0, false);
            parts.push(Node::sprite(ss, 0.0, bh / 2.0 + small_h * 0.3));
        }
        let mut cn = Node::group(0.0, 0.0, parts);
        apply_enter(&mut cn.anim, "pop", te - 0.2, 0.5, Easing::BackOut, u, bh);
        kids.push(cn);
    }
    let pie = Node::group(ax(a, col_w, 2.0 * r), 0.0, kids);
    stack.push(pie, 2.0 * r, 2.0 * r, 30.0 * u * scale);
    let (mut lg, lw, lh) = legend(ctx, &items, lab_size, col_w, t + 0.4);
    lg.base.x = ax(a, col_w, lw);
    stack.push(lg, lw, lh, 40.0 * u * scale);
    let (nodes, w, h) = stack.finish();
    Ok(Block { node: Node::group(0.0, 0.0, nodes), w: if a == Align::Center { w } else { col_w }, h, end: te + 0.5 })
}

fn build_progress(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, scale: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let value = ls.f("value", 0.5)?.clamp(0.0, 1.0);
    let w = match ls.get::<f32>("w")? {
        Some(w) => (w * u).min(col_w),
        None => col_w.min(900.0 * u),
    };
    let bh = 30.0 * u * scale;
    let fill_c = ctx.color(&ls.s("color")?.unwrap_or_else(|| "accent".into()))?;
    let track_c = ctx.color("text")?.mul_alpha(0.14);
    let radius = if st.card.radius > 6.0 { bh / 2.0 } else { 0.0 };
    let dur = 1.4;
    let ease = Easing::parse(&st.motion.easing)?;
    let mut kids = Vec::new();
    let size = st.typo.body_size * u * scale * 1.05;
    let mut label_h: f32 = 0.0;
    let pct_size = size * 1.3;
    let pct = layers::counter_data(&ctx.fonts.heading, pct_size, fill_c, "%", 0.0, (value * 100.0) as f64, 0, "", "%", false, 1, false, 0.0);
    let pct_w = crate::text::advance(&ctx.fonts.heading, "100%", pct_size, 0.0);
    let pct_h = crate::text::natural_line_h(&ctx.fonts.heading, pct_size);
    if let Some(label) = ls.s("label")? {
        let mut o = body_opts(ctx, size, w - pct_w - 20.0 * u, "text")?;
        o.align = Align::Left;
        o.max_lines = 2;
        o.shadow = None;
        let tb = text_block(&label, &o, &EnterSpec { kind: "none".into(), ..enter_at(ctx, at)? }, ctx);
        label_h = tb.h;
        let mut n = tb.node;
        n.base.x = -w / 2.0 + tb.w / 2.0;
        n.base.y = -bh / 2.0 - 18.0 * u - tb.h.max(pct_h) / 2.0;
        kids.push(n);
    }
    let row_h = label_h.max(pct_h);
    let mut pn = Node::new(NodeKind::Counter(Arc::new(pct)), w / 2.0, -bh / 2.0 - 18.0 * u - row_h / 2.0);
    pn.anim.set_track(Prop::Progress, vec![key(at + 0.2, 0.0, Easing::Linear), key(at + 0.2 + dur, 1.0, ease)]);
    kids.push(pn);
    let polys = vec![shape::Poly { pts: shape::rrect_pts(-w / 2.0, -bh / 2.0, w, bh, radius), closed: true }];
    kids.push(shape_node(&polys, Some(Fill::Solid(track_c)), if st.decor.sketchy { Some(StrokeStyle { color: ctx.color("text")?, width: 3.0 * u }) } else { None }, st.decor.sketchy, false, ctx));
    let mut f = Node::new(NodeKind::Bar { w, h: bh, radius, fill: Fill::Solid(fill_c), grow: Grow::Right }, 0.0, 0.0);
    f.anim.set_track(Prop::Progress, vec![key(at + 0.2, 0.0, Easing::Linear), key(at + 0.2 + dur, value, ease)]);
    kids.push(f);
    let total_h = row_h + 18.0 * u + bh;
    for k in kids.iter_mut() {
        k.base.y += total_h / 2.0 - bh / 2.0;
    }
    let mut g = Node::group(ax(a, col_w, w), 0.0, kids);
    let e = enter_at(ctx, at)?;
    let ekind = if e.kind == "typewriter" { "fade".to_string() } else { e.kind.clone() };
    apply_enter(&mut g.anim, &ekind, at, e.dur, e.ease, u, total_h);
    Ok(Block { node: Node::group(0.0, 0.0, vec![g]), w: if a == Align::Center { w } else { col_w }, h: total_h, end: at + 0.2 + dur })
}

fn build_icon(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, scale: f32, at: f32) -> Result<Block> {
    let u = ctx.unit;
    let a = align(ctx);
    let size = ls.f("size", 200.0)? * u * scale;
    let color = ctx.color(&ls.s("color")?.unwrap_or_else(|| "accent".into()))?;
    let mut kids = Vec::new();
    let with_badge = ls.b("badge", true)?;
    let box_w = if with_badge { size * 1.55 } else { size };
    if with_badge {
        let r = box_w / 2.0;
        let bg = color.mul_alpha(0.14);
        kids.push(shape_node(&[shape::Poly { pts: shape::circle_pts(0.0, 0.0, r, r, 96), closed: true }], Some(Fill::Solid(bg)), None, ctx.style.decor.sketchy, false, ctx));
    }
    let name = ls.req_s("name")?;
    kids.push(icon_node(&name, size, color, ctx)?);
    let mut g = Node::group(ax(a, col_w, box_w), 0.0, kids);
    let e = enter_at(ctx, at)?;
    let kind = match e.kind.as_str() {
        "typewriter" | "fade_up" | "rise" => "pop",
        k => k,
    };
    apply_enter(&mut g.anim, kind, at, e.dur.max(0.5), if kind == "pop" { Easing::BackOut } else { e.ease }, u, box_w);
    if let Some(amb) = layers::ambient(&ctx.style.motion.ambient, u, 0.3) {
        g.anim.ambient = Some(amb);
    }
    Ok(Block { node: Node::group(0.0, 0.0, vec![g]), w: if a == Align::Center { box_w } else { col_w }, h: box_w, end: at + e.dur })
}

fn build_badge(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, scale: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let u = ctx.unit;
    let a = align(ctx);
    let size = st.typo.kicker_size * u * scale * 1.1;
    let bgc = ctx.color(&ls.s("color")?.unwrap_or_else(|| "accent".into()))?;
    let fg = if bgc.contrast(ctx.color("on_accent")?) >= 3.0 { ctx.color("on_accent")? } else { ctx.color("text")? };
    let (sp, w, h) = label_fit(&ctx.fonts.accent, &ls.req_s("text")?, size, col_w * 0.8, fg, st.typo.kicker_tracking, true);
    let (bw, bh) = (w + size * 1.6, h + size * 0.8);
    let radius = if st.card.radius > 6.0 { bh / 2.0 } else { 0.0 };
    let bg = shape_node(&[shape::Poly { pts: shape::rrect_pts(-bw / 2.0, -bh / 2.0, bw, bh, radius), closed: true }], Some(Fill::Solid(bgc)), None, st.decor.sketchy, false, ctx);
    let mut g = Node::group(ax(a, col_w, bw), 0.0, vec![bg, Node::sprite(sp, 0.0, 0.0)]);
    let e = enter_at(ctx, at)?;
    apply_enter(&mut g.anim, if e.kind == "typewriter" { "fade" } else { &e.kind }, at, e.dur, e.ease, u, bh);
    g.base.rotation = if st.name == "brutalist" || st.name == "playful_bouncy" { -3.0 } else { 0.0 };
    Ok(Block { node: Node::group(0.0, 0.0, vec![g]), w: if a == Align::Center { bw } else { col_w }, h: bh, end: at + e.dur })
}

/// Card behind a block (`card.kind`), sized to the block plus padding.
fn wrap_card(mut b: Block, ctx: &BuildCtx, col_w: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let u = ctx.unit;
    let pad = st.card.padding * u;
    let a = align(ctx);
    let cw = if a == Align::Center { b.w + pad * 2.0 } else { col_w };
    let ch = b.h + pad * 2.0;
    let r = st.card.radius * u;
    let mut kids = Vec::new();
    let pts = shape::rrect_pts(-cw / 2.0, -ch / 2.0, cw, ch, r);
    let poly = |p: &Vec<(f32, f32)>| vec![shape::Poly { pts: p.clone(), closed: true }];
    if st.card.shadow {
        // Soft shadow baked as a blurred sprite.
        let blur = 30.0 * u;
        let pad2 = (blur * 2.0) as u32 + 4;
        let (pw, ph) = (cw as u32 + pad2 * 2, ch as u32 + pad2 * 2);
        let mut pm = tiny_skia::Pixmap::new(pw, ph).unwrap();
        if let Some(path) = crate::render::rrect_path(pad2 as f32, pad2 as f32, cw, ch, r) {
            let mut p = tiny_skia::Paint::default();
            p.set_color(Rgba::BLACK.with_alpha(if st.card.kind == "glass" { 0.22 } else { 0.16 }).sk());
            pm.fill_path(&path, &p, tiny_skia::FillRule::Winding, tiny_skia::Transform::identity(), None);
        }
        crate::effects::blur(&mut pm, blur);
        let sp = crate::render::Sprite { soft: true, ox: pw as f32 / 2.0, oy: ph as f32 / 2.0, pix: pm };
        kids.push(Node::sprite(Arc::new(sp), 0.0, 18.0 * u));
    }
    match st.card.kind.as_str() {
        "glass" => kids.push(Node::new(
            NodeKind::Glass { w: cw, h: ch, radius: r, tint: ctx.color(&st.card.color)?, border: ctx.color(&st.card.border)?, blur: st.card.blur * u },
            0.0,
            0.0,
        )),
        "brutal" => {
            let off = 18.0 * u;
            let sh: Vec<(f32, f32)> = pts.iter().map(|(x, y)| (x + off, y + off)).collect();
            kids.push(shape_node(&poly(&sh), Some(Fill::Solid(ctx.color("text")?)), None, false, false, ctx));
            kids.push(shape_node(&poly(&pts), Some(Fill::Solid(ctx.color(&st.card.color)?)), Some(StrokeStyle { color: ctx.color("text")?, width: st.card.border_width * u }), false, false, ctx));
        }
        "sketch" => kids.push(shape_node(&poly(&pts), Some(Fill::Solid(ctx.color(&st.card.color)?)), Some(StrokeStyle { color: ctx.color(&st.card.border)?, width: st.card.border_width * u }), true, false, ctx)),
        "outline" => {
            kids.push(shape_node(&poly(&pts), None, Some(StrokeStyle { color: ctx.color(&st.card.border)?, width: st.card.border_width * u }), false, true, ctx));
            if let Some(NodeKind::Shape { .. }) = kids.last().map(|k| &k.kind) {
                let last = kids.last_mut().unwrap();
                last.anim.set_track(Prop::Progress, vec![key(at, 0.0, Easing::Linear), key(at + 1.4, 1.0, Easing::EaseInOutSine)]);
            }
        }
        _ => {
            let border = ctx.color(&st.card.border)?;
            let stroke = if border.a > 0.0 { Some(StrokeStyle { color: border, width: st.card.border_width * u }) } else { None };
            kids.push(shape_node(&poly(&pts), Some(Fill::Solid(ctx.color(&st.card.color)?)), stroke, false, false, ctx));
        }
    }
    let mut card = Node::group(0.0, 0.0, kids);
    let e = enter_at(ctx, (at - 0.05).max(0.0))?;
    let k = match e.kind.as_str() {
        "typewriter" | "cut" | "slam" => "cut",
        "pop" | "drop" | "spin" => "pop",
        _ => "fade_up",
    };
    if st.card.kind != "outline" {
        apply_enter(&mut card.anim, k, e.at, e.dur, e.ease, u, ch);
    }
    // Left-aligned content was built for the inner width; it is centred in the card either way.
    let content = std::mem::replace(&mut b.node, Node::group(0.0, 0.0, vec![]));
    b.node = Node::group(0.0, 0.0, vec![card, content]);
    b.w = cw;
    b.h = ch;
    Ok(b)
}

pub fn build_block(ls: &LayerSpec, ctx: &BuildCtx, col_w: f32, max_h: f32, scale: f32, at: f32) -> Result<Block> {
    let st = ctx.style;
    let want_card = st.card.kind != "none" && st.card.apply_to.iter().any(|t| t == &ls.ty) && ls.b("card", true)?;
    let inner_w = if want_card { col_w - st.card.padding * ctx.unit * 2.0 } else { col_w };
    let inner_h = if want_card { max_h - st.card.padding * ctx.unit * 2.0 } else { max_h };
    let mut b = match ls.ty.as_str() {
        "headline" => build_headline(ls, ctx, inner_w, inner_h, scale, at)?,
        "paragraph" => build_paragraph(ls, ctx, inner_w, scale, at)?,
        "bullet_list" => build_bullets(ls, ctx, inner_w, scale, at)?,
        "stat_counter" => build_stat(ls, ctx, inner_w, scale, at)?,
        "quote" => build_quote(ls, ctx, inner_w, inner_h, scale, at)?,
        "cta" => build_cta(ls, ctx, inner_w, scale, at)?,
        "bar_chart" => build_chart(ls, ctx, inner_w, inner_h, scale, at)?,
        "line_chart" => build_line_chart(ls, ctx, inner_w, inner_h, scale, at)?,
        "pie_chart" => build_pie_chart(ls, ctx, inner_w, inner_h, scale, at)?,
        "progress_bar" => build_progress(ls, ctx, inner_w, scale, at)?,
        "icon" => build_icon(ls, ctx, inner_w, scale, at)?,
        "badge" => build_badge(ls, ctx, inner_w, scale, at)?,
        "spacer" => Block { node: Node::group(0.0, 0.0, vec![]), w: 0.0, h: ls.f("size", 60.0)? * ctx.unit * scale, end: at },
        other => bail!("{}: '{}' is not a semantic layer", ls.path, other),
    };
    if want_card {
        b = wrap_card(b, ctx, col_w, at)?;
    }
    Ok(b)
}

// ------------------------------------------------------------------------------------------------
// Auto layout

pub struct Column {
    pub x: f32,
    pub w: f32,
    pub specs: Vec<(usize, LayerSpec)>,
}

/// Lay out the semantic layers of a scene. Returns (layer index, node) pairs so the caller can
/// keep the authored z-order.
pub fn layout_scene(flow: Vec<(usize, LayerSpec)>, ctx: &BuildCtx, valign: &str) -> Result<Vec<(usize, Node)>> {
    if flow.is_empty() {
        return Ok(vec![]);
    }
    let st = ctx.style;
    let u = ctx.unit;
    let x0 = st.layout.margin_x * ctx.w;
    let x1 = ctx.w - x0;
    let y0 = st.layout.margin_top.unwrap_or(st.layout.margin_y) * ctx.h;
    let y1 = ctx.h - st.layout.margin_bottom.unwrap_or(st.layout.margin_y) * ctx.h;
    let avail_w = x1 - x0;
    let avail_h = y1 - y0;
    let has_visual = flow.iter().any(|(_, l)| is_visual(&l.ty));
    let has_text = flow.iter().any(|(_, l)| !is_visual(&l.ty) && l.ty != "spacer");
    let mut columns: Vec<Column> = Vec::new();
    if ctx.landscape() && has_visual && has_text && flow.len() >= 2 {
        let gap = 80.0 * u;
        let lw = avail_w * 0.40;
        let rw = avail_w - lw - gap;
        let (vis, txt): (Vec<_>, Vec<_>) = flow.into_iter().partition(|(_, l)| is_visual(&l.ty));
        columns.push(Column { x: x0 + lw / 2.0, w: lw, specs: vis });
        columns.push(Column { x: x1 - rw / 2.0, w: rw, specs: txt });
    } else {
        let w = if ctx.landscape() { avail_w.min(ctx.w * 0.72) } else { avail_w };
        columns.push(Column { x: ctx.w / 2.0, w, specs: flow });
    }
    // Entry times are shared across columns in authored order.
    let mut order: Vec<usize> = columns.iter().flat_map(|c| c.specs.iter().map(|(i, _)| *i)).collect();
    order.sort();
    let mut out = Vec::new();
    // Build each column, shrinking until it fits.
    let mut ends: std::collections::HashMap<usize, f32> = Default::default();
    // The hook scene starts entering before t=0 so frame 0 already shows the hook.
    // The hook scene starts entering before t=0 so frame 0 already shows most of the hook
    // (slow styles and off-canvas slides would otherwise leave frame 0 empty or clipped).
    let start = if ctx.scene_idx == 0 { st.motion.start - (0.25 + st.motion.duration).max(0.45) } else { st.motion.start };
    for col in &columns {
        let mut scale = 1.0f32;
        let mut built: Vec<(usize, Block)> = Vec::new();
        for attempt in 0..6 {
            built.clear();
            let mut at = start;
            // Each block starts after the previous one in authored order has mostly entered.
            for &idx in &order {
                let in_col = col.specs.iter().find(|(i, _)| *i == idx);
                let explicit = col.specs.iter().chain(columns.iter().flat_map(|c| c.specs.iter())).find(|(i, _)| *i == idx).and_then(|(_, l)| l.get::<f32>("start").ok().flatten());
                let this_at = explicit.unwrap_or(at);
                if let Some((_, ls)) = in_col {
                    let b = build_block(ls, ctx, col.w, avail_h, scale, this_at)?;
                    let dur = (b.end - this_at).clamp(0.0, 1.2);
                    ends.insert(idx, b.end);
                    // Decorative blocks (icon, badge, spacer) enter alongside the next block
                    // instead of delaying it, so a hook headline is never held back.
                    at = if matches!(ls.ty.as_str(), "icon" | "badge" | "spacer") {
                        this_at + 0.08
                    } else {
                        this_at + (dur * 0.55).max(st.motion.block_stagger)
                    };
                    built.push((idx, b));
                } else {
                    // Block in the other column: advance time by its recorded duration if known.
                    let e = ends.get(&idx).copied().unwrap_or(this_at + 0.5);
                    at = this_at + ((e - this_at).clamp(0.0, 1.2) * 0.55).max(st.motion.block_stagger);
                }
            }
            let gap = st.layout.gap * u * scale;
            let total: f32 = built.iter().map(|(_, b)| b.h).sum::<f32>() + gap * (built.len().saturating_sub(1)) as f32;
            if total <= avail_h || attempt == 5 {
                if total > avail_h {
                    ctx.warn(format!("content is taller than the safe area ({:.0} > {:.0} px) even after shrinking", total, avail_h));
                }
                let va = valign;
                let mut y = match va {
                    "top" => y0,
                    "bottom" => y1 - total,
                    _ => y0 + (avail_h - total) / 2.0,
                };
                for (idx, b) in built.drain(..) {
                    let mut n = b.node;
                    n.base.x += col.x;
                    n.base.y += y + b.h / 2.0;
                    y += b.h + gap;
                    out.push((idx, n));
                }
                break;
            }
            scale *= (avail_h / total).max(0.5) * 0.97;
        }
    }
    Ok(out)
}
