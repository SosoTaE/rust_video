//! Per-frame compositing. A compiled video is a tree of `Node`s per scene plus style background /
//! overlay nodes. Rendering a frame evaluates each node's animation at time t and draws it into a
//! tiny-skia Pixmap. All geometry, text sprites and textures are prepared at compile time; frame
//! rendering only reads shared data, so frames can be rendered in parallel.

use crate::color::Rgba;
use crate::effects::{self, PostFx};
use crate::layers::particles::Particles;
use crate::layers::pattern::PerspGrid;
use crate::timeline::{Anim, PropState};
use crate::transitions::{self, Transition};
use std::cell::RefCell;
use std::sync::Arc;
use tiny_skia::{
    BlendMode, FillRule, FilterQuality, GradientStop, LinearGradient, Paint, Path, PathBuilder,
    Pattern, Pixmap, PixmapPaint, Point, RadialGradient, Rect, Shader, SpreadMode, Stroke,
    StrokeDash, Transform,
};

pub struct Sprite {
    /// Blurred content (glow, shadow, soft blob): snapping to whole pixels is invisible, so
    /// translation-only draws always take the fast integer blit.
    pub soft: bool,
    pub pix: Pixmap,
    /// Anchor point inside the pixmap (the node position maps here).
    pub ox: f32,
    pub oy: f32,
}

#[derive(Clone, Debug)]
pub enum Fill {
    Solid(Rgba),
    Linear {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        stops: Vec<(f32, Rgba)>,
    },
    Radial {
        cx: f32,
        cy: f32,
        r: f32,
        stops: Vec<(f32, Rgba)>,
    },
}

impl Fill {
    pub fn shader(&self, opacity: f32) -> Shader<'static> {
        let stops = |s: &Vec<(f32, Rgba)>| -> Vec<GradientStop> {
            s.iter()
                .map(|(p, c)| GradientStop::new(*p, c.mul_alpha(opacity).sk()))
                .collect()
        };
        match self {
            Fill::Solid(c) => Shader::SolidColor(c.mul_alpha(opacity).sk()),
            Fill::Linear {
                x0,
                y0,
                x1,
                y1,
                stops: s,
            } => LinearGradient::new(
                Point::from_xy(*x0, *y0),
                Point::from_xy(*x1, *y1),
                stops(s),
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap_or_else(|| Shader::SolidColor(s[0].1.mul_alpha(opacity).sk())),
            Fill::Radial { cx, cy, r, stops: s } => RadialGradient::new(
                Point::from_xy(*cx, *cy),
                Point::from_xy(*cx, *cy),
                *r,
                stops(s),
                SpreadMode::Pad,
                Transform::identity(),
            )
            .unwrap_or_else(|| Shader::SolidColor(s[0].1.mul_alpha(opacity).sk())),
        }
    }
}

#[derive(Clone, Debug)]
pub struct StrokeStyle {
    pub color: Rgba,
    pub width: f32,
}

/// How a sprite is uncovered left to right by its `progress`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Reveal {
    None,
    /// Hard clip at the edge (typewriter).
    Hard,
    /// Feathered edge about half the line height wide (handwriting, chalk).
    Soft,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grow {
    /// Width grows from the left edge with `progress`.
    Right,
    /// Height grows from the bottom edge with `progress`.
    Up,
    /// Width grows from the centre.
    Center,
}

pub struct CounterData {
    /// Sprites for each character used (digits, separators, prefix/suffix chars).
    pub glyphs: Vec<(char, Arc<Sprite>, f32)>,
    pub digit_w: f32,
    pub from: f64,
    pub to: f64,
    pub decimals: usize,
    pub prefix: String,
    pub suffix: String,
    pub thousands: bool,
    /// -1 left, 0 centre, 1 right: where the anchor sits on the string.
    pub align: i8,
    /// Format as a VHS timecode (`to` is ignored; value = node time + from).
    pub timecode: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaskMode {
    Alpha,
    AlphaInverted,
    Luma,
    LumaInverted,
}

/// A group drawn into its own offscreen layer, then composited: true group opacity, blend
/// modes and masks (track mattes).
pub struct Comp {
    pub blend: BlendMode,
    /// Layers whose alpha (or luminance) cuts out the group's content. Drawn in the group's
    /// coordinate system and local time.
    pub mask: Option<Vec<Node>>,
    pub mask_mode: MaskMode,
    /// Drop shadow / glow drawn from the content; the content's own blur comes from the node's
    /// animatable `blur` prop.
    pub filters: Option<Box<Filters>>,
}

/// Layer filters. Radii and offsets are px.
#[derive(Clone, Debug)]
pub struct Filters {
    /// px per blur unit (the node's `blur` prop is in units).
    pub unit: f32,
    pub shadow: Option<Shadow>,
    pub glow: Option<Glow>,
}

#[derive(Clone, Debug)]
pub struct Shadow {
    pub color: Rgba,
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
}

#[derive(Clone, Debug)]
pub struct Glow {
    /// None = glow in the content's own colours.
    pub color: Option<Rgba>,
    pub radius: f32,
    pub strength: f32,
}

/// Maps a group's time to its children's time: (t - offset) * speed, optionally looped.
#[derive(Clone, Copy, Debug)]
pub struct TimeMap {
    pub offset: f32,
    pub speed: f32,
    pub looped: Option<f32>,
}

impl TimeMap {
    pub fn apply(&self, t: f32) -> f32 {
        let lt = (t - self.offset) * self.speed;
        match self.looped {
            Some(l) if l > 0.0 && lt > 0.0 => lt.rem_euclid(l),
            _ => lt,
        }
    }
}

/// A vector path that can morph into a second shape of the same structure.
pub struct MorphPath {
    pub a: Vec<crate::layers::svgpath::Sub>,
    pub b: Vec<crate::layers::svgpath::Sub>,
    pub fill: Option<Fill>,
    pub stroke: Option<StrokeStyle>,
    pub even_odd: bool,
    pub draw_on: bool,
    /// Dash pattern [on, off] in px.
    pub dash: Option<Vec<f32>>,
    /// Arrowhead length in px at the end of the stroke (follows the draw-on tip). 0 = none.
    pub arrow: f32,
    /// Flat stroke ends instead of round (pie/donut slices).
    pub butt: bool,
}

pub enum NodeKind {
    Group,
    Comp(Box<Comp>),
    Morph(Arc<MorphPath>),
    /// Procedural drawing from a Rhai script, evaluated per frame.
    Script(Arc<crate::script::ScriptLayer>),
    /// A video clip streamed from ffmpeg; plays from local time `t0`.
    Video {
        stream: Arc<crate::media::VideoStream>,
        t0: f32,
        fps: f32,
        radius: f32,
    },
    /// Fills the whole canvas (device space). Used for backgrounds.
    FullFill(Fill),
    Shape {
        /// More than one path = hand-drawn "boil": cycle through variants at `boil_fps`.
        paths: Vec<Path>,
        boil_fps: f32,
        fill: Option<Fill>,
        stroke: Option<StrokeStyle>,
        /// Stroke is revealed along its length with `progress`.
        draw_on: bool,
        length: f32,
        even_odd: bool,
    },
    Bar {
        w: f32,
        h: f32,
        radius: f32,
        fill: Fill,
        grow: Grow,
    },
    Sprite {
        sprite: Arc<Sprite>,
        /// Left-to-right reveal with `progress`: typewriter (hard edge) or handwriting (soft edge).
        reveal: Reveal,
        blend: BlendMode,
    },
    Counter(Arc<CounterData>),
    Particles(Arc<Particles>),
    Grid(Arc<PerspGrid>),
    /// A repeating texture tile scrolled at (vx, vy) px/s across the canvas.
    Tiled {
        tile: Arc<Pixmap>,
        vx: f32,
        vy: f32,
        blend: BlendMode,
    },
    /// Frosted glass card: blurs whatever is already drawn beneath it.
    Glass {
        w: f32,
        h: f32,
        radius: f32,
        tint: Rgba,
        border: Rgba,
        blur: f32,
    },
}

pub struct Node {
    pub kind: NodeKind,
    pub base: PropState,
    pub anim: Anim,
    pub start: f32,
    pub end: f32,
    pub children: Vec<Node>,
    /// Children run on their own clock (groups with a delay, speed or loop).
    pub child_time: Option<TimeMap>,
}

impl Node {
    pub fn new(kind: NodeKind, x: f32, y: f32) -> Node {
        Node {
            kind,
            base: PropState {
                x,
                y,
                ..Default::default()
            },
            anim: Anim::default(),
            start: f32::NEG_INFINITY,
            end: f32::INFINITY,
            children: Vec::new(),
            child_time: None,
        }
    }
    pub fn group(x: f32, y: f32, children: Vec<Node>) -> Node {
        let mut n = Node::new(NodeKind::Group, x, y);
        n.children = children;
        n
    }
    pub fn sprite(s: Arc<Sprite>, x: f32, y: f32) -> Node {
        Node::new(
            NodeKind::Sprite {
                sprite: s,
                reveal: Reveal::None,
                blend: BlendMode::SourceOver,
            },
            x,
            y,
        )
    }
    pub fn with_opacity(mut self, o: f32) -> Node {
        self.base.opacity = o;
        self
    }
    /// True if this node draws the same pixels at every time (can be baked once).
    pub fn is_static(&self) -> bool {
        let kind_static = match &self.kind {
            NodeKind::Group | NodeKind::FullFill(_) | NodeKind::Bar { .. } => true,
            NodeKind::Shape {
                paths, draw_on, ..
            } => paths.len() == 1 && !draw_on,
            NodeKind::Comp(c) => c.mask.as_ref().map(|m| m.iter().all(|n| n.is_static())).unwrap_or(true),
            NodeKind::Sprite { reveal, .. } => *reveal == Reveal::None,
            NodeKind::Tiled { vx, vy, .. } => *vx == 0.0 && *vy == 0.0,
            _ => false,
        };
        kind_static
            && self.anim.is_empty()
            && self.start == f32::NEG_INFINITY
            && self.end == f32::INFINITY
            && self.children.iter().all(|c| c.is_static())
    }
}

pub struct Ctx {
    pub w: u32,
    pub h: u32,
}

pub fn rrect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if r < 0.5 {
        return Some(PathBuilder::from_rect(Rect::from_xywh(x, y, w.max(0.01), h.max(0.01))?));
    }
    let k = 0.5523 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// Multiply all four 8-bit channels of a packed pixel by k/256 (two channels per multiply).
#[inline(always)]
fn scale_px(p: u32, k: u32) -> u32 {
    let rb = ((p & 0x00FF00FF) * k >> 8) & 0x00FF00FF;
    let ag = (((p >> 8) & 0x00FF00FF) * k) & 0xFF00FF00;
    rb | ag
}

/// Source-over blit of a premultiplied sprite at integer position with opacity.
/// Division-free: packed-pixel arithmetic, fast paths for transparent and opaque source pixels.
pub fn blit(dst: &mut Pixmap, src: &Pixmap, dx: i32, dy: i32, opacity: f32) {
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    let x0 = dx.max(0);
    let y0 = dy.max(0);
    let x1 = (dx + sw).min(dw);
    let y1 = (dy + sh).min(dh);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let op = (opacity.clamp(0.0, 1.0) * 256.0).round() as u32;
    if op == 0 {
        return;
    }
    let s = src.data();
    let d = dst.data_mut();
    let n = (x1 - x0) as usize;
    for y in y0..y1 {
        let srow = (((y - dy) * sw + (x0 - dx)) * 4) as usize;
        let drow = ((y * dw + x0) * 4) as usize;
        let sr = &s[srow..srow + n * 4];
        let dr = &mut d[drow..drow + n * 4];
        // Pixmap rows are 4-byte aligned; view them as packed u32 pixels.
        let (sp_pre, s32, _) = unsafe { sr.align_to::<u32>() };
        let (dp_pre, d32, _) = unsafe { dr.align_to_mut::<u32>() };
        if !sp_pre.is_empty() || !dp_pre.is_empty() || s32.len() != n || d32.len() != n {
            blit_row_bytes(sr, dr, op);
            continue;
        }
        for (sv, dv) in s32.iter().zip(d32.iter_mut()) {
            let mut sv = u32::from_le(*sv);
            if sv == 0 {
                continue;
            }
            if op < 256 {
                sv = scale_px(sv, op);
            }
            let a = sv >> 24;
            if a == 255 {
                *dv = sv.to_le();
                continue;
            }
            *dv = (sv + scale_px(u32::from_le(*dv), 256 - a)).to_le();
        }
    }
}

fn blit_row_bytes(sr: &[u8], dr: &mut [u8], op: u32) {
    for (sp, dp) in sr.chunks_exact(4).zip(dr.chunks_exact_mut(4)) {
        let mut sv = u32::from_le_bytes([sp[0], sp[1], sp[2], sp[3]]);
        if sv == 0 {
            continue;
        }
        if op < 256 {
            sv = scale_px(sv, op);
        }
        let a = sv >> 24;
        let dv = u32::from_le_bytes([dp[0], dp[1], dp[2], dp[3]]);
        let out = if a == 255 { sv } else { sv + scale_px(dv, 256 - a) };
        dp.copy_from_slice(&out.to_le_bytes());
    }
}

pub(crate) fn draw_sprite(
    pm: &mut Pixmap,
    sp: &Sprite,
    tf: Transform,
    opacity: f32,
    blend: BlendMode,
    reveal: Option<(f32, f32)>,
) {
    let tf = tf.pre_translate(-sp.ox, -sp.oy);
    // reveal = (progress, feather px). The edge runs from 0 to width + feather so the
    // feathered fringe has fully left the text by progress 1.
    if let Some((p, feather)) = reveal {
        let sw = sp.pix.width();
        let edge = (sw as f32 + feather) * p.clamp(0.0, 1.0);
        let w = edge.ceil().min(sw as f32) as u32;
        if w == 0 {
            return;
        }
        if let Some(mut sub) = tiny_skia::IntRect::from_xywh(0, 0, w, sp.pix.height()).and_then(|r| sp.pix.clone_rect(r)) {
            if feather > 0.0 {
                let x0 = (edge - feather).max(0.0).floor() as u32;
                let sw = sub.width() as usize;
                let data = sub.data_mut();
                for row in data.chunks_exact_mut(sw * 4) {
                    for x in x0 as usize..sw {
                        let a = ((edge - (x as f32 + 0.5)) / feather).clamp(0.0, 1.0);
                        let k = (a * a * (3.0 - 2.0 * a) * 256.0) as u32;
                        for c in &mut row[x * 4..x * 4 + 4] {
                            *c = ((*c as u32 * k) >> 8) as u8;
                        }
                    }
                }
            }
            pm.draw_pixmap(
                0,
                0,
                sub.as_ref(),
                &PixmapPaint {
                    opacity,
                    blend_mode: blend,
                    quality: FilterQuality::Bilinear,
                },
                tf,
                None,
            );
        }
        return;
    }
    let big = sp.pix.width() * sp.pix.height() > 250_000;
    let near_int = (tf.tx - tf.tx.round()).abs() < 0.02 && (tf.ty - tf.ty.round()).abs() < 0.02;
    // Note: Transform::is_translate() is false for the identity, so test the matrix directly.
    let translate_only = tf.sx == 1.0 && tf.sy == 1.0 && tf.kx == 0.0 && tf.ky == 0.0;
    if translate_only && blend == BlendMode::SourceOver && (big || near_int || sp.soft) {
        blit(pm, &sp.pix, tf.tx.round() as i32, tf.ty.round() as i32, opacity);
        return;
    }
    pm.draw_pixmap(
        0,
        0,
        sp.pix.as_ref(),
        &PixmapPaint {
            opacity,
            blend_mode: blend,
            quality: FilterQuality::Bilinear,
        },
        tf,
        None,
    );
}

fn fmt_number(v: f64, decimals: usize, thousands: bool) -> String {
    let s = format!("{:.*}", decimals, v.abs());
    let (int, frac) = match s.split_once('.') {
        Some((a, b)) => (a.to_string(), Some(b.to_string())),
        None => (s.clone(), None),
    };
    let int = if thousands && int.len() > 3 {
        let mut out = String::new();
        for (i, c) in int.chars().enumerate() {
            if i > 0 && (int.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(c);
        }
        out
    } else {
        int
    };
    let mut r = if v < 0.0 { "-".to_string() } else { String::new() };
    r += &int;
    if let Some(f) = frac {
        r.push('.');
        r += &f;
    }
    r
}

fn draw_counter(pm: &mut Pixmap, c: &CounterData, tf: Transform, opacity: f32, progress: f32, t: f32) {
    let text = if c.timecode {
        let secs = (t.max(0.0) as f64 + c.from) as u64;
        let fr = ((t.max(0.0) * 30.0) as u64) % 30;
        format!(
            "{:02}:{:02}:{:02}:{:02}",
            secs / 3600,
            (secs / 60) % 60,
            secs % 60,
            fr
        )
    } else {
        let v = c.from + (c.to - c.from) * progress as f64;
        format!(
            "{}{}{}",
            c.prefix,
            fmt_number(v, c.decimals, c.thousands),
            c.suffix
        )
    };
    let n_prefix = c.prefix.chars().count();
    let n_body = text.chars().count() - c.suffix.chars().count();
    let lookup = |ch: char| c.glyphs.iter().find(|g| g.0 == ch);
    let adv = |i: usize, ch: char| -> f32 {
        let is_num_part = c.timecode || (i >= n_prefix && i < n_body);
        if is_num_part && ch.is_ascii_digit() {
            c.digit_w
        } else {
            lookup(ch).map(|g| g.2).unwrap_or(c.digit_w * 0.5)
        }
    };
    let total: f32 = text.chars().enumerate().map(|(i, ch)| adv(i, ch)).sum();
    let mut x = match c.align {
        -1 => 0.0,
        1 => -total,
        _ => -total / 2.0,
    };
    for (i, ch) in text.chars().enumerate() {
        let a = adv(i, ch);
        if let Some((_, sp, _)) = lookup(ch) {
            draw_sprite(
                pm,
                sp,
                tf.pre_translate(x + a / 2.0, 0.0),
                opacity,
                BlendMode::SourceOver,
                None,
            );
        }
        x += a;
    }
}

fn draw_glass(
    pm: &mut Pixmap,
    tf: Transform,
    w: f32,
    h: f32,
    radius: f32,
    tint: Rgba,
    border: Rgba,
    blur: f32,
    opacity: f32,
) {
    let Some(path) = rrect_path(-w / 2.0, -h / 2.0, w, h, radius) else { return };
    let Some(dev) = path.clone().transform(tf) else { return };
    let b = dev.bounds();
    let (cw, ch) = (pm.width() as i32, pm.height() as i32);
    let x0 = (b.left().floor() as i32).clamp(0, cw);
    let y0 = (b.top().floor() as i32).clamp(0, ch);
    let x1 = (b.right().ceil() as i32).clamp(0, cw);
    let y1 = (b.bottom().ceil() as i32).clamp(0, ch);
    if x1 - x0 < 4 || y1 - y0 < 4 {
        return;
    }
    // Downsample the region beneath by `f`, blur it, and use it as the card's fill pattern.
    let f = 6i32;
    let sw = ((x1 - x0) / f).max(1) as u32 + 1;
    let sh = ((y1 - y0) / f).max(1) as u32 + 1;
    let mut small = Pixmap::new(sw, sh).unwrap();
    {
        let src = pm.data();
        let sd = small.data_mut();
        for sy in 0..sh as i32 {
            for sx in 0..sw as i32 {
                let mut acc = [0u32; 4];
                let mut n = 0u32;
                for yy in (y0 + sy * f..(y0 + sy * f + f).min(y1)).step_by(2) {
                    for xx in (x0 + sx * f..(x0 + sx * f + f).min(x1)).step_by(2) {
                        let i = ((yy * cw + xx) * 4) as usize;
                        for c in 0..4 {
                            acc[c] += src[i + c] as u32;
                        }
                        n += 1;
                    }
                }
                if n > 0 {
                    let o = ((sy * sw as i32 + sx) * 4) as usize;
                    for c in 0..4 {
                        sd[o + c] = (acc[c] / n) as u8;
                    }
                }
            }
        }
    }
    effects::blur(&mut small, blur / f as f32);
    let pat_tf = Transform::from_translate(x0 as f32, y0 as f32).pre_scale(f as f32, f as f32);
    let mut paint = Paint::default();
    paint.anti_alias = true;
    paint.shader = Pattern::new(
        small.as_ref(),
        SpreadMode::Pad,
        FilterQuality::Bilinear,
        opacity,
        pat_tf,
    );
    pm.fill_path(&dev, &paint, FillRule::Winding, Transform::identity(), None);
    let mut p2 = Paint::default();
    p2.anti_alias = true;
    // Tint plus a soft top-to-bottom sheen.
    p2.shader = LinearGradient::new(
        Point::from_xy(0.0, -h / 2.0),
        Point::from_xy(0.0, h / 2.0),
        vec![
            GradientStop::new(0.0, tint.mul_alpha(opacity * 1.6).sk()),
            GradientStop::new(1.0, tint.mul_alpha(opacity * 0.7).sk()),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    )
    .unwrap_or(Shader::SolidColor(tint.mul_alpha(opacity).sk()));
    pm.fill_path(&path, &p2, FillRule::Winding, tf, None);
    let mut p3 = Paint::default();
    p3.anti_alias = true;
    p3.set_color(border.mul_alpha(opacity).sk());
    let st = Stroke {
        width: 2.0,
        ..Default::default()
    };
    pm.stroke_path(&path, &p3, &st, tf, None);
}

pub fn render_nodes(pm: &mut Pixmap, nodes: &[Node], t: f32, parent: Transform, parent_op: f32, ctx: &Ctx) {
    for n in nodes {
        if t < n.start || t >= n.end {
            continue;
        }
        let s = n.anim.eval(t, n.base);
        let op = s.opacity * parent_op;
        if op <= 0.003 || s.scale_x.abs() < 1e-4 || s.scale_y.abs() < 1e-4 {
            continue;
        }
        let mut tf = parent.pre_translate(s.x, s.y);
        if s.rotation != 0.0 {
            tf = tf.pre_rotate(s.rotation);
        }
        if s.scale_x != 1.0 || s.scale_y != 1.0 {
            tf = tf.pre_scale(s.scale_x, s.scale_y);
        }
        let op = op.min(1.0);
        let ct = match &n.child_time {
            Some(m) => m.apply(t),
            None => t,
        };
        match &n.kind {
            NodeKind::Group => {}
            NodeKind::Comp(c) => {
                draw_comp(pm, n, c, ct, tf, op, s.blur, ctx);
                continue;
            }
            NodeKind::Morph(m) => draw_morph(pm, m, tf, op, s.morph, s.progress),
            NodeKind::Script(sc) => sc.draw(pm, t, tf, op),
            NodeKind::Video { stream, t0, fps, radius } => {
                let k = stream.index_for(((t - t0) * fps + 1e-3).floor() as i64);
                let (w, h) = stream.size();
                let ft = tf.pre_translate(-(w as f32) / 2.0, -(h as f32) / 2.0);
                if *radius <= 0.0 && ft.sx == 1.0 && ft.sy == 1.0 && ft.kx == 0.0 && ft.ky == 0.0 {
                    // Untransformed (the usual full-bleed or placed clip): YUV straight into the canvas.
                    stream.draw_direct(k, pm, ft.tx.round() as i32, ft.ty.round() as i32, op);
                } else if let Some(fr) = stream.frame(k) {
                    draw_video(pm, &fr, tf, op, *radius);
                }
            }
            NodeKind::FullFill(fill) => {
                if let (Fill::Solid(c), true) = (fill, op >= 0.999) {
                    if c.a >= 0.999 {
                        pm.fill(c.sk());
                    } else {
                        let mut p = Paint::default();
                        p.set_color(c.sk());
                        let r = Rect::from_xywh(0.0, 0.0, ctx.w as f32, ctx.h as f32).unwrap();
                        pm.fill_rect(r, &p, Transform::identity(), None);
                    }
                } else {
                    let mut p = Paint::default();
                    p.shader = fill.shader(op);
                    let r = Rect::from_xywh(0.0, 0.0, ctx.w as f32, ctx.h as f32).unwrap();
                    pm.fill_rect(r, &p, Transform::identity(), None);
                }
            }
            NodeKind::Shape {
                paths,
                boil_fps,
                fill,
                stroke,
                draw_on,
                length,
                even_odd,
            } => {
                let rule = if *even_odd { FillRule::EvenOdd } else { FillRule::Winding };
                let idx = if paths.len() > 1 {
                    ((t.max(0.0) * boil_fps) as usize) % paths.len()
                } else {
                    0
                };
                let path = &paths[idx];
                if let Some(f) = fill {
                    let mut p = Paint::default();
                    p.anti_alias = true;
                    p.shader = f.shader(op);
                    pm.fill_path(path, &p, rule, tf, None);
                }
                if let Some(st) = stroke {
                    let mut p = Paint::default();
                    p.anti_alias = true;
                    p.set_color(st.color.mul_alpha(op).sk());
                    let mut sk = Stroke {
                        width: st.width,
                        line_cap: tiny_skia::LineCap::Round,
                        line_join: tiny_skia::LineJoin::Round,
                        ..Default::default()
                    };
                    let prog = s.progress.clamp(0.0, 1.0);
                    if *draw_on && prog < 0.999 {
                        if prog <= 0.001 {
                            continue_children(pm, n, ct, tf, op, ctx);
                            continue;
                        }
                        let on = length * prog;
                        sk.dash = StrokeDash::new(vec![on, length + 10.0], 0.0);
                    }
                    pm.stroke_path(path, &p, &sk, tf, None);
                }
            }
            NodeKind::Bar {
                w,
                h,
                radius,
                fill,
                grow,
            } => {
                let p = s.progress.clamp(0.0, 1.0);
                let (x, y, bw, bh) = match grow {
                    Grow::Right => (-w / 2.0, -h / 2.0, w * p, *h),
                    Grow::Center => (-w * p / 2.0, -h / 2.0, w * p, *h),
                    Grow::Up => (-w / 2.0, h / 2.0 - h * p, *w, h * p),
                };
                if bw > 0.5 && bh > 0.5 {
                    if let Some(path) = rrect_path(x, y, bw, bh, *radius) {
                        let mut pt = Paint::default();
                        pt.anti_alias = true;
                        pt.shader = fill.shader(op);
                        pm.fill_path(&path, &pt, FillRule::Winding, tf, None);
                    }
                }
            }
            NodeKind::Sprite {
                sprite,
                reveal,
                blend,
            } => {
                let r = match reveal {
                    Reveal::None => None,
                    Reveal::Hard => Some((s.progress, 0.0)),
                    Reveal::Soft => Some((s.progress, sprite.pix.height() as f32 * 0.45)),
                };
                draw_sprite(pm, sprite, tf, op, *blend, r);
            }
            NodeKind::Counter(c) => draw_counter(pm, c, tf, op, s.progress, t),
            NodeKind::Particles(p) => p.draw(pm, t, tf, op, ctx),
            NodeKind::Grid(g) => g.draw(pm, t, op, ctx),
            NodeKind::Tiled { tile, vx, vy, blend } => {
                let mut p = Paint::default();
                let ox = (vx * t).rem_euclid(tile.width() as f32);
                let oy = (vy * t).rem_euclid(tile.height() as f32);
                p.shader = Pattern::new(
                    (**tile).as_ref(),
                    SpreadMode::Repeat,
                    FilterQuality::Nearest,
                    op,
                    Transform::from_translate(ox, oy),
                );
                p.blend_mode = *blend;
                let r = Rect::from_xywh(0.0, 0.0, ctx.w as f32, ctx.h as f32).unwrap();
                pm.fill_rect(r, &p, Transform::identity(), None);
            }
            NodeKind::Glass {
                w,
                h,
                radius,
                tint,
                border,
                blur,
            } => draw_glass(pm, tf, *w, *h, *radius, *tint, *border, *blur, op),
        }
        if !n.children.is_empty() {
            render_nodes(pm, &n.children, ct, tf, op, ctx);
        }
    }
}

thread_local! {
    /// Full-canvas offscreen buffers for comps (reused across frames; nested comps take several).
    static LAYER_POOL: RefCell<Vec<Pixmap>> = const { RefCell::new(Vec::new()) };
}

fn pool_take(w: u32, h: u32) -> Pixmap {
    let p = LAYER_POOL.with(|c| {
        let mut v = c.borrow_mut();
        let i = v.iter().position(|p| p.width() == w && p.height() == h);
        i.map(|i| v.swap_remove(i))
    });
    match p {
        Some(mut p) => {
            p.fill(tiny_skia::Color::TRANSPARENT);
            p
        }
        None => Pixmap::new(w, h).unwrap(),
    }
}

fn pool_give(p: Pixmap) {
    LAYER_POOL.with(|c| {
        let mut v = c.borrow_mut();
        if v.len() < 6 {
            v.push(p);
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_comp(pm: &mut Pixmap, n: &Node, c: &Comp, t: f32, tf: Transform, op: f32, blur_units: f32, ctx: &Ctx) {
    let (w, h) = (pm.width(), pm.height());
    let mut layer = pool_take(w, h);
    render_nodes(&mut layer, &n.children, t, tf, 1.0, ctx);
    if let Some(mask) = &c.mask {
        let mut m = pool_take(w, h);
        render_nodes(&mut m, mask, t, tf, 1.0, ctx);
        let md = m.data();
        let ld = layer.data_mut();
        for (lp, mp) in ld.chunks_exact_mut(4).zip(md.chunks_exact(4)) {
            if lp[3] == 0 {
                continue;
            }
            // Mask pixels are premultiplied: luma of premultiplied RGB is luma * alpha.
            let k = match c.mask_mode {
                MaskMode::Alpha => mp[3] as u32,
                MaskMode::AlphaInverted => 255 - mp[3] as u32,
                MaskMode::Luma => (mp[0] as u32 * 54 + mp[1] as u32 * 183 + mp[2] as u32 * 19) >> 8,
                MaskMode::LumaInverted => 255 - ((mp[0] as u32 * 54 + mp[1] as u32 * 183 + mp[2] as u32 * 19) >> 8),
            };
            if k == 255 {
                continue;
            }
            for v in lp.iter_mut() {
                *v = ((*v as u32 * k + 127) / 255) as u8;
            }
        }
        pool_give(m);
    }
    let blur = blur_units * c.filters.as_ref().map_or(1.0, |f| f.unit);
    if c.filters.is_some() || blur >= 0.5 {
        if c.blend == BlendMode::SourceOver {
            // Filter straight onto the canvas: no second full-size layer.
            apply_filters(pm, &layer, c.filters.as_deref(), blur, op);
            pool_give(layer);
            return;
        }
        let mut out = pool_take(w, h);
        apply_filters(&mut out, &layer, c.filters.as_deref(), blur, 1.0);
        pool_give(std::mem::replace(&mut layer, out));
    }
    if c.blend == BlendMode::SourceOver {
        blit(pm, &layer, 0, 0, op);
    } else {
        pm.draw_pixmap(
            0,
            0,
            layer.as_ref(),
            &PixmapPaint { opacity: op, blend_mode: c.blend, quality: FilterQuality::Nearest },
            Transform::identity(),
            None,
        );
    }
    pool_give(layer);
}

/// Bounding box (x0, y0, x1, y1) of the pixels with any alpha, or None if fully transparent.
fn alpha_bbox(pm: &Pixmap) -> Option<(i32, i32, i32, i32)> {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let d = pm.data();
    let row_has = |y: usize| d[y * w * 4..(y + 1) * w * 4].chunks_exact(4).any(|p| p[3] != 0);
    let y0 = (0..h).find(|&y| row_has(y))?;
    let y1 = (y0..h).rev().find(|&y| row_has(y)).unwrap_or(y0) + 1;
    let (mut x0, mut x1) = (w, 0);
    for y in y0..y1 {
        let r = &d[y * w * 4..(y + 1) * w * 4];
        if let Some(a) = (0..x0.min(w)).find(|&x| r[x * 4 + 3] != 0) {
            x0 = a;
        }
        if let Some(b) = (x1..w).rev().find(|&x| r[x * 4 + 3] != 0) {
            x1 = b + 1;
        }
    }
    (x0 < x1).then_some((x0 as i32, y0 as i32, x1 as i32, y1 as i32))
}

/// A blurred copy of `rect` of `src`, at 1/f resolution (box-downsampled first, so large radii
/// stay cheap). Returns (small, f).
fn blurred_region(src: &Pixmap, rect: (i32, i32, i32, i32), radius: f32) -> Option<(Pixmap, i32)> {
    let (x0, y0, x1, y1) = rect;
    let f = ((radius / 3.0) as i32).clamp(1, 4);
    let (sw, sh) = (((x1 - x0) + f - 1) / f, ((y1 - y0) + f - 1) / f);
    let mut small = Pixmap::new(sw.max(1) as u32, sh.max(1) as u32)?;
    let (w, h) = (src.width() as i32, src.height() as i32);
    let sd = src.data();
    let dd = small.data_mut();
    let n = (f * f) as u32;
    for sy in 0..sh {
        for sx in 0..sw {
            let mut acc = [0u32; 4];
            for yy in 0..f {
                let y = y0 + sy * f + yy;
                if y < 0 || y >= h {
                    continue;
                }
                for xx in 0..f {
                    let x = x0 + sx * f + xx;
                    if x < 0 || x >= w {
                        continue;
                    }
                    let i = ((y * w + x) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += sd[i + c] as u32;
                    }
                }
            }
            let o = ((sy * sw + sx) * 4) as usize;
            for c in 0..4 {
                dd[o + c] = ((acc[c] + n / 2) / n) as u8;
            }
        }
    }
    effects::blur(&mut small, radius / f as f32);
    Some((small, f))
}

/// Draw `small` (a 1/f-scale image of the area whose top-left is (ox, oy)) onto `dst`, upscaled
/// bilinearly. `tint` replaces the colour (keeping coverage); `gain` scales alpha (clamped).
#[allow(clippy::too_many_arguments)]
fn upscale_over(dst: &mut Pixmap, small: &Pixmap, f: i32, ox: i32, oy: i32, tint: Option<Rgba>, gain: f32, op: f32) {
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    let (sw, sh) = (small.width() as i32, small.height() as i32);
    let (x0, y0) = (ox.max(0), oy.max(0));
    let (x1, y1) = ((ox + sw * f).min(dw), (oy + sh * f).min(dh));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    // Source coordinate of each destination column/row in 8.8 fixed point.
    let coord = |d: i32, o: i32, max: i32| -> (usize, usize, u32) {
        let v = (((d - o) * 256 + 128) / f - 128).max(0);
        let i = (v >> 8).min(max - 1);
        let j = (i + 1).min(max - 1);
        (i as usize, j as usize, if i == max - 1 { 0 } else { (v & 255) as u32 })
    };
    let cols: Vec<_> = (x0..x1).map(|x| coord(x, ox, sw)).collect();
    let sdat = small.data();
    let px = |i: usize, j: usize| -> [u32; 4] {
        let o = (j * sw as usize + i) * 4;
        [sdat[o] as u32, sdat[o + 1] as u32, sdat[o + 2] as u32, sdat[o + 3] as u32]
    };
    let g = (gain.max(0.0) * 256.0) as u32;
    let opi = (op.clamp(0.0, 1.0) * 256.0).round() as u32;
    // Premultiplied tint, 0..255.
    let tint = tint.map(|c| {
        let [r, g, b, a] = c.to_u8().map(|v| v as u32);
        [r * a / 255, g * a / 255, b * a / 255, a]
    });
    let dd = dst.data_mut();
    for y in y0..y1 {
        let (r0, r1, wy) = coord(y, oy, sh);
        let row = ((y * dw) * 4) as usize;
        for (k, &(c0, c1, wx)) in cols.iter().enumerate() {
            let (a, b, c, d) = (px(c0, r0), px(c1, r0), px(c0, r1), px(c1, r1));
            let mut s = [0u32; 4];
            for ch in 0..4 {
                let top = a[ch] * (256 - wx) + b[ch] * wx;
                let bot = c[ch] * (256 - wx) + d[ch] * wx;
                s[ch] = (top * (256 - wy) + bot * wy) >> 16;
            }
            if s[3] == 0 {
                continue;
            }
            let mut sp = match &tint {
                Some(t) => [t[0] * s[3] / 255, t[1] * s[3] / 255, t[2] * s[3] / 255, t[3] * s[3] / 255],
                None => s,
            };
            if g != 256 {
                for v in sp.iter_mut() {
                    *v = ((*v * g) >> 8).min(255);
                }
                // Keep premultiplied colour <= alpha after the gain clamp.
                for ch in 0..3 {
                    sp[ch] = sp[ch].min(sp[3]);
                }
            }
            if opi < 256 {
                for v in sp.iter_mut() {
                    *v = (*v * opi) >> 8;
                }
            }
            let o = row + ((x0 as usize + k) * 4);
            let ia = 255 - sp[3];
            for ch in 0..4 {
                dd[o + ch] = (sp[ch] + (dd[o + ch] as u32 * ia + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// Draw an offscreen layer onto `dst` with its shadow, glow and blur, at opacity `op`.
fn apply_filters(dst: &mut Pixmap, layer: &Pixmap, f: Option<&Filters>, blur: f32, op: f32) {
    let (w, h) = (layer.width() as i32, layer.height() as i32);
    let Some((bx0, by0, bx1, by1)) = alpha_bbox(layer) else { return };
    let region = |r: f32| {
        let p = (r * 1.6).ceil() as i32 + 2;
        ((bx0 - p).max(0), (by0 - p).max(0), (bx1 + p).min(w), (by1 + p).min(h))
    };
    if let Some(sh) = f.and_then(|f| f.shadow.as_ref()) {
        let r = region(sh.blur);
        if let Some((small, k)) = blurred_region(layer, r, sh.blur.max(0.5)) {
            upscale_over(dst, &small, k, r.0 + sh.dx.round() as i32, r.1 + sh.dy.round() as i32, Some(sh.color), 1.0, op);
        }
    }
    if let Some(gl) = f.and_then(|f| f.glow.as_ref()) {
        let r = region(gl.radius);
        if let Some((small, k)) = blurred_region(layer, r, gl.radius.max(0.5)) {
            upscale_over(dst, &small, k, r.0, r.1, gl.color, gl.strength, op);
        }
    }
    if blur >= 0.5 {
        let r = region(blur);
        if let Some((small, k)) = blurred_region(layer, r, blur) {
            upscale_over(dst, &small, k, r.0, r.1, None, 1.0, op);
        }
    } else {
        // Sharp content: copy only its bounding box.
        if let Some(sub) = layer.clone_rect(tiny_skia::IntRect::from_ltrb(bx0, by0, bx1, by1).unwrap()) {
            blit(dst, &sub, bx0, by0, op);
        }
    }
}

/// A video frame with a transform or rounded corners: fill a (rounded) rect with it as a pattern.
fn draw_video(pm: &mut Pixmap, fr: &Pixmap, tf: Transform, op: f32, radius: f32) {
    let (w, h) = (fr.width() as f32, fr.height() as f32);
    let tf = tf.pre_translate(-w / 2.0, -h / 2.0);
    let Some(path) = rrect_path(0.0, 0.0, w, h, radius) else { return };
    let mut p = Paint::default();
    p.anti_alias = true;
    p.shader = Pattern::new(fr.as_ref(), SpreadMode::Pad, FilterQuality::Bilinear, op, Transform::identity());
    pm.fill_path(&path, &p, FillRule::Winding, tf, None);
}

fn draw_morph(pm: &mut Pixmap, m: &MorphPath, tf: Transform, op: f32, morph: f32, progress: f32) {
    use crate::layers::svgpath;
    let k = morph.clamp(0.0, 1.0);
    let subs;
    let cur: &[svgpath::Sub] = if k <= 0.0 {
        &m.a
    } else if k >= 1.0 {
        &m.b
    } else {
        subs = svgpath::lerp(&m.a, &m.b, k);
        &subs
    };
    let Some(path) = svgpath::to_path(cur) else { return };
    if let Some(f) = &m.fill {
        let mut p = Paint::default();
        p.anti_alias = true;
        p.shader = f.shader(op);
        let rule = if m.even_odd { FillRule::EvenOdd } else { FillRule::Winding };
        pm.fill_path(&path, &p, rule, tf, None);
    }
    if let Some(st) = &m.stroke {
        let mut p = Paint::default();
        p.anti_alias = true;
        p.set_color(st.color.mul_alpha(op).sk());
        let mut sk = Stroke {
            width: st.width,
            line_cap: if m.butt { tiny_skia::LineCap::Butt } else { tiny_skia::LineCap::Round },
            line_join: tiny_skia::LineJoin::Round,
            ..Default::default()
        };
        let prog = if m.draw_on { progress.clamp(0.0, 1.0) } else { 1.0 };
        if prog <= 0.001 {
            return;
        }
        let sampled = if (m.draw_on && prog < 0.999) || m.arrow > 0.0 { Some(svgpath::Sampled::new(cur)) } else { None };
        if let (true, Some(sm)) = (m.draw_on && prog < 0.999, &sampled) {
            let length = sm.length() * 1.02;
            let drawn = length * prog;
            match &m.dash {
                // Dashed and drawing on: the dash pattern up to the tip, then one long gap.
                Some(d) if d[0] + d[1] > 0.5 => {
                    let mut iv = Vec::new();
                    let mut pos = 0.0;
                    while pos < drawn && iv.len() < 4000 {
                        let on = d[0].min(drawn - pos);
                        iv.push(on);
                        pos += on;
                        if pos >= drawn {
                            break;
                        }
                        iv.push(d[1]);
                        pos += d[1];
                    }
                    if iv.len() % 2 == 1 {
                        iv.push(length + 10.0);
                    } else {
                        *iv.last_mut().unwrap() += length + 10.0;
                    }
                    sk.dash = StrokeDash::new(iv, 0.0);
                }
                _ => sk.dash = StrokeDash::new(vec![drawn, length + 10.0], 0.0),
            }
        } else if let Some(d) = &m.dash {
            sk.dash = StrokeDash::new(d.clone(), 0.0);
        }
        pm.stroke_path(&path, &p, &sk, tf, None);
        if let (true, Some(sm)) = (m.arrow > 0.0, &sampled) {
            // Arrowhead at the stroke's tip, pointing along the path.
            let (tip, _) = sm.at(prog);
            let (back, _) = sm.at((prog - (m.arrow * 0.5 / sm.length().max(1.0))).max(0.0));
            let ang = (tip.1 - back.1).atan2(tip.0 - back.0);
            let (s_, c_) = ang.sin_cos();
            let (l, wd) = (m.arrow, m.arrow * 0.55);
            let pt = |x: f32, y: f32| (tip.0 + x * c_ - y * s_, tip.1 + x * s_ + y * c_);
            let (p1, p2, p3) = (pt(st.width * 0.6, 0.0), pt(-l, wd), pt(-l, -wd));
            let mut pb = PathBuilder::new();
            pb.move_to(p1.0, p1.1);
            pb.line_to(p2.0, p2.1);
            pb.line_to(p3.0, p3.1);
            pb.close();
            if let Some(head) = pb.finish() {
                let mut hp = Paint::default();
                hp.anti_alias = true;
                hp.set_color(st.color.mul_alpha(op).sk());
                pm.fill_path(&head, &hp, FillRule::Winding, tf, None);
            }
        }
    }
}

fn continue_children(pm: &mut Pixmap, n: &Node, t: f32, tf: Transform, op: f32, ctx: &Ctx) {
    if !n.children.is_empty() {
        render_nodes(pm, &n.children, t, tf, op, ctx);
    }
}

// ---------------------------------------------------------------------------------------------
// Frame pipeline

pub struct ScenePlan {
    pub start: f32,
    pub dur: f32,
    pub transition: Transition,
    /// Scene-specific background (drawn instead of the style background) — e.g. colour cycling.
    pub bg: Option<Vec<Node>>,
    pub nodes: Vec<Node>,
}

pub struct Plan {
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub duration: f32,
    pub frames: u32,
    pub unit: f32,
    /// Baked opaque background (static style background layers), if any.
    pub bg_static: Option<Arc<Pixmap>>,
    pub bg_color: Rgba,
    pub bg_dynamic: Vec<Node>,
    pub overlay: Vec<Node>,
    pub post: Vec<PostFx>,
    pub scenes: Vec<ScenePlan>,
    /// Audio files to mix (spec tracks + clip audio).
    pub tracks: Vec<crate::audio::TrackPlan>,
    pub warnings: Vec<String>,
}

pub struct Scratch {
    a: Pixmap,
    b: Pixmap,
    c: Pixmap,
}

/// Profiling switches (env VE_SKIP=bg,scene,overlay,post) used by `video-engine bench`.
fn skip(stage: &str) -> bool {
    static SKIP: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SKIP.get_or_init(|| std::env::var("VE_SKIP").unwrap_or_default()).split(',').any(|s| s == stage)
}

thread_local! {
    static SCRATCH: RefCell<Option<Scratch>> = const { RefCell::new(None) };
}

impl Plan {
    /// (scene index, scene-local time) for global time `t`.
    pub fn scene_at(&self, t: f32) -> (usize, f32) {
        for (i, s) in self.scenes.iter().enumerate().rev() {
            if t >= s.start {
                return (i, t - s.start);
            }
        }
        (0, t)
    }

    fn render_scene(&self, i: usize, local: f32, t: f32, pm: &mut Pixmap, ctx: &Ctx) {
        let sc = &self.scenes[i];
        match &sc.bg {
            Some(nodes) => {
                pm.fill(self.bg_color.sk());
                render_nodes(pm, nodes, local, Transform::identity(), 1.0, ctx);
                render_nodes(pm, &self.bg_dynamic, t, Transform::identity(), 1.0, ctx);
            }
            None => {
                match &self.bg_static {
                    Some(bg) => pm.data_mut().copy_from_slice(bg.data()),
                    None => pm.fill(self.bg_color.sk()),
                }
                if !skip("bg") {
                    render_nodes(pm, &self.bg_dynamic, t, Transform::identity(), 1.0, ctx);
                }
            }
        }
        if !skip("scene") {
            render_nodes(pm, &sc.nodes, local, Transform::identity(), 1.0, ctx);
        }
    }

    /// Render frame `f` into `out` (RGBA, w*h*4 bytes).
    pub fn render_frame(&self, f: u32, out: &mut [u8]) {
        SCRATCH.with(|cell| {
            let mut slot = cell.borrow_mut();
            let need_new = match slot.as_ref() {
                Some(s) => s.a.width() != self.w || s.a.height() != self.h,
                None => true,
            };
            if need_new {
                *slot = Some(Scratch {
                    a: Pixmap::new(self.w, self.h).unwrap(),
                    b: Pixmap::new(self.w, self.h).unwrap(),
                    c: Pixmap::new(self.w, self.h).unwrap(),
                });
            }
            let sc = slot.as_mut().unwrap();
            let t = f as f32 / self.fps as f32;
            let ctx = Ctx { w: self.w, h: self.h };
            let (i, local) = self.scene_at(t);
            let tr = &self.scenes[i].transition;
            let in_transition = i > 0 && tr.duration > 0.0 && local < tr.duration;
            let result: &mut Pixmap = if in_transition {
                let prev = &self.scenes[i - 1];
                self.render_scene(i - 1, prev.dur + local, t, &mut sc.b, &ctx);
                self.render_scene(i, local, t, &mut sc.a, &ctx);
                let p = tr.easing.apply(local / tr.duration);
                transitions::composite(tr, p, &sc.b, &sc.a, &mut sc.c, f);
                &mut sc.c
            } else {
                self.render_scene(i, local, t, &mut sc.a, &ctx);
                &mut sc.a
            };
            if !skip("overlay") {
                render_nodes(result, &self.overlay, t, Transform::identity(), 1.0, &ctx);
            }
            if !skip("post") {
            effects::apply_post(
                &self.post,
                result.data_mut(),
                self.w as usize,
                self.h as usize,
                f,
                t,
                self.unit,
            );
            }
            out.copy_from_slice(result.data());
        });
    }
}

/// Render `nodes` once into a transparent full-canvas pixmap (used to bake static layers).
pub fn bake(nodes: &[Node], w: u32, h: u32, base: Option<Rgba>) -> Pixmap {
    let mut pm = Pixmap::new(w, h).unwrap();
    if let Some(c) = base {
        pm.fill(c.sk());
    }
    let ctx = Ctx { w, h };
    render_nodes(&mut pm, nodes, 0.0, Transform::identity(), 1.0, &ctx);
    pm
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white 100x20 sprite drawn with a reveal at `p`: alpha of the row's pixels.
    fn revealed(p: f32, feather: f32) -> Vec<u8> {
        let mut pix = Pixmap::new(100, 20).unwrap();
        pix.fill(tiny_skia::Color::WHITE);
        let sp = Sprite { soft: false, pix, ox: 0.0, oy: 0.0 };
        let mut pm = Pixmap::new(100, 20).unwrap();
        draw_sprite(&mut pm, &sp, Transform::identity(), 1.0, BlendMode::SourceOver, Some((p, feather)));
        (0..100).map(|x| pm.pixel(x, 10).unwrap().alpha()).collect()
    }

    #[test]
    fn hard_reveal_clips_at_progress() {
        let a = revealed(0.5, 0.0);
        assert!(a[..50].iter().all(|&v| v == 255));
        assert!(a[50..].iter().all(|&v| v == 0));
    }

    #[test]
    fn soft_reveal_feathers_the_edge_and_ends_complete() {
        assert!(revealed(0.0, 9.0).iter().all(|&v| v == 0));
        assert!(revealed(1.0, 9.0).iter().all(|&v| v == 255));
        // Edge at (100 + 9) * 0.5 = 54.5: solid well before it, a ramp across the feather, empty after.
        let a = revealed(0.5, 9.0);
        assert_eq!(a[40], 255);
        assert!(a[50] > 0 && a[50] < 255);
        assert!(a[47] >= a[50] && a[50] >= a[53]);
        assert_eq!(a[60], 0);
    }
}
