//! Primitive layers (solid, gradient, shape, text, image, particles, pattern, timecode) and the
//! machinery shared by all layers: build context, enter/exit presets, keyframes and common fields.
//! Semantic layers (headline, stat_counter, ...) live in `blocks.rs` and expand into these nodes.

pub mod particles;
pub mod pattern;
pub mod shape;
pub mod svgpath;
pub mod text;

use crate::color::Rgba;
use crate::render::{CounterData, Fill, Node, NodeKind, Sprite, StrokeStyle};
use crate::spec::LayerSpec;
use crate::style::Style;
use crate::text::Align;
use crate::timeline::{key, Ambient, Easing, Key, Prop};
use anyhow::{anyhow, bail, Context, Result};
use fontdue::Font;
use serde_json::Value;
use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;
use tiny_skia::{BlendMode, Pixmap};

pub struct FontSet {
    pub heading: Arc<Font>,
    pub body: Arc<Font>,
    pub accent: Arc<Font>,
    pub used: Vec<String>,
}

impl FontSet {
    pub fn load(style: &Style) -> Result<FontSet> {
        let (h, hp) = crate::fonts::resolve(&style.fonts.heading)?;
        let (b, bp) = crate::fonts::resolve(&style.fonts.body)?;
        let (a, ap) = crate::fonts::resolve(&style.fonts.accent)?;
        Ok(FontSet {
            heading: h,
            body: b,
            accent: a,
            used: vec![
                hp.display().to_string(),
                bp.display().to_string(),
                ap.display().to_string(),
            ],
        })
    }
    pub fn get(&self, name: &str) -> Result<Arc<Font>> {
        Ok(match name {
            "heading" => self.heading.clone(),
            "body" => self.body.clone(),
            "accent" => self.accent.clone(),
            other => crate::fonts::resolve(&[other.to_string()])?.0,
        })
    }
}

#[derive(Clone)]
pub struct BuildCtx<'a> {
    pub w: f32,
    pub h: f32,
    pub unit: f32,
    pub style: &'a Style,
    pub fonts: &'a FontSet,
    pub spec_dir: &'a Path,
    pub scene_dur: f32,
    pub scene_idx: usize,
    pub scene_count: usize,
    pub seed: u32,
    pub warnings: &'a RefCell<Vec<String>>,
    /// Label used in warnings ("scenes[2]").
    pub where_: String,
    /// meta.title of the spec, for {title} in decor text.
    pub title: String,
    /// Absolute video time of local t = 0, and absolute seconds per local second (groups with
    /// a start/speed shift and scale their children's clocks). Used to place clip audio.
    pub time_base: f32,
    pub time_scale: f32,
    pub fps: u32,
    /// Set inside looping groups: clip audio can't follow a loop.
    pub looping: bool,
    /// Audio from video layers, collected for the mixer.
    pub tracks: &'a RefCell<Vec<crate::audio::TrackPlan>>,
}

impl<'a> BuildCtx<'a> {
    pub fn color(&self, s: &str) -> Result<Rgba> {
        self.style.palette.color(s)
    }
    pub fn warn(&self, msg: String) {
        self.warnings.borrow_mut().push(format!("{}: {}", self.where_, msg));
    }
    pub fn landscape(&self) -> bool {
        self.w > self.h
    }
    pub fn template(&self, s: &str) -> String {
        s.replace("{scene}", &format!("{:02}", self.scene_idx + 1))
            .replace("{scenes}", &format!("{:02}", self.scene_count))
            .replace("{title}", &self.title)
    }
}

#[derive(Clone, Debug)]
pub struct EnterSpec {
    pub kind: String,
    pub at: f32,
    pub dur: f32,
    pub ease: Easing,
    pub stagger: f32,
}

pub const ENTER_NAMES: &[&str] = &[
    "none", "cut", "fade", "fade_up", "fade_down", "rise", "slide_left", "slide_right", "slide_up",
    "pop", "zoom_in", "drop", "slam", "spin", "typewriter", "draw",
    "write",
];
pub const EXIT_NAMES: &[&str] = &["none", "cut", "fade", "fade_down", "slide_left", "zoom_out", "pop_out"];

impl EnterSpec {
    pub fn from_style(style: &Style, at: f32) -> Result<EnterSpec> {
        Ok(EnterSpec {
            kind: style.motion.enter.clone(),
            at,
            dur: style.motion.duration,
            ease: Easing::parse(&style.motion.easing)?,
            stagger: style.motion.stagger,
        })
    }
    /// Parse a layer's `enter` field (string or object) on top of `default`.
    pub fn parse(v: Option<&Value>, default: &EnterSpec, path: &str) -> Result<EnterSpec> {
        let mut e = default.clone();
        match v {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) => e.kind = s.clone(),
            Some(Value::Object(m)) => {
                for (k, val) in m {
                    match k.as_str() {
                        "type" => e.kind = val.as_str().ok_or_else(|| anyhow!("{}: enter.type must be a string", path))?.to_string(),
                        "at" => e.at = val.as_f64().ok_or_else(|| anyhow!("{}: enter.at must be a number", path))? as f32,
                        "duration" => e.dur = val.as_f64().ok_or_else(|| anyhow!("{}: enter.duration must be a number", path))? as f32,
                        "easing" => e.ease = Easing::parse(val.as_str().unwrap_or("")).map_err(|er| anyhow!("{}: enter: {}", path, er))?,
                        "stagger" => e.stagger = val.as_f64().ok_or_else(|| anyhow!("{}: enter.stagger must be a number", path))? as f32,
                        _ => bail!("{}: enter: unknown key '{}' (type, at, duration, easing, stagger)", path, k),
                    }
                }
            }
            Some(other) => bail!("{}: enter must be a preset name or an object, got {}", path, other),
        }
        if !ENTER_NAMES.contains(&e.kind.as_str()) {
            bail!(
                "{}: unknown enter preset '{}'{}. Valid: {}",
                path,
                e.kind,
                crate::spec::suggest(&e.kind, ENTER_NAMES.iter().copied()),
                ENTER_NAMES.join(", ")
            );
        }
        Ok(e)
    }
}

/// Add enter keyframes. `size` is the element height in px (for distance-relative presets).
pub fn apply_enter(anim: &mut crate::timeline::Anim, kind: &str, at: f32, dur: f32, ease: Easing, u: f32, size: f32) {
    let lin = Easing::Linear;
    let fade_in = |anim: &mut crate::timeline::Anim, d: f32| {
        anim.add_keys(Prop::Opacity, &[key(at, 0.0, lin), key(at + d.max(0.001), 1.0, Easing::EaseOut)]);
    };
    match kind {
        "none" => {}
        "cut" => {
            anim.add_keys(Prop::Opacity, &[key(at, 0.0, lin), key(at + 0.001, 1.0, Easing::Hold)]);
        }
        "fade" | "typewriter" => fade_in(anim, dur),
        // Handwriting reveal; text layers draw it themselves, elsewhere it is a fade.
        "write" => fade_in(anim, dur.min(0.4)),
        "fade_up" => {
            fade_in(anim, dur * 0.7);
            anim.add_keys(Prop::Dy, &[key(at, 70.0 * u, lin), key(at + dur, 0.0, ease)]);
        }
        "fade_down" => {
            fade_in(anim, dur * 0.7);
            anim.add_keys(Prop::Dy, &[key(at, -70.0 * u, lin), key(at + dur, 0.0, ease)]);
        }
        "rise" => {
            fade_in(anim, dur * 0.5);
            anim.add_keys(Prop::Dy, &[key(at, size.max(40.0 * u) * 0.7, lin), key(at + dur, 0.0, ease)]);
        }
        "slide_left" => {
            fade_in(anim, dur * 0.4);
            anim.add_keys(Prop::Dx, &[key(at, 140.0 * u, lin), key(at + dur, 0.0, ease)]);
        }
        "slide_right" => {
            fade_in(anim, dur * 0.4);
            anim.add_keys(Prop::Dx, &[key(at, -140.0 * u, lin), key(at + dur, 0.0, ease)]);
        }
        "slide_up" => {
            fade_in(anim, dur * 0.4);
            anim.add_keys(Prop::Dy, &[key(at, 420.0 * u, lin), key(at + dur, 0.0, ease)]);
        }
        "pop" => {
            fade_in(anim, 0.1);
            anim.add_keys(Prop::Scale, &[key(at, 0.0, lin), key(at + dur, 1.0, ease)]);
        }
        "zoom_in" => {
            fade_in(anim, dur * 0.6);
            anim.add_keys(Prop::Scale, &[key(at, 1.25, lin), key(at + dur, 1.0, ease)]);
        }
        "drop" => {
            fade_in(anim, 0.1);
            anim.add_keys(Prop::Dy, &[key(at, -520.0 * u, lin), key(at + dur, 0.0, ease)]);
        }
        "slam" => {
            anim.add_keys(Prop::Opacity, &[key(at, 0.0, lin), key(at + 0.001, 1.0, Easing::Hold)]);
            anim.add_keys(Prop::Scale, &[key(at, 2.4, lin), key(at + dur * 0.6, 1.0, Easing::EaseOutExpo)]);
        }
        "spin" => {
            fade_in(anim, 0.15);
            anim.add_keys(Prop::Rotation, &[key(at, -120.0, lin), key(at + dur, 0.0, ease)]);
            anim.add_keys(Prop::Scale, &[key(at, 0.2, lin), key(at + dur, 1.0, ease)]);
        }
        "draw" => {
            anim.add_keys(Prop::Progress, &[key(at, 0.0, lin), key(at + dur, 1.0, ease)]);
        }
        _ => fade_in(anim, dur),
    }
}

pub fn apply_exit(anim: &mut crate::timeline::Anim, kind: &str, end: f32, dur: f32, u: f32) {
    let t0 = end - dur;
    let lin = Easing::Linear;
    match kind {
        "fade" => anim.add_keys(Prop::Opacity, &[key(t0, 1.0, lin), key(end, 0.0, Easing::EaseIn)]),
        "fade_down" => {
            anim.add_keys(Prop::Opacity, &[key(t0, 1.0, lin), key(end, 0.0, Easing::EaseIn)]);
            anim.add_keys(Prop::Dy, &[key(t0, 0.0, lin), key(end, 60.0 * u, Easing::EaseIn)]);
        }
        "slide_left" => {
            anim.add_keys(Prop::Opacity, &[key(t0, 1.0, lin), key(end, 0.0, Easing::EaseIn)]);
            anim.add_keys(Prop::Dx, &[key(t0, 0.0, lin), key(end, -300.0 * u, Easing::EaseIn)]);
        }
        "zoom_out" => {
            anim.add_keys(Prop::Opacity, &[key(t0, 1.0, lin), key(end, 0.0, Easing::EaseIn)]);
            anim.add_keys(Prop::Scale, &[key(t0, 1.0, lin), key(end, 0.85, Easing::EaseIn)]);
        }
        "pop_out" => anim.add_keys(Prop::Scale, &[key(t0, 1.0, lin), key(end, 0.0, Easing::EaseIn)]),
        "cut" => anim.add_keys(Prop::Opacity, &[key(end - 0.001, 1.0, lin), key(end, 0.0, Easing::Hold)]),
        _ => {}
    }
}

pub fn ambient(kind: &str, u: f32, phase: f32) -> Option<Ambient> {
    match kind {
        "float" => Some(Ambient::Float { amp: 7.0 * u, period: 3.2, phase }),
        "pulse" => Some(Ambient::Pulse { amount: 0.04, period: 1.2, phase }),
        "wobble" => Some(Ambient::Wobble { deg: 1.6, period: 2.4, phase }),
        "spin" => Some(Ambient::Spin { dps: 20.0 }),
        _ => None,
    }
}

/// Apply the fields every layer shares: start/end window, opacity/scale/rotation, enter/exit,
/// keyframes and ambient motion. `enter_default` is None for layers that should not animate in
/// unless asked.
pub fn apply_common(node: &mut Node, ls: &LayerSpec, ctx: &BuildCtx, enter_default: Option<EnterSpec>, size: f32) -> Result<()> {
    let start = ls.get::<f32>("start")?;
    let end = ls.get::<f32>("end")?;
    if let Some(s) = start {
        node.start = s;
    }
    if let Some(e) = end {
        node.end = e;
    }
    node.base.opacity *= ls.f("opacity", 1.0)?;
    let sc = ls.f("scale", 1.0)?;
    node.base.scale_x *= sc;
    node.base.scale_y *= sc;
    node.base.rotation += ls.f("rotation", 0.0)?;
    let def = enter_default.unwrap_or(EnterSpec {
        kind: "none".into(),
        at: start.unwrap_or(0.0),
        dur: ctx.style.motion.duration,
        ease: Easing::parse(&ctx.style.motion.easing)?,
        stagger: ctx.style.motion.stagger,
    });
    let mut def = def;
    if let Some(s) = start {
        def.at = s;
    }
    let e = EnterSpec::parse(ls.obj.get("enter"), &def, &ls.path)?;
    apply_enter(&mut node.anim, &e.kind, e.at, e.dur, e.ease, ctx.unit, size);
    if let Some(x) = ls.obj.get("exit") {
        let (kind, dur) = match x {
            Value::String(s) => (s.clone(), ctx.style.motion.exit_duration),
            Value::Object(m) => (
                m.get("type").and_then(|v| v.as_str()).unwrap_or("fade").to_string(),
                m.get("duration").and_then(|v| v.as_f64()).map(|v| v as f32).unwrap_or(ctx.style.motion.exit_duration),
            ),
            _ => bail!("{}: exit must be a preset name or object", ls.path),
        };
        if !EXIT_NAMES.contains(&kind.as_str()) {
            bail!("{}: unknown exit preset '{}'. Valid: {}", ls.path, kind, EXIT_NAMES.join(", "));
        }
        let at_end = end.unwrap_or(ctx.scene_dur);
        apply_exit(&mut node.anim, &kind, at_end, dur, ctx.unit);
    }
    if let Some(Value::Object(kf)) = ls.obj.get("keyframes") {
        for (pname, arr) in kf {
            let prop = Prop::parse(pname)?;
            let scale = match prop {
                Prop::X => ctx.w,
                Prop::Y => ctx.h,
                Prop::Dx | Prop::Dy => ctx.unit,
                _ => 1.0,
            };
            let mut keys: Vec<Key> = Vec::new();
            for k in arr.as_array().unwrap() {
                let t = k["t"].as_f64().unwrap() as f32;
                let v = k["value"].as_f64().unwrap() as f32 * scale;
                let ease = match k.get("easing").and_then(|e| e.as_str()) {
                    Some(e) => Easing::parse(e)?,
                    None => Easing::EaseInOut,
                };
                keys.push(key(t, v, ease));
            }
            node.anim.set_track(prop, keys);
        }
    }
    if let Some(a) = ls.s("ambient")? {
        node.anim.ambient = ambient(&a, ctx.unit, (ctx.seed % 100) as f32 / 100.0);
    }
    if let Some(mp) = ls.obj.get("motion_path") {
        node.anim.path = Some(Arc::new(motion_path(mp, ls, ctx, start.unwrap_or(0.0))?));
    }
    Ok(())
}

pub const MOTION_PATH_KEYS: &[&str] = &["d", "points", "closed", "start", "duration", "easing", "orient", "orient_offset"];

/// `motion_path`: move the layer along a curve given in canvas fractions, either as SVG path data
/// (`d`, e.g. "M0.1 0.8 C0.3 0.2 0.7 0.2 0.9 0.8") or as `points` joined by a smooth curve. The
/// curve is stored relative to the layer's own x/y so semantic blocks keep their internal offsets.
fn motion_path(v: &Value, ls: &LayerSpec, ctx: &BuildCtx, layer_start: f32) -> Result<crate::timeline::MotionPath> {
    let p = format!("{}: motion_path", ls.path);
    let m = v.as_object().ok_or_else(|| anyhow!("{} must be an object {{\"points\": [[x,y],...], \"duration\": s}}", p))?;
    for k in m.keys() {
        if !MOTION_PATH_KEYS.contains(&k.as_str()) {
            bail!("{}: unknown key '{}'{}. Keys: {}", p, k, crate::spec::suggest(k, MOTION_PATH_KEYS.iter().copied()), MOTION_PATH_KEYS.join(", "));
        }
    }
    let closed = m.get("closed").and_then(|v| v.as_bool()).unwrap_or(false);
    let subs = if let Some(d) = m.get("d") {
        let d = d.as_str().ok_or_else(|| anyhow!("{}.d must be a string", p))?;
        svgpath::parse(d).map_err(|e| anyhow!("{}.d: {}", p, e))?
    } else if let Some(pts) = m.get("points") {
        let pts: Vec<[f32; 2]> = serde_json::from_value(pts.clone()).map_err(|_| anyhow!("{}.points must be [[x, y], ...] in canvas fractions", p))?;
        if pts.len() < 2 {
            bail!("{}.points needs at least 2 points", p);
        }
        svgpath::through_points(&pts.iter().map(|q| (q[0], q[1])).collect::<Vec<_>>(), closed)
    } else {
        bail!("{} needs 'd' (SVG path data) or 'points' ([[x, y], ...]), in canvas fractions", p);
    };
    let (ax, ay) = (ls.f("x", 0.5)? * ctx.w, ls.f("y", 0.5)? * ctx.h);
    let subs = svgpath::map(&subs, |(x, y)| (x * ctx.w - ax, y * ctx.h - ay));
    let num = |k: &str| -> Result<Option<f32>> {
        match m.get(k) {
            None => Ok(None),
            Some(v) => Ok(Some(v.as_f64().ok_or_else(|| anyhow!("{}.{} must be a number", p, k))? as f32)),
        }
    };
    let t0 = num("start")?.unwrap_or(layer_start);
    let dur = num("duration")?.unwrap_or((ctx.scene_dur - t0).max(0.1));
    let ease = match m.get("easing").and_then(|e| e.as_str()) {
        Some(e) => Easing::parse(e).map_err(|er| anyhow!("{}: {}", p, er))?,
        None => Easing::EaseInOut,
    };
    Ok(crate::timeline::MotionPath {
        curve: svgpath::Sampled::new(&subs),
        t0,
        t1: t0 + dur.max(0.01),
        ease,
        orient: m.get("orient").and_then(|v| v.as_bool()).unwrap_or(false),
        orient_offset: num("orient_offset")?.unwrap_or(0.0),
    })
}

pub fn strip_enter(ls: &LayerSpec) -> LayerSpec {
    let mut l = LayerSpec { ty: ls.ty.clone(), path: ls.path.clone(), obj: ls.obj.clone() };
    l.obj.remove("enter");
    l
}

/// Build any explicitly placed layer: primitives, containers (group, repeat) and semantic blocks
/// that carry their own x/y (or sit inside a group).
pub fn build_layer(ls: &LayerSpec, ctx: &BuildCtx) -> Result<Node> {
    // `blend`, `blur`, `shadow` or `glow` on a non-group layer: draw it offscreen, filter it and
    // composite it (groups handle these themselves).
    if ls.ty != "group" && (ls.has("blend") || wants_filters(ls)) {
        let mut inner = LayerSpec { ty: ls.ty.clone(), path: ls.path.clone(), obj: ls.obj.clone() };
        for k in ["blend", "blur", "shadow", "glow"] {
            inner.obj.remove(k);
        }
        let n = build_layer_inner(&inner, ctx)?;
        return wrap_effects(ls, ctx, n);
    }
    build_layer_inner(ls, ctx)
}

fn build_layer_inner(ls: &LayerSpec, ctx: &BuildCtx) -> Result<Node> {
    match ls.ty.as_str() {
        "group" => build_group(ls, ctx),
        "repeat" => build_repeat(ls, ctx),
        t if crate::spec::is_semantic(t) => {
            let at = ls.get::<f32>("start")?.unwrap_or(ctx.style.motion.start);
            // A placed block is centred on its x/y: the style's column alignment (left in some
            // styles) would push it sideways and make rotation swing it around the column centre.
            let mut st = ctx.style.clone();
            st.typo.align = ls.s("align")?.unwrap_or_else(|| "center".into());
            let cctx = BuildCtx { style: &st, ..ctx.clone() };
            let b = crate::blocks::build_block(ls, &cctx, ctx.w * 0.84, ctx.h * 0.8, 1.0, at)?;
            let mut n = b.node;
            n.base.x += ls.f("x", 0.5)? * ctx.w;
            n.base.y += ls.f("y", 0.5)? * ctx.h;
            apply_common(&mut n, &strip_enter(ls), ctx, None, b.h)?;
            Ok(n)
        }
        _ => build_primitive(ls, ctx),
    }
}

/// True if the layer asks for a blur (static or keyframed), a shadow or a glow.
pub fn wants_filters(ls: &LayerSpec) -> bool {
    ls.has("blur") || ls.has("shadow") || ls.has("glow") || ls.obj.get("keyframes").and_then(|k| k.get("blur")).is_some()
}

/// Parse `shadow` and `glow` (each `true` for the defaults, or an object). Units become px.
pub fn parse_filters(ls: &LayerSpec, ctx: &BuildCtx) -> Result<Option<crate::render::Filters>> {
    if !wants_filters(ls) {
        return Ok(None);
    }
    let u = ctx.unit;
    let obj = |k: &str, keys: &[&str]| -> Result<Option<serde_json::Map<String, Value>>> {
        match ls.obj.get(k) {
            None | Some(Value::Bool(false)) => Ok(None),
            Some(Value::Bool(true)) => Ok(Some(serde_json::Map::new())),
            Some(Value::Object(m)) => {
                for key in m.keys() {
                    if !keys.contains(&key.as_str()) {
                        bail!("{}: {}: unknown key '{}' (valid: {})", ls.path, k, key, keys.join(", "));
                    }
                }
                Ok(Some(m.clone()))
            }
            Some(_) => bail!("{}: '{}' must be true or an object {{{}}}", ls.path, k, keys.join(", ")),
        }
    };
    let num = |m: &serde_json::Map<String, Value>, k: &str, d: f32| -> Result<f32> {
        match m.get(k) {
            None => Ok(d),
            Some(v) => v.as_f64().map(|x| x as f32).ok_or_else(|| anyhow!("{}: '{}' must be a number", ls.path, k)),
        }
    };
    let shadow = match obj("shadow", &["color", "dx", "dy", "blur"])? {
        None => None,
        Some(m) => Some(crate::render::Shadow {
            color: ctx.color(m.get("color").and_then(|c| c.as_str()).unwrap_or("#000000@0.45"))?,
            dx: num(&m, "dx", 0.0)? * u,
            dy: num(&m, "dy", 14.0)? * u,
            blur: num(&m, "blur", 28.0)?.max(0.0) * u,
        }),
    };
    let glow = match obj("glow", &["color", "radius", "strength"])? {
        None => None,
        Some(m) => Some(crate::render::Glow {
            color: match m.get("color").and_then(|c| c.as_str()) {
                None | Some("self") => None,
                Some(c) => Some(ctx.color(c)?),
            },
            radius: num(&m, "radius", 24.0)?.max(0.0) * u,
            strength: num(&m, "strength", 1.2)?.clamp(0.0, 4.0),
        }),
    };
    if ls.has("blur") && ls.f("blur", 0.0)? < 0.0 {
        bail!("{}: blur must be >= 0", ls.path);
    }
    Ok(Some(crate::render::Filters { unit: u, shadow, glow }))
}

/// Wrap a built node in an offscreen comp for `blend`, `blur`, `shadow` and `glow`. Blur keyframes
/// move from the node to the wrapper, which is where the comp reads them.
pub fn wrap_effects(ls: &LayerSpec, ctx: &BuildCtx, mut n: Node) -> Result<Node> {
    let blend = parse_blend(&ls.s("blend")?.unwrap_or_else(|| "normal".into())).map_err(|e| anyhow!("{}: {}", ls.path, e))?;
    let filters = parse_filters(ls, ctx)?;
    if blend == BlendMode::SourceOver && filters.is_none() {
        return Ok(n);
    }
    let mut c = Node::new(
        NodeKind::Comp(Box::new(crate::render::Comp { blend, mask: None, mask_mode: crate::render::MaskMode::Alpha, filters: filters.map(Box::new) })),
        0.0,
        0.0,
    );
    c.base.blur = ls.f("blur", 0.0)?;
    let (blur, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut n.anim.tracks).into_iter().partition(|(p, _)| *p == crate::timeline::Prop::Blur);
    n.anim.tracks = rest;
    c.anim.tracks = blur;
    c.start = n.start;
    c.end = n.end;
    c.children = vec![n];
    Ok(c)
}

pub fn parse_blend(s: &str) -> Result<BlendMode> {
    Ok(match s {
        "normal" => BlendMode::SourceOver,
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "add" | "plus" => BlendMode::Plus,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color_dodge" => BlendMode::ColorDodge,
        "color_burn" => BlendMode::ColorBurn,
        "hard_light" => BlendMode::HardLight,
        "soft_light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => bail!("unknown blend '{}'. Valid: normal, multiply, screen, overlay, add, darken, lighten, color_dodge, color_burn, hard_light, soft_light, difference, exclusion, hue, saturation, color, luminosity", s),
    })
}

fn child_layers(ls: &LayerSpec, key: &str, ctx: &BuildCtx) -> Result<Vec<Node>> {
    let Some(v) = ls.obj.get(key) else { return Ok(Vec::new()) };
    let arr = v.as_array().ok_or_else(|| anyhow!("{}: '{}' must be an array of layers", ls.path, key))?;
    let mut out = Vec::new();
    for (k, l) in arr.iter().enumerate() {
        let cl = LayerSpec::parse(l, &format!("{}.{}[{}]", ls.path, key, k))?;
        out.push(build_layer(&cl, ctx)?);
    }
    Ok(out)
}

/// `group`: child layers positioned in canvas coordinates that move, scale, rotate and fade as
/// one around `pivot`. A `start` (or `speed`, `loop`) gives the children their own clock: their
/// t = 0 is the group's start. `mask` and non-normal `blend` render the group offscreen.
pub fn build_group(ls: &LayerSpec, ctx: &BuildCtx) -> Result<Node> {
    let pivot = ls.get::<[f32; 2]>("pivot")?.unwrap_or([0.5, 0.5]);
    let (px, py) = (pivot[0] * ctx.w, pivot[1] * ctx.h);
    let x = ls.f("x", pivot[0])? * ctx.w;
    let y = ls.f("y", pivot[1])? * ctx.h;
    let start = ls.get::<f32>("start")?;
    let speed = ls.f("speed", 1.0)?;
    if speed <= 0.0 {
        bail!("{}: speed must be > 0", ls.path);
    }
    let looped = ls.get::<f32>("loop")?;
    let mut cctx = ctx.clone();
    cctx.scene_dur = match looped {
        Some(l) => l,
        None => ((ctx.scene_dur - start.unwrap_or(0.0)) * speed).max(0.05),
    };
    cctx.time_base = ctx.time_base + start.unwrap_or(0.0) * ctx.time_scale;
    cctx.time_scale = ctx.time_scale / speed;
    cctx.looping = ctx.looping || looped.is_some();
    let children = child_layers(ls, "layers", &cctx)?;
    if children.is_empty() {
        bail!("{}: a group needs at least one layer in 'layers'", ls.path);
    }
    let mask = child_layers(ls, "mask", &cctx)?;
    let blend = parse_blend(&ls.s("blend")?.unwrap_or_else(|| "normal".into())).map_err(|e| anyhow!("{}: {}", ls.path, e))?;
    let mask_mode = match ls.s("mask_mode")?.as_deref().unwrap_or("alpha") {
        "alpha" => crate::render::MaskMode::Alpha,
        "alpha_inverted" | "inverted" => crate::render::MaskMode::AlphaInverted,
        "luma" => crate::render::MaskMode::Luma,
        "luma_inverted" => crate::render::MaskMode::LumaInverted,
        o => bail!("{}: mask_mode '{}' must be alpha, alpha_inverted, luma or luma_inverted", ls.path, o),
    };
    if ls.obj.contains_key("mask") && mask.is_empty() {
        bail!("{}: 'mask' is empty", ls.path);
    }
    let filters = parse_filters(ls, ctx)?;
    let kind = if !mask.is_empty() || blend != BlendMode::SourceOver || filters.is_some() {
        NodeKind::Comp(Box::new(crate::render::Comp {
            blend,
            mask: if mask.is_empty() { None } else { Some(vec![Node::group(-px, -py, mask)]) },
            mask_mode,
            filters: filters.map(Box::new),
        }))
    } else {
        NodeKind::Group
    };
    let mut node = Node::new(kind, x, y);
    node.base.blur = ls.f("blur", 0.0)?.max(0.0);
    node.children = vec![Node::group(-px, -py, children)];
    if start.is_some() || speed != 1.0 || looped.is_some() {
        node.child_time = Some(crate::render::TimeMap { offset: start.unwrap_or(0.0), speed, looped });
    }
    apply_common(&mut node, ls, ctx, None, 200.0 * ctx.unit)?;
    Ok(node)
}

/// Replace {i} (1-based), {i0} (0-based) and {n} in every string of a layer template.
fn template_json(v: &Value, i: usize, n: usize) -> Value {
    match v {
        Value::String(s) => Value::String(s.replace("{i}", &(i + 1).to_string()).replace("{i0}", &i.to_string()).replace("{n}", &n.to_string())),
        Value::Array(a) => Value::Array(a.iter().map(|x| template_json(x, i, n)).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), template_json(x, i, n))).collect()),
        o => o.clone(),
    }
}

/// `repeat`: `count` copies of `layer`, arranged in a row, grid or circle, with per-copy offsets
/// (`rotate`, `scale_step`, `opacity_step`, `delay`) and per-copy values from `vary`.
pub fn build_repeat(ls: &LayerSpec, ctx: &BuildCtx) -> Result<Node> {
    let p = &ls.path;
    let tpl = ls.obj.get("layer").and_then(|v| v.as_object()).ok_or_else(|| anyhow!("{}: 'layer' must be a layer object", p))?;
    let n = ls.get::<usize>("count")?.ok_or_else(|| anyhow!("{}: missing 'count'", p))?;
    if n == 0 || n > 500 {
        bail!("{}: count must be within 1..500, got {}", p, n);
    }
    let center = ls.get::<[f32; 2]>("center")?.unwrap_or([0.5, 0.5]);
    let arrange = ls.s("arrange")?.unwrap_or_else(|| if ls.has("cols") { "grid".into() } else { "row".into() });
    let cols = ls.get::<usize>("cols")?.unwrap_or(n).max(1);
    let dx = ls.f("dx", 0.12)?;
    let dy = ls.f("dy", 0.08)?;
    let radius = ls.len("radius", 300.0, ctx.unit, ctx.w.min(ctx.h))?;
    let start_angle = ls.f("start_angle", -90.0)?;
    let sweep = ls.f("sweep", 360.0)?;
    let orient = ls.b("orient", false)?;
    let rotate = ls.f("rotate", 0.0)?;
    let scale_step = ls.f("scale_step", 0.0)?;
    let opacity_step = ls.f("opacity_step", 0.0)?;
    let delay = ls.f("delay", 0.0)?;
    let vary = match ls.obj.get("vary") {
        None => serde_json::Map::new(),
        Some(Value::Object(m)) => {
            for (k, v) in m {
                if !v.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
                    bail!("{}: vary.{} must be a non-empty array of values (cycled per copy)", p, k);
                }
            }
            m.clone()
        }
        Some(_) => bail!("{}: 'vary' must be an object {{\"field\": [values per copy]}}", p),
    };
    let rows = n.div_ceil(cols);
    let mut kids = Vec::new();
    for i in 0..n {
        let mut obj = match template_json(&Value::Object(tpl.clone()), i, n) {
            Value::Object(m) => m,
            _ => unreachable!(),
        };
        for (k, vals) in &vary {
            let a = vals.as_array().unwrap();
            obj.insert(k.clone(), a[i % a.len()].clone());
        }
        let (x, y, ang) = match arrange.as_str() {
            "row" => (center[0] + (i as f32 - (n - 1) as f32 / 2.0) * dx, center[1], 0.0),
            "column" => (center[0], center[1] + (i as f32 - (n - 1) as f32 / 2.0) * dy, 0.0),
            "grid" => {
                let (c, r) = ((i % cols) as f32, (i / cols) as f32);
                let row_n = if i / cols == rows - 1 { n - (rows - 1) * cols } else { cols };
                (center[0] + (c - (row_n - 1) as f32 / 2.0) * dx, center[1] + (r - (rows - 1) as f32 / 2.0) * dy, 0.0)
            }
            "circle" => {
                let step = if (sweep - 360.0).abs() < 1e-3 { sweep / n as f32 } else { sweep / (n.max(2) - 1) as f32 };
                let a = start_angle + step * i as f32;
                let (s, c) = a.to_radians().sin_cos();
                (center[0] + c * radius / ctx.w, center[1] + s * radius / ctx.h, a + 90.0)
            }
            o => bail!("{}: arrange '{}' must be row, column, grid or circle", p, o),
        };
        let num = |o: &serde_json::Map<String, Value>, k: &str, d: f64| o.get(k).and_then(|v| v.as_f64()).unwrap_or(d);
        obj.insert("x".into(), x.into());
        obj.insert("y".into(), y.into());
        let rot = num(&obj, "rotation", 0.0) + (rotate * i as f32) as f64 + if orient { ang as f64 } else { 0.0 };
        if rot != 0.0 {
            obj.insert("rotation".into(), rot.into());
        }
        if scale_step != 0.0 {
            obj.insert("scale".into(), (num(&obj, "scale", 1.0) * (1.0 + scale_step as f64 * i as f64)).max(0.0).into());
        }
        if opacity_step != 0.0 {
            obj.insert("opacity".into(), (num(&obj, "opacity", 1.0) + opacity_step as f64 * i as f64).clamp(0.0, 1.0).into());
        }
        let cl = LayerSpec::parse(&Value::Object(obj), &format!("{}.layer#{}", p, i))?;
        let d = delay * i as f32;
        let node = if d > 0.0 {
            let mut cctx = ctx.clone();
            cctx.scene_dur = (ctx.scene_dur - d).max(0.05);
            cctx.time_base = ctx.time_base + d * ctx.time_scale;
            let mut g = Node::group(0.0, 0.0, vec![build_layer(&cl, &cctx)?]);
            g.child_time = Some(crate::render::TimeMap { offset: d, speed: 1.0, looped: None });
            g.start = d;
            g
        } else {
            build_layer(&cl, ctx)?
        };
        kids.push(node);
    }
    // The repeat itself behaves like a group around the canvas centre (x/y/keyframes move all).
    let pivot = ls.get::<[f32; 2]>("pivot")?.unwrap_or(center);
    let (px, py) = (pivot[0] * ctx.w, pivot[1] * ctx.h);
    let mut node = Node::new(NodeKind::Group, ls.f("x", pivot[0])? * ctx.w, ls.f("y", pivot[1])? * ctx.h);
    node.children = vec![Node::group(-px, -py, kids)];
    apply_common(&mut node, ls, ctx, None, 200.0 * ctx.unit)?;
    Ok(node)
}

/// `path`: SVG path data drawn with fill/stroke, optional draw-on, dashes, an arrowhead and a
/// morph into `morph_to` (animate the `morph` property 0 -> 1).
pub fn build_path(ls: &LayerSpec, ctx: &BuildCtx) -> Result<Node> {
    let u = ctx.unit;
    let p = &ls.path;
    let coords = ls.s("coords")?.unwrap_or_else(|| if ls.has("viewbox") { "viewbox".into() } else { "units".into() });
    let read = |key: &str| -> Result<Option<Vec<svgpath::Sub>>> {
        if let Some(d) = ls.s(key)? {
            return Ok(Some(svgpath::parse(&d).map_err(|e| anyhow!("{}: {}: {}", p, key, e))?));
        }
        Ok(None)
    };
    let mut a = match read("d")? {
        Some(s) => s,
        None => {
            let pts = ls.get::<Vec<[f32; 2]>>("points")?.ok_or_else(|| anyhow!("{}: needs 'd' (SVG path data) or 'points'", p))?;
            if pts.len() < 2 {
                bail!("{}: 'points' needs at least 2 points", p);
            }
            let pts: Vec<svgpath::P> = pts.iter().map(|q| (q[0], q[1])).collect();
            let closed = ls.b("closed", false)?;
            if ls.b("smooth", true)? {
                svgpath::through_points(&pts, closed)
            } else {
                let mut d = format!("M{} {}", pts[0].0, pts[0].1);
                for q in &pts[1..] {
                    d += &format!(" L{} {}", q.0, q.1);
                }
                if closed {
                    d += " Z";
                }
                svgpath::parse(&d)?
            }
        }
    };
    let mut b = read("morph_to")?;
    if let Some(bb) = b.as_mut() {
        svgpath::equalize(&mut a, bb).map_err(|e| anyhow!("{}: {}", p, e))?;
    }
    // Map path coordinates to px around the node origin.
    let (ax, ay) = (ls.f("x", 0.5)? * ctx.w, ls.f("y", 0.5)? * ctx.h);
    let (node_x, node_y, f): (f32, f32, Box<dyn Fn(svgpath::P) -> svgpath::P>) = match coords.as_str() {
        "units" => (ax, ay, Box::new(move |(x, y)| (x * u, y * u))),
        "canvas" => {
            let (w, h) = (ctx.w, ctx.h);
            (0.0, 0.0, Box::new(move |(x, y)| (x * w, y * h)))
        }
        "viewbox" => {
            let vb = ls.get::<[f32; 4]>("viewbox")?.ok_or_else(|| anyhow!("{}: coords 'viewbox' needs viewbox [x, y, w, h]", p))?;
            if vb[2] <= 0.0 || vb[3] <= 0.0 {
                bail!("{}: viewbox width and height must be > 0", p);
            }
            let k = if ls.has("w") {
                ls.len("w", 400.0, u, ctx.w)? / vb[2]
            } else if ls.has("h") {
                ls.len("h", 400.0, u, ctx.h)? / vb[3]
            } else {
                400.0 * u / vb[2].max(vb[3])
            };
            let (cx, cy) = (vb[0] + vb[2] / 2.0, vb[1] + vb[3] / 2.0);
            (ax, ay, Box::new(move |(x, y)| ((x - cx) * k, (y - cy) * k)))
        }
        o => bail!("{}: coords '{}' must be units, canvas or viewbox", p, o),
    };
    let a = svgpath::map(&a, &f);
    let b = b.map(|bb| svgpath::map(&bb, &f));
    let color = ls.s("color")?;
    let stroke_c = ls.s("stroke")?;
    let (x0, y0, x1, y1) = svgpath::bounds(&a);
    let fill = if let Some(g) = ls.get::<Vec<String>>("gradient")? {
        let cols: Result<Vec<Rgba>> = g.iter().map(|c| ctx.color(c)).collect();
        Some(Fill::Linear { x0: 0.0, y0, x1: 0.0, y1, stops: even_stops(&cols?) })
    } else if color.is_some() || stroke_c.is_none() {
        let c = color.as_deref().unwrap_or("accent");
        if c == "none" { None } else { Some(Fill::Solid(ctx.color(c)?)) }
    } else {
        None
    };
    let _ = x0 + x1;
    let stroke = match stroke_c.as_deref() {
        Some("none") | None => None,
        Some(c) => Some(StrokeStyle { color: ctx.color(c)?, width: ls.f("stroke_width", 6.0)? * u }),
    };
    if fill.is_none() && stroke.is_none() {
        bail!("{}: path draws nothing (set color and/or stroke)", p);
    }
    let even_odd = match ls.s("fill_rule")?.as_deref().unwrap_or("nonzero") {
        "nonzero" => false,
        "evenodd" => true,
        o => bail!("{}: fill_rule '{}' must be nonzero or evenodd", p, o),
    };
    let draw_on = ls.b("draw_on", false)?;
    let dash = ls.get::<[f32; 2]>("dash")?.map(|d| vec![d[0] * u, d[1] * u]);
    let arrow = ls.f("arrow", 0.0)? * u;
    if ls.b("sketchy", false)? && b.is_none() {
        // Hand-drawn look: flatten and reuse the shape jitter.
        let polys: Vec<shape::Poly> = svgpath::flatten(&a, 6.0 * u).into_iter().map(|(pts, closed)| shape::Poly { pts, closed }).collect();
        let mut n = shape_node(&polys, fill, stroke, true, draw_on, ctx);
        if let NodeKind::Shape { even_odd: eo, .. } = &mut n.kind {
            *eo = even_odd;
        }
        n.base.x = node_x;
        n.base.y = node_y;
        apply_common(&mut n, ls, ctx, None, (y1 - y0).abs())?;
        return Ok(n);
    }
    let mp = crate::render::MorphPath { b: b.unwrap_or_else(|| a.clone()), a, fill, stroke, even_odd, draw_on, dash, arrow, butt: false };
    let mut n = Node::new(NodeKind::Morph(Arc::new(mp)), node_x, node_y);
    apply_common(&mut n, ls, ctx, None, (y1 - y0).abs())?;
    Ok(n)
}

fn colors_list(ls: &LayerSpec, k: &str, ctx: &BuildCtx, default: &[&str]) -> Result<Vec<Rgba>> {
    let v: Vec<String> = ls
        .get::<Vec<String>>(k)?
        .unwrap_or_else(|| default.iter().map(|s| s.to_string()).collect());
    if v.is_empty() {
        bail!("{}: '{}' must contain at least one colour", ls.path, k);
    }
    v.iter()
        .map(|c| ctx.color(c).with_context(|| format!("{}: {}", ls.path, k)))
        .collect()
}

pub fn even_stops(cols: &[Rgba]) -> Vec<(f32, Rgba)> {
    let n = cols.len();
    cols.iter()
        .enumerate()
        .map(|(i, c)| (if n == 1 { 0.0 } else { i as f32 / (n - 1) as f32 }, *c))
        .collect()
}

/// Linear gradient across the whole canvas, CSS angle convention (180 = top to bottom).
pub fn canvas_gradient(w: f32, h: f32, angle: f32, cols: &[Rgba]) -> Fill {
    let a = angle.to_radians();
    let (dx, dy) = (a.sin(), -a.cos());
    let l = (w * dx.abs() + h * dy.abs()) / 2.0;
    let (cx, cy) = (w / 2.0, h / 2.0);
    Fill::Linear {
        x0: cx - dx * l,
        y0: cy - dy * l,
        x1: cx + dx * l,
        y1: cy + dy * l,
        stops: even_stops(cols),
    }
}

pub fn load_image(path: &Path) -> Result<Pixmap> {
    let img = image::open(path)
        .with_context(|| format!("cannot open image {}", path.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let mut data = img.into_raw();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u32;
        for c in 0..3 {
            px[c] = ((px[c] as u32 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w, h).unwrap())
        .ok_or_else(|| anyhow!("bad image size {}", path.display()))
}

/// Build a primitive layer into a node positioned on the canvas.
pub fn build_primitive(ls: &LayerSpec, ctx: &BuildCtx) -> Result<Node> {
    let u = ctx.unit;
    let x = ls.f("x", 0.5)? * ctx.w;
    let y = ls.f("y", 0.5)? * ctx.h;
    let p = &ls.path;
    let mut size_hint = 100.0 * u;
    let mut node = match ls.ty.as_str() {
        "solid" => Node::new(NodeKind::FullFill(Fill::Solid(ctx.color(&ls.req_s("color")?)?)), 0.0, 0.0),
        "gradient" => {
            let cols = colors_list(ls, "colors", ctx, &[])?;
            let kind = ls.s("kind")?.unwrap_or_else(|| "linear".into());
            let fill = match kind.as_str() {
                "linear" => canvas_gradient(ctx.w, ctx.h, ls.f("angle", 180.0)?, &cols),
                "radial" => {
                    let c = ls.get::<[f32; 2]>("center")?.unwrap_or([0.5, 0.4]);
                    Fill::Radial {
                        cx: c[0] * ctx.w,
                        cy: c[1] * ctx.h,
                        r: ls.f("radius", 0.8)? * ctx.w.max(ctx.h),
                        stops: even_stops(&cols),
                    }
                }
                _ => bail!("{}: gradient kind must be linear or radial", p),
            };
            Node::new(NodeKind::FullFill(fill), 0.0, 0.0)
        }
        "shape" => {
            let n = build_shape(ls, ctx)?;
            size_hint = if ls.obj.contains_key("h") { ls.len("h", 100.0, u, ctx.h)? } else { ls.len("r", 100.0, u, ctx.w.min(ctx.h))? };
            Node { base: crate::timeline::PropState { x, y, ..n.base }, ..n }
        }
        "text" => {
            let txt = ctx.template(&ls.req_s("text")?);
            let font = ctx.fonts.get(&ls.s("font")?.unwrap_or_else(|| "body".into()))?;
            let size = ls.f("size", 48.0)? * u;
            let color = ctx.color(&ls.s("color")?.unwrap_or_else(|| "text".into()))?;
            let max_frac = ls.f("max_width", 0.84)?;
            if max_frac > 1.0 {
                ctx.warn(format!("text max_width {max_frac} is a fraction of the canvas width (0..1), so the text never wraps"));
            }
            let max_w = max_frac * ctx.w;
            let mut o = text::TextOpts::new(font, size, color, max_w);
            o.align = Align::parse(&ls.s("align")?.unwrap_or_else(|| "center".into()));
            o.uppercase = ls.b("uppercase", false)?;
            o.tracking = ls.f("tracking", 0.0)?;
            o.split = text::Split::parse(&ls.s("animate")?.unwrap_or_else(|| "block".into()));
            if ls.b("markup", ctx.style.typo.markup)? {
                o.markup = Some(ctx.color(&ls.s("emphasis")?.unwrap_or_else(|| ctx.style.typo.emphasis_color.clone()))?);
            }
            if let Some(g) = ls.s("glow")? {
                o.glow = Some((ctx.color(&g)?, 18.0, 1.0));
            }
            let mut e = EnterSpec::from_style(ctx.style, ls.f("start", 0.0)?)?;
            e.kind = if o.split == text::Split::Block { "none".into() } else { ctx.style.motion.enter.clone() };
            if let Some(v) = ls.obj.get("enter") {
                e = EnterSpec::parse(Some(v), &e, p)?;
            }
            if e.kind == "write" {
                o.split = text::Split::Chars;
            }
            let tb = text::text_block(&txt, &o, &e, ctx);
            size_hint = tb.h;
            let mut n = tb.node;
            // Alignment anchors the block edge at x for left/right aligned text.
            let ax = match o.align {
                Align::Left => x + tb.w / 2.0,
                Align::Right => x - tb.w / 2.0,
                Align::Center => x,
            };
            n.base.x = ax;
            // `anchor` pins the block's top or bottom edge at y instead of its centre, so a
            // paragraph of unknown line count can hang from a fixed line.
            n.base.y = match ls.s("anchor")?.as_deref() {
                None | Some("center") => y,
                Some("top") => y + tb.h / 2.0,
                Some("bottom") => y - tb.h / 2.0,
                Some(o) => bail!("{}: text anchor '{}' must be top, center or bottom", p, o),
            };
            // Enter already applied inside text_block; strip it from common processing.
            let mut ls2 = LayerSpec { ty: ls.ty.clone(), path: ls.path.clone(), obj: ls.obj.clone() };
            ls2.obj.remove("enter");
            apply_common(&mut n, &ls2, ctx, None, size_hint)?;
            return Ok(n);
        }
        "image" => {
            let rel = ls.req_s("path")?;
            let path = if Path::new(&rel).is_absolute() { rel.clone().into() } else { ctx.spec_dir.join(&rel) };
            let img = load_image(&path).with_context(|| p.clone())?;
            let (iw, ih) = (img.width() as f32, img.height() as f32);
            let bw = ls.f("w", 600.0)? * u;
            let bh = ls.f("h", bw / u * ih / iw)? * u;
            let fit = ls.s("fit")?.unwrap_or_else(|| "cover".into());
            let k = if fit == "contain" { (bw / iw).min(bh / ih) } else { (bw / iw).max(bh / ih) };
            let (sw, sh) = ((iw * k).round().max(1.0) as u32, (ih * k).round().max(1.0) as u32);
            let mut scaled = Pixmap::new(sw, sh).unwrap();
            scaled.draw_pixmap(0, 0, img.as_ref(), &tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() }, tiny_skia::Transform::from_scale(k, k), None);
            // Crop to the box (cover) and round corners.
            let cw = (bw.min(sw as f32)) as u32;
            let ch = (bh.min(sh as f32)) as u32;
            let cx0 = (sw - cw) / 2;
            let cy0 = (sh - ch) / 2;
            let mut out = scaled.clone_rect(tiny_skia::IntRect::from_xywh(cx0 as i32, cy0 as i32, cw, ch).unwrap()).unwrap();
            let radius = ls.f("radius", 0.0)? * u;
            if radius > 0.0 {
                let mut mask = tiny_skia::Mask::new(cw, ch).unwrap();
                if let Some(path) = crate::render::rrect_path(0.0, 0.0, cw as f32, ch as f32, radius) {
                    mask.fill_path(&path, tiny_skia::FillRule::Winding, true, tiny_skia::Transform::identity());
                    out.apply_mask(&mask);
                }
            }
            size_hint = ch as f32;
            Node::new(NodeKind::Sprite { sprite: Arc::new(Sprite { soft: false, ox: cw as f32 / 2.0, oy: ch as f32 / 2.0, pix: out }), reveal: crate::render::Reveal::None, blend: BlendMode::SourceOver }, x, y)
        }
        "path" => return build_path(ls, ctx),
        "video" => {
            let rel = ls.req_s("path")?;
            let path: std::path::PathBuf = if Path::new(&rel).is_absolute() { rel.clone().into() } else { ctx.spec_dir.join(&rel) };
            let info = crate::media::probe(&path).with_context(|| p.clone())?;
            if !info.has_video {
                bail!("{}: {} has no video stream (use a track for audio files)", p, path.display());
            }
            let (iw, ih) = (info.width as f32, info.height as f32);
            let bw = ls.len("w", ctx.w / u, u, ctx.w)?;
            let bh = if ls.has("h") { ls.len("h", 0.0, u, ctx.h)? } else if ls.has("w") { bw * ih / iw } else { ctx.h };
            let fit = ls.s("fit")?.unwrap_or_else(|| "cover".into());
            let cover = match fit.as_str() {
                "cover" => true,
                "contain" => false,
                o => bail!("{}: fit '{}' must be cover or contain", p, o),
            };
            let (dw, dh) = if cover { (bw, bh) } else { let k = (bw / iw).min(bh / ih); (iw * k, ih * k) };
            let even = |v: f32| ((v.round() as u32).max(2) + 1) & !1;
            let (dw, dh) = (even(dw), even(dh));
            let speed = ls.f("speed", 1.0)?;
            if !(0.1..=10.0).contains(&speed) {
                bail!("{}: speed must be within 0.1..10, got {}", p, speed);
            }
            let trim = ls.f("trim", 0.0)?.max(0.0);
            let looped = ls.b("loop", false)?;
            let fps = ctx.fps;
            let stream = crate::media::VideoStream::new(path.clone(), &info, dw, dh, cover, fps, speed, trim, looped, p.clone())
                .with_context(|| p.clone())?;
            let t0 = ls.f("start", 0.0)?;
            let volume = ls.f("volume", 0.0)?;
            if volume > 0.0 {
                if !info.has_audio {
                    ctx.warn(format!("{}: volume set but {} has no audio", p, path.display()));
                } else if ctx.looping || looped {
                    ctx.warn(format!("{}: clip audio is not played inside loops", p));
                } else {
                    let end = ls.get::<f32>("end")?.unwrap_or(ctx.scene_dur).min(ctx.scene_dur);
                    let local = (end - t0).max(0.0);
                    ctx.tracks.borrow_mut().push(crate::audio::TrackPlan {
                        path: path.clone(),
                        start: ctx.time_base + t0 * ctx.time_scale,
                        trim,
                        dur: Some(local * ctx.time_scale),
                        volume,
                        fade_in: 0.02,
                        fade_out: 0.05,
                        role: crate::audio::Role::Sfx,
                        looped: false,
                        tempo: speed / ctx.time_scale,
                    });
                }
            }
            let radius = ls.f("radius", 0.0)? * u;
            size_hint = dh as f32;
            Node::new(NodeKind::Video { stream: Arc::new(stream), t0, fps: fps as f32, radius }, x, y)
        }
        "script" => {
            let src = match (ls.obj.get("code"), ls.s("file")?) {
                (Some(Value::String(c)), None) => c.clone(),
                // An array of lines is easier to write inside JSON than one long string.
                (Some(Value::Array(lines)), None) => lines
                    .iter()
                    .map(|l| l.as_str().map(|s| s.to_string()).ok_or_else(|| anyhow!("{}: code lines must be strings", p)))
                    .collect::<Result<Vec<_>>>()?
                    .join("
"),
                (None, Some(f)) => {
                    let path = if Path::new(&f).is_absolute() { f.clone().into() } else { ctx.spec_dir.join(&f) };
                    std::fs::read_to_string(&path).with_context(|| format!("{}: cannot read script {}", p, path.display()))?
                }
                (Some(_), Some(_)) => bail!("{}: give either 'code' or 'file', not both", p),
                (Some(_), None) => bail!("{}: 'code' must be a string or an array of lines", p),
                (None, None) => bail!("{}: needs 'code' (string or array of lines) or 'file' (.rhai path)", p),
            };
            let params = ls.obj.get("params").map(crate::script::to_dynamic).unwrap_or_else(|| crate::script::to_dynamic(&Value::Object(Default::default())));
            let layer = crate::script::ScriptLayer::new(crate::script::ScriptInit {
                label: p.clone(),
                source: src,
                params,
                palette: ctx.style.palette.clone(),
                fonts: [ctx.fonts.heading.clone(), ctx.fonts.body.clone(), ctx.fonts.accent.clone()],
                w: ctx.w,
                h: ctx.h,
                unit: ctx.unit,
                duration: ctx.scene_dur,
                seed: ls.get::<u64>("seed")?.unwrap_or(ctx.seed as u64 ^ (ctx.scene_idx as u64 * 0x9E37)),
            })?;
            // Scripts draw in canvas px; wrap them so x/y/rotation/scale act around the canvas
            // centre (x = 0.5 leaves the drawing where the script put it).
            let inner = Node::new(NodeKind::Script(Arc::new(layer)), -ctx.w / 2.0, -ctx.h / 2.0);
            Node::group(x, y, vec![inner])
        }
        "group" | "repeat" => return build_layer(ls, ctx),
        "particles" => {
            let kind = particles::PKind::parse(&ls.s("kind")?.unwrap_or_else(|| "dot".into())).map_err(|e| anyhow!("{}: {}", p, e))?;
            let area = ls.get::<[f32; 4]>("area")?.unwrap_or([0.0, 0.0, 1.0, 1.0]);
            let burst = ls.b("burst", false)?;
            let sz = ls.get::<[f32; 2]>("size")?.unwrap_or([4.0, 10.0]);
            let ps = particles::Particles {
                kind,
                count: ls.get::<usize>("count")?.unwrap_or(40).min(2000),
                area: (area[0] * ctx.w, area[1] * ctx.h, area[2] * ctx.w, area[3] * ctx.h),
                colors: colors_list(ls, "colors", ctx, &["accent"])?,
                size: (sz[0] * u, sz[1] * u),
                speed: ls.f("speed", 40.0)? * u,
                angle: ls.f("angle", -90.0)?,
                spread: ls.f("spread", if burst { 360.0 } else { 30.0 })?,
                seed: ls.get::<u32>("seed")?.unwrap_or(ctx.seed.wrapping_add(ctx.scene_idx as u32 * 13)),
                twinkle: ls.f("twinkle", 0.0)?,
                burst,
                gravity: ls.f("gravity", 0.0)? * u,
                life: ls.f("life", 1.6)?,
                t0: ls.f("start", 0.0)?,
            };
            Node::new(NodeKind::Particles(Arc::new(ps)), 0.0, 0.0)
        }
        "pattern" => {
            let kind = ls.req_s("pattern")?;
            let color = ctx.color(&ls.s("color")?.unwrap_or_else(|| "text@0.1".into()))?;
            if kind == "perspective_grid" {
                let g = pattern::PerspGrid {
                    color,
                    horizon: ls.f("horizon", 0.6)?,
                    spacing: ls.f("spacing", 120.0)? * u,
                    speed: ls.f("speed", 1.0)?,
                    thickness: ls.f("thickness", 2.5)? * u,
                    glow: ls.b("glow", true)?,
                    verticals: None,
                };
                let mut g = g;
                g.prepare(ctx.w as u32, ctx.h as u32);
                Node::new(NodeKind::Grid(Arc::new(g)), 0.0, 0.0)
            } else {
                let tile = pattern::tile(&kind, color, ls.f("spacing", 60.0)? * u, ls.f("thickness", 2.0)? * u, ctx.seed)
                    .map_err(|e| anyhow!("{}: {}", p, e))?;
                Node::new(
                    NodeKind::Tiled { tile: Arc::new(tile), vx: ls.f("vx", 0.0)? * u, vy: ls.f("vy", 0.0)? * u, blend: BlendMode::SourceOver },
                    0.0,
                    0.0,
                )
            }
        }
        "timecode" => {
            let font = ctx.fonts.get(&ls.s("font")?.unwrap_or_else(|| "accent".into()))?;
            let size = ls.f("size", 40.0)? * u;
            let color = ctx.color(&ls.s("color")?.unwrap_or_else(|| "text".into()))?;
            let align = match ls.s("align")?.as_deref() { Some("left") => -1, Some("right") => 1, _ => 0 };
            let c = counter_data(&font, size, color, "0123456789:", 0.0, 0.0, 0, "", "", false, align, true, ls.f("from", 0.0)? as f64);
            Node::new(NodeKind::Counter(Arc::new(c)), x, y)
        }
        other => bail!("{}: '{}' is not a primitive layer", p, other),
    };
    apply_common(&mut node, ls, ctx, None, size_hint)?;
    Ok(node)
}

#[allow(clippy::too_many_arguments)]
pub fn counter_data(
    font: &Arc<Font>,
    size: f32,
    color: Rgba,
    extra: &str,
    from: f64,
    to: f64,
    decimals: usize,
    prefix: &str,
    suffix: &str,
    thousands: bool,
    align: i8,
    timecode: bool,
    tc_from: f64,
) -> CounterData {
    let mut chars: Vec<char> = "0123456789.,-".chars().collect();
    for c in extra.chars().chain(prefix.chars()).chain(suffix.chars()) {
        if !chars.contains(&c) {
            chars.push(c);
        }
    }
    let mut glyphs = Vec::new();
    let mut digit_w: f32 = 0.0;
    for c in chars {
        let s = c.to_string();
        let (sp, w, _) = text::label_sprite(font, &s, size, color, 0.0, false);
        if c.is_ascii_digit() {
            digit_w = digit_w.max(w);
        }
        glyphs.push((c, sp, w));
    }
    CounterData {
        glyphs,
        digit_w,
        from: if timecode { tc_from } else { from },
        to,
        decimals,
        prefix: prefix.to_string(),
        suffix: suffix.to_string(),
        thousands,
        align,
        timecode,
    }
}

pub const SHAPE_NAMES: &[&str] = &["rect", "frame", "circle", "ellipse", "ring", "line", "triangle", "star", "polygon", "blob", "squiggle"];

/// Geometry for a `shape` layer, centred on the origin (sizes in units).
pub fn build_shape(ls: &LayerSpec, ctx: &BuildCtx) -> Result<Node> {
    use shape::*;
    let u = ctx.unit;
    let kind = ls.req_s("shape")?;
    // w/h accept units or canvas percentages ("100%" of width / height).
    let w = ls.len("w", 200.0, u, ctx.w)?;
    let h = if ls.obj.contains_key("h") { ls.len("h", 0.0, u, ctx.h)? } else { w };
    let r = if ls.obj.contains_key("r") { ls.len("r", 0.0, u, ctx.w.min(ctx.h))? } else { w / 2.0 };
    let mut stroke_only = false;
    let polys: Vec<Poly> = match kind.as_str() {
        "rect" => vec![Poly { pts: rrect_pts(-w / 2.0, -h / 2.0, w, h, ls.f("radius", 0.0)? * u), closed: true }],
        "frame" => {
            // Border inset from the canvas edges (ignores x/y/w/h).
            stroke_only = true;
            let inset = ls.f("inset", 40.0)? * u;
            let (fw, fh) = (ctx.w - inset * 2.0, ctx.h - inset * 2.0);
            vec![Poly { pts: rrect_pts(-fw / 2.0, -fh / 2.0, fw, fh, ls.f("radius", 0.0)? * u), closed: true }]
        }
        "circle" => {
            let slices = ls.get::<usize>("slices")?.unwrap_or(0);
            if slices > 0 { sun_polys(r, slices) } else { vec![Poly { pts: circle_pts(0.0, 0.0, r, r, 96), closed: true }] }
        }
        "ellipse" => vec![Poly { pts: circle_pts(0.0, 0.0, w / 2.0, h / 2.0, 96), closed: true }],
        "ring" => {
            stroke_only = true;
            vec![Poly { pts: circle_pts(0.0, 0.0, r, r, 96), closed: true }]
        }
        "line" => {
            stroke_only = true;
            let x0 = ls.f("x", 0.5)? * ctx.w;
            let y0 = ls.f("y", 0.5)? * ctx.h;
            let x2 = ls.f("x2", ls.f("x", 0.5)? + 0.2)? * ctx.w - x0;
            let y2 = ls.f("y2", ls.f("y", 0.5)?)? * ctx.h - y0;
            vec![Poly { pts: vec![(0.0, 0.0), (x2, y2)], closed: false }]
        }
        "triangle" => vec![Poly { pts: vec![(0.0, -r), (r * 0.866, r * 0.5), (-r * 0.866, r * 0.5)], closed: true }],
        "star" => vec![Poly { pts: star_pts(r, ls.get::<usize>("points")?.unwrap_or(5), ls.f("inner", 0.45)?), closed: true }],
        "polygon" => {
            if let Some(pts) = ls.get::<Vec<[f32; 2]>>("points")? {
                vec![Poly { pts: pts.iter().map(|p| (p[0] * u, p[1] * u)).collect(), closed: true }]
            } else {
                let n = ls.get::<usize>("sides")?.unwrap_or(6).max(3);
                vec![Poly { pts: circle_pts(0.0, 0.0, r, r, n), closed: true }]
            }
        }
        "blob" => vec![Poly { pts: blob_pts(r, ctx.seed.wrapping_add(ls.f("x", 0.0)?.to_bits())), closed: true }],
        "squiggle" => {
            stroke_only = true;
            let pts = (0..=40).map(|i| {
                let t = i as f32 / 40.0;
                (-w / 2.0 + w * t, (t * std::f32::consts::TAU * 2.5).sin() * h * 0.5)
            }).collect();
            vec![Poly { pts, closed: false }]
        }
        other => bail!("{}: unknown shape '{}'. Valid: {}", ls.path, other, SHAPE_NAMES.join(", ")),
    };
    let color = ls.s("color")?;
    let stroke_c = ls.s("stroke")?;
    let sw = ls.f("stroke_width", 6.0)? * u;
    let fill = if stroke_only {
        None
    } else if ls.b("soft", false)? {
        // Radial falloff: solid at the centre, transparent at the edge (glow blobs).
        let c = ctx.color(color.as_deref().unwrap_or("accent"))?;
        let rr = (w.max(h) / 2.0).max(r);
        Some(Fill::Radial { cx: 0.0, cy: 0.0, r: rr, stops: vec![(0.0, c), (0.55, c.mul_alpha(0.5)), (1.0, c.mul_alpha(0.0))] })
    } else if let Some(g) = ls.get::<Vec<String>>("gradient")? {
        let cols: Result<Vec<Rgba>> = g.iter().map(|c| ctx.color(c)).collect();
        let half = h.max(r * 2.0) / 2.0;
        Some(Fill::Linear { x0: 0.0, y0: -half, x1: 0.0, y1: half, stops: even_stops(&cols?) })
    } else if color.is_some() || stroke_c.is_none() {
        Some(Fill::Solid(ctx.color(color.as_deref().unwrap_or("accent"))?))
    } else {
        None
    };
    let stroke = if stroke_only || stroke_c.is_some() {
        Some(StrokeStyle {
            color: ctx.color(stroke_c.as_deref().or(color.as_deref()).unwrap_or("accent"))?,
            width: sw,
        })
    } else {
        None
    };
    let sketchy = ls.b("sketchy", ctx.style.decor.sketchy)?;
    let node = shape_node(&polys, fill, stroke, sketchy, ls.b("draw_on", false)?, ctx);
    if ls.b("soft", false)? {
        // Big soft gradients are expensive to fill every frame; rasterise once and move the
        // sprite instead (translation-only motion then uses the fast integer blit).
        let half = (w.max(h) / 2.0).max(r).ceil() + 2.0;
        let size = (half * 2.0) as u32;
        let mut pm = Pixmap::new(size, size).unwrap();
        crate::render::render_nodes(&mut pm, &[node], 0.0, tiny_skia::Transform::from_translate(half, half), 1.0,
            &crate::render::Ctx { w: size, h: size });
        return Ok(Node::sprite(Arc::new(Sprite { soft: true, ox: half, oy: half, pix: pm }), 0.0, 0.0));
    }
    Ok(node)
}

pub fn shape_node(polys: &[shape::Poly], fill: Option<Fill>, stroke: Option<StrokeStyle>, sketchy: bool, draw_on: bool, ctx: &BuildCtx) -> Node {
    let length = shape::path_length(polys);
    let paths: Vec<tiny_skia::Path> = if sketchy {
        let amp = 2.6 * ctx.unit;
        let n = if ctx.style.decor.boil_fps > 0.0 { 3 } else { 1 };
        (0..n)
            .filter_map(|k| shape::polys_to_path(polys, Some((amp, ctx.seed.wrapping_add(k * 101 + ctx.scene_idx as u32 * 7)))))
            .collect()
    } else {
        shape::polys_to_path(polys, None).into_iter().collect()
    };
    let paths: Vec<_> = if paths.is_empty() { vec![tiny_skia::PathBuilder::from_rect(tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0).unwrap())] } else { paths };
    Node::new(
        NodeKind::Shape { paths, boil_fps: ctx.style.decor.boil_fps, fill, stroke, draw_on, length: length * 1.1, even_odd: false },
        0.0,
        0.0,
    )
}

/// An icon from the procedural set, `size` px wide, centred on the origin.
pub fn icon_node(name: &str, size: f32, color: Rgba, ctx: &BuildCtx) -> Result<Node> {
    let parts = shape::icon(name).ok_or_else(|| {
        anyhow!("unknown icon '{}'{}. Valid: {}", name, crate::spec::suggest(name, shape::ICON_NAMES.iter().copied()), shape::ICON_NAMES.join(", "))
    })?;
    let k = size / 100.0;
    let mut children = Vec::new();
    for part in parts {
        let polys: Vec<shape::Poly> = part
            .polys
            .iter()
            .map(|p| shape::Poly { pts: p.pts.iter().map(|(x, y)| (x * k, y * k)).collect(), closed: p.closed })
            .collect();
        let (fill, stroke) = match part.mode {
            shape::PartMode::Fill => (Some(Fill::Solid(color)), None),
            shape::PartMode::Stroke(w) => (None, Some(StrokeStyle { color, width: w * k })),
        };
        children.push(shape_node(&polys, fill, stroke, ctx.style.decor.sketchy, false, ctx));
    }
    Ok(Node::group(0.0, 0.0, children))
}
