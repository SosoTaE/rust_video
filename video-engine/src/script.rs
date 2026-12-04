//! `script` layers: procedural drawing in Rhai (a small sandboxed scripting language written in
//! Rust) for things JSON can't describe, such as simulations, generative art, physics and
//! data-driven motion.
//!
//! Model:
//! - The script's top-level code runs once per frame with `t` (layer-local seconds) in scope and
//!   calls canvas-style drawing functions. Those record commands, which the renderer draws through
//!   the node's transform and opacity.
//! - An optional `fn setup()` / `fn setup(params)` runs once at compile time. Its return value is
//!   available every frame as the constant `S`. Precompute simulations there.
//! - Frames render in parallel and out of order, so a frame may depend only on `t` and `S`,
//!   never on a previous frame.

use crate::color::{Palette, Rgba};
use crate::render::Sprite;
use crate::timeline::Easing;
use anyhow::{anyhow, bail, Result};
use fontdue::Font;
use rhai::{Array, CallFnOptions, Dynamic, Engine, EvalAltResult, ImmutableString, Map, Scope, AST};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Rect, Stroke, Transform};

type RResult<T> = Result<T, Box<EvalAltResult>>;

enum CmdKind {
    Fill(Path, Rgba),
    Stroke(Path, Rgba, f32),
    Sprite(Arc<Sprite>, f32, f32),
}

struct Cmd {
    kind: CmdKind,
    tf: Transform,
    alpha: f32,
}

#[derive(Clone, Copy)]
struct GState {
    tf: Transform,
    alpha: f32,
    font: usize,
}

struct DrawState {
    g: GState,
    stack: Vec<GState>,
    cmds: Vec<Cmd>,
}

thread_local! {
    static DS: RefCell<DrawState> = RefCell::new(DrawState {
        g: GState { tf: Transform::identity(), alpha: 1.0, font: 0 },
        stack: Vec::new(),
        cmds: Vec::new(),
    });
}

fn emit(kind: CmdKind) {
    DS.with(|d| {
        let mut d = d.borrow_mut();
        let g = d.g;
        if d.cmds.len() < 200_000 {
            d.cmds.push(Cmd { kind, tf: g.tf, alpha: g.alpha });
        }
    });
}

struct Shared {
    palette: Palette,
    /// The style's three fonts first (heading, body, accent), then any font file a script asked for
    /// by name with `font("consola.ttf")`. Indices never change once assigned.
    fonts: RwLock<Vec<Arc<Font>>>,
    font_names: Mutex<HashMap<String, usize>>,
    seed: u64,
    texts: Mutex<HashMap<(usize, String, u32, u32), (Arc<Sprite>, f32)>>,
}

pub struct ScriptLayer {
    engine: Engine,
    ast: AST,
    scope: Scope<'static>,
    /// Ready-to-use scopes (each holds its own copy of S). Rendering threads take one per frame,
    /// so no Rhai value is ever shared between threads (shared values fail with "data race").
    pool: Mutex<Vec<Scope<'static>>>,
    shared: Arc<Shared>,
    failed: AtomicBool,
    label: String,
}

fn num(d: &Dynamic, what: &str) -> RResult<f32> {
    if let Ok(f) = d.as_float() {
        return Ok(f as f32);
    }
    if let Ok(i) = d.as_int() {
        return Ok(i as f32);
    }
    Err(format!("{} must be a number, got {}", what, d.type_name()).into())
}

fn color_of(sh: &Shared, d: &Dynamic) -> RResult<Rgba> {
    let s = d.clone().into_immutable_string().map_err(|t| format!("colour must be a string like \"accent\" or \"#ff8800\", got {}", t))?;
    sh.palette.color(&s).map_err(|e| e.to_string().into())
}

fn pts_of(a: &Array) -> RResult<Vec<(f32, f32)>> {
    let mut out = Vec::with_capacity(a.len());
    // Either [[x, y], [x, y], ...] or a flat [x, y, x, y, ...].
    if a.first().map(|v| v.is_array()).unwrap_or(false) {
        for p in a {
            let p = p.clone().into_array().map_err(|_| "points must all be [x, y]")?;
            if p.len() < 2 {
                return Err("a point needs [x, y]".into());
            }
            out.push((num(&p[0], "x")?, num(&p[1], "y")?));
        }
    } else {
        if a.len() % 2 != 0 {
            return Err("a flat point list needs an even number of values".into());
        }
        for c in a.chunks(2) {
            out.push((num(&c[0], "x")?, num(&c[1], "y")?));
        }
    }
    Ok(out)
}

fn poly_path(pts: &[(f32, f32)], close: bool) -> Option<Path> {
    if pts.len() < 2 {
        return None;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(pts[0].0, pts[0].1);
    for p in &pts[1..] {
        pb.line_to(p.0, p.1);
    }
    if close {
        pb.close();
    }
    pb.finish()
}

fn arc_pts(x: f32, y: f32, r: f32, a0: f32, a1: f32) -> Vec<(f32, f32)> {
    let n = (((a1 - a0).abs() / 4.0).ceil() as usize).clamp(2, 180);
    (0..=n)
        .map(|i| {
            let a = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
            (x + r * a.cos(), y + r * a.sin())
        })
        .collect()
}

fn hash(seed: u64, a: i64, b: i64) -> f32 {
    let mut h = seed ^ 0x9E37_79B9_7F4A_7C15;
    for v in [a as u64, b as u64] {
        h ^= v.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 31)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 29;
    }
    (h >> 40) as f32 / (1u64 << 24) as f32
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn noise2(seed: u64, x: f32, y: f32) -> f32 {
    let (xi, yi) = (x.floor(), y.floor());
    let (fx, fy) = (smooth(x - xi), smooth(y - yi));
    let (xi, yi) = (xi as i64, yi as i64);
    let a = hash(seed, xi, yi);
    let b = hash(seed, xi + 1, yi);
    let c = hash(seed, xi, yi + 1);
    let d = hash(seed, xi + 1, yi + 1);
    let top = a + (b - a) * fx;
    let bot = c + (d - c) * fx;
    top + (bot - top) * fy
}

fn hex(c: Rgba) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b), b(c.a))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let h = h.rem_euclid(360.0) / 60.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    (r + m, g + m, b + m)
}

/// serde_json value -> Rhai value (for `params`).
pub fn to_dynamic(v: &serde_json::Value) -> Dynamic {
    use serde_json::Value as V;
    match v {
        V::Null => Dynamic::UNIT,
        V::Bool(b) => Dynamic::from(*b),
        V::Number(n) => match n.as_i64() {
            Some(i) => Dynamic::from(i),
            None => Dynamic::from_float(n.as_f64().unwrap_or(0.0)),
        },
        V::String(s) => Dynamic::from(s.clone()),
        V::Array(a) => Dynamic::from_array(a.iter().map(to_dynamic).collect()),
        V::Object(m) => {
            let mut map = Map::new();
            for (k, x) in m {
                map.insert(k.as_str().into(), to_dynamic(x));
            }
            Dynamic::from_map(map)
        }
    }
}

fn register_api(engine: &mut Engine, sh: Arc<Shared>, unit: f32) {
    // --- state ---
    engine.register_fn("push", || DS.with(|d| {
        let mut d = d.borrow_mut();
        let g = d.g;
        if d.stack.len() < 256 {
            d.stack.push(g);
        }
    }));
    engine.register_fn("pop", || DS.with(|d| {
        let mut d = d.borrow_mut();
        if let Some(g) = d.stack.pop() {
            d.g = g;
        }
    }));
    engine.register_fn("translate", |x: Dynamic, y: Dynamic| -> RResult<()> {
        let (x, y) = (num(&x, "translate x")?, num(&y, "translate y")?);
        DS.with(|d| {
            let mut d = d.borrow_mut();
            d.g.tf = d.g.tf.pre_translate(x, y);
        });
        Ok(())
    });
    engine.register_fn("rotate", |deg: Dynamic| -> RResult<()> {
        let a = num(&deg, "rotate degrees")?;
        DS.with(|d| {
            let mut d = d.borrow_mut();
            d.g.tf = d.g.tf.pre_rotate(a);
        });
        Ok(())
    });
    engine.register_fn("scale", |s: Dynamic| -> RResult<()> {
        let s = num(&s, "scale")?;
        DS.with(|d| {
            let mut d = d.borrow_mut();
            d.g.tf = d.g.tf.pre_scale(s, s);
        });
        Ok(())
    });
    engine.register_fn("scale", |sx: Dynamic, sy: Dynamic| -> RResult<()> {
        let (sx, sy) = (num(&sx, "scale x")?, num(&sy, "scale y")?);
        DS.with(|d| {
            let mut d = d.borrow_mut();
            d.g.tf = d.g.tf.pre_scale(sx, sy);
        });
        Ok(())
    });
    engine.register_fn("alpha", |a: Dynamic| -> RResult<()> {
        let a = num(&a, "alpha")?.clamp(0.0, 1.0);
        DS.with(|d| d.borrow_mut().g.alpha *= a);
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("font", move |name: ImmutableString| -> RResult<()> {
        let i = match name.as_str() {
            "heading" => 0,
            "body" => 1,
            "accent" => 2,
            file => {
                let mut names = s.font_names.lock().unwrap();
                match names.get(file) {
                    Some(&i) => i,
                    None => {
                        let (f, _) = crate::fonts::resolve(&[file.to_string()])
                            .map_err(|_| format!("font '{}' is not heading, body or accent, and no font file of that name was found", file))?;
                        let mut fonts = s.fonts.write().unwrap();
                        fonts.push(f);
                        let i = fonts.len() - 1;
                        names.insert(file.to_string(), i);
                        i
                    }
                }
            }
        };
        DS.with(|d| d.borrow_mut().g.font = i);
        Ok(())
    });

    // --- shapes ---
    let s = sh.clone();
    engine.register_fn("circle", move |x: Dynamic, y: Dynamic, r: Dynamic, c: Dynamic| -> RResult<()> {
        let r = num(&r, "radius")?;
        if r > 0.0 {
            if let Some(p) = PathBuilder::from_circle(num(&x, "x")?, num(&y, "y")?, r) {
                emit(CmdKind::Fill(p, color_of(&s, &c)?));
            }
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("ring", move |x: Dynamic, y: Dynamic, r: Dynamic, w: Dynamic, c: Dynamic| -> RResult<()> {
        let r = num(&r, "radius")?;
        if r > 0.0 {
            if let Some(p) = PathBuilder::from_circle(num(&x, "x")?, num(&y, "y")?, r) {
                emit(CmdKind::Stroke(p, color_of(&s, &c)?, num(&w, "width")?));
            }
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("ellipse", move |x: Dynamic, y: Dynamic, rx: Dynamic, ry: Dynamic, c: Dynamic| -> RResult<()> {
        let (x, y, rx, ry) = (num(&x, "x")?, num(&y, "y")?, num(&rx, "rx")?, num(&ry, "ry")?);
        if let Some(p) = Rect::from_xywh(x - rx, y - ry, rx * 2.0, ry * 2.0).and_then(PathBuilder::from_oval) {
            emit(CmdKind::Fill(p, color_of(&s, &c)?));
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("rect", move |x: Dynamic, y: Dynamic, w: Dynamic, h: Dynamic, c: Dynamic| -> RResult<()> {
        if let Some(r) = Rect::from_xywh(num(&x, "x")?, num(&y, "y")?, num(&w, "w")?, num(&h, "h")?) {
            emit(CmdKind::Fill(PathBuilder::from_rect(r), color_of(&s, &c)?));
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("rrect", move |x: Dynamic, y: Dynamic, w: Dynamic, h: Dynamic, rad: Dynamic, c: Dynamic| -> RResult<()> {
        if let Some(p) = crate::render::rrect_path(num(&x, "x")?, num(&y, "y")?, num(&w, "w")?, num(&h, "h")?, num(&rad, "radius")?) {
            emit(CmdKind::Fill(p, color_of(&s, &c)?));
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("line", move |x1: Dynamic, y1: Dynamic, x2: Dynamic, y2: Dynamic, w: Dynamic, c: Dynamic| -> RResult<()> {
        let pts = [(num(&x1, "x1")?, num(&y1, "y1")?), (num(&x2, "x2")?, num(&y2, "y2")?)];
        if let Some(p) = poly_path(&pts, false) {
            emit(CmdKind::Stroke(p, color_of(&s, &c)?, num(&w, "width")?));
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("polyline", move |pts: Array, w: Dynamic, c: Dynamic| -> RResult<()> {
        if let Some(p) = poly_path(&pts_of(&pts)?, false) {
            emit(CmdKind::Stroke(p, color_of(&s, &c)?, num(&w, "width")?));
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("polygon", move |pts: Array, c: Dynamic| -> RResult<()> {
        if let Some(p) = poly_path(&pts_of(&pts)?, true) {
            emit(CmdKind::Fill(p, color_of(&s, &c)?));
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("arc", move |x: Dynamic, y: Dynamic, r: Dynamic, a0: Dynamic, a1: Dynamic, w: Dynamic, c: Dynamic| -> RResult<()> {
        let pts = arc_pts(num(&x, "x")?, num(&y, "y")?, num(&r, "radius")?, num(&a0, "start angle")?, num(&a1, "end angle")?);
        if let Some(p) = poly_path(&pts, false) {
            emit(CmdKind::Stroke(p, color_of(&s, &c)?, num(&w, "width")?));
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("pie", move |x: Dynamic, y: Dynamic, r: Dynamic, a0: Dynamic, a1: Dynamic, c: Dynamic| -> RResult<()> {
        let (cx, cy) = (num(&x, "x")?, num(&y, "y")?);
        let mut pts = vec![(cx, cy)];
        pts.extend(arc_pts(cx, cy, num(&r, "radius")?, num(&a0, "start angle")?, num(&a1, "end angle")?));
        if let Some(p) = poly_path(&pts, true) {
            emit(CmdKind::Fill(p, color_of(&s, &c)?));
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("path", move |d: ImmutableString, c: Dynamic| -> RResult<()> {
        let subs = crate::layers::svgpath::parse(&d).map_err(|e| e.to_string())?;
        if let Some(p) = crate::layers::svgpath::to_path(&subs) {
            emit(CmdKind::Fill(p, color_of(&s, &c)?));
        }
        Ok(())
    });
    let s = sh.clone();
    engine.register_fn("stroke_path", move |d: ImmutableString, w: Dynamic, c: Dynamic| -> RResult<()> {
        let subs = crate::layers::svgpath::parse(&d).map_err(|e| e.to_string())?;
        if let Some(p) = crate::layers::svgpath::to_path(&subs) {
            emit(CmdKind::Stroke(p, color_of(&s, &c)?, num(&w, "width")?));
        }
        Ok(())
    });

    // --- text ---
    let text_fn = {
        let s = sh.clone();
        move |txt: Dynamic, x: Dynamic, y: Dynamic, size: Dynamic, c: Dynamic, align: &str| -> RResult<()> {
            let txt = txt.to_string();
            if txt.is_empty() {
                return Ok(());
            }
            let size = num(&size, "text size")? * unit;
            if !(1.0..=2000.0).contains(&size) {
                return Err(format!("text size {} is out of range", size / unit).into());
            }
            let col = color_of(&s, &c)?;
            let font = DS.with(|d| d.borrow().g.font);
            let key = (font, txt.clone(), (size * 4.0).round() as u32, u32::from_le_bytes([
                (col.r * 255.0) as u8, (col.g * 255.0) as u8, (col.b * 255.0) as u8, (col.a * 255.0) as u8,
            ]));
            let hit = s.texts.lock().unwrap().get(&key).cloned();
            let (sp, w) = match hit {
                Some(v) => v,
                None => {
                    let f = s.fonts.read().unwrap()[font].clone();
                    let (sp, w, _) = crate::layers::text::label_sprite(&f, &txt, size, col, 0.0, false);
                    let mut m = s.texts.lock().unwrap();
                    if m.len() < 4096 {
                        m.insert(key, (sp.clone(), w));
                    }
                    (sp, w)
                }
            };
            let dx = match align {
                "left" => w / 2.0,
                "right" => -w / 2.0,
                _ => 0.0,
            };
            emit(CmdKind::Sprite(sp, num(&x, "x")? + dx, num(&y, "y")?));
            Ok(())
        }
    };
    let s = sh.clone();
    engine.register_fn("text_width", move |txt: Dynamic, size: Dynamic| -> RResult<f64> {
        let txt = txt.to_string();
        let size = num(&size, "text size")? * unit;
        if txt.is_empty() || !(1.0..=2000.0).contains(&size) {
            return Ok(0.0);
        }
        let font = DS.with(|d| d.borrow().g.font);
        let f = s.fonts.read().unwrap()[font].clone();
        Ok((crate::layers::text::measure(&f, &txt, size) / unit) as f64)
    });
    let f1 = text_fn.clone();
    engine.register_fn("text", move |s: Dynamic, x: Dynamic, y: Dynamic, size: Dynamic, c: Dynamic| f1(s, x, y, size, c, "center"));
    engine.register_fn("text", move |s: Dynamic, x: Dynamic, y: Dynamic, size: Dynamic, c: Dynamic, align: ImmutableString| -> RResult<()> {
        match align.as_str() {
            "left" | "right" | "center" => text_fn(s, x, y, size, c, align.as_str()),
            o => Err(format!("text align '{}' must be left, center or right", o).into()),
        }
    });

    // --- colour helpers (return "#rrggbbaa" strings) ---
    engine.register_fn("rgb", |r: Dynamic, g: Dynamic, b: Dynamic| -> RResult<String> {
        Ok(hex(Rgba::new(num(&r, "r")? / 255.0, num(&g, "g")? / 255.0, num(&b, "b")? / 255.0, 1.0)))
    });
    engine.register_fn("rgba", |r: Dynamic, g: Dynamic, b: Dynamic, a: Dynamic| -> RResult<String> {
        Ok(hex(Rgba::new(num(&r, "r")? / 255.0, num(&g, "g")? / 255.0, num(&b, "b")? / 255.0, num(&a, "a")?)))
    });
    engine.register_fn("hsl", |h: Dynamic, s: Dynamic, l: Dynamic| -> RResult<String> {
        let (r, g, b) = hsl_to_rgb(num(&h, "hue")?, num(&s, "saturation")?.clamp(0.0, 1.0), num(&l, "lightness")?.clamp(0.0, 1.0));
        Ok(hex(Rgba::new(r, g, b, 1.0)))
    });
    engine.register_fn("hsla", |h: Dynamic, s: Dynamic, l: Dynamic, a: Dynamic| -> RResult<String> {
        let (r, g, b) = hsl_to_rgb(num(&h, "hue")?, num(&s, "saturation")?.clamp(0.0, 1.0), num(&l, "lightness")?.clamp(0.0, 1.0));
        Ok(hex(Rgba::new(r, g, b, num(&a, "alpha")?.clamp(0.0, 1.0))))
    });
    let s = sh.clone();
    engine.register_fn("mix", move |a: Dynamic, b: Dynamic, t: Dynamic| -> RResult<String> {
        let (a, b, t) = (color_of(&s, &a)?, color_of(&s, &b)?, num(&t, "t")?.clamp(0.0, 1.0));
        let l = |x: f32, y: f32| x + (y - x) * t;
        Ok(hex(Rgba::new(l(a.r, b.r), l(a.g, b.g), l(a.b, b.b), l(a.a, b.a))))
    });
    let s = sh.clone();
    engine.register_fn("with_alpha", move |c: Dynamic, a: Dynamic| -> RResult<String> {
        Ok(hex(color_of(&s, &c)?.mul_alpha(num(&a, "alpha")?.clamp(0.0, 1.0))))
    });

    // --- maths on integers: Rhai's own sin/cos/sqrt/... take floats only, and `sin(1)` is an
    // easy mistake, so accept integers too.
    for (name, f) in [
        ("sin", f64::sin as fn(f64) -> f64), ("cos", f64::cos), ("tan", f64::tan), ("asin", f64::asin),
        ("acos", f64::acos), ("atan", f64::atan), ("sqrt", f64::sqrt), ("exp", f64::exp), ("ln", f64::ln),
        ("log", f64::log10), ("to_radians", f64::to_radians), ("to_degrees", f64::to_degrees),
    ] {
        engine.register_fn(name, move |x: rhai::INT| f(x as f64));
    }
    engine.register_fn("atan", |y: Dynamic, x: Dynamic| -> RResult<f64> { Ok((num(&y, "y")? as f64).atan2(num(&x, "x")? as f64)) });
    engine.register_fn("hypot", |x: Dynamic, y: Dynamic| -> RResult<f64> { Ok((num(&x, "x")? as f64).hypot(num(&y, "y")? as f64)) });

    // --- maths helpers (accept ints or floats) ---
    engine.register_fn("lerp", |a: Dynamic, b: Dynamic, t: Dynamic| -> RResult<f64> {
        let (a, b, t) = (num(&a, "a")?, num(&b, "b")?, num(&t, "t")?);
        Ok((a + (b - a) * t) as f64)
    });
    engine.register_fn("clamp", |x: Dynamic, lo: Dynamic, hi: Dynamic| -> RResult<f64> {
        Ok(num(&x, "x")?.clamp(num(&lo, "lo")?, num(&hi, "hi")?) as f64)
    });
    engine.register_fn("ease", |name: ImmutableString, t: Dynamic| -> RResult<f64> {
        let e = Easing::parse(&name).map_err(|e| e.to_string())?;
        Ok(e.apply(num(&t, "t")?) as f64)
    });
    let seed = sh.seed;
    engine.register_fn("rand", move |i: Dynamic| -> RResult<f64> { Ok(hash(seed, num(&i, "i")? as i64, 0) as f64) });
    engine.register_fn("rand", move |i: Dynamic, j: Dynamic| -> RResult<f64> { Ok(hash(seed, num(&i, "i")? as i64, num(&j, "j")? as i64 + 7919) as f64) });
    engine.register_fn("noise", move |x: Dynamic| -> RResult<f64> { Ok(noise2(seed, num(&x, "x")?, 0.5) as f64) });
    engine.register_fn("noise", move |x: Dynamic, y: Dynamic| -> RResult<f64> { Ok(noise2(seed, num(&x, "x")?, num(&y, "y")?) as f64) });
}

pub struct ScriptInit {
    pub label: String,
    pub source: String,
    pub params: Dynamic,
    pub palette: Palette,
    pub fonts: [Arc<Font>; 3],
    pub w: f32,
    pub h: f32,
    pub unit: f32,
    pub duration: f32,
    pub seed: u64,
}

impl ScriptLayer {
    pub fn new(init: ScriptInit) -> Result<ScriptLayer> {
        let shared = Arc::new(Shared {
            palette: init.palette,
            fonts: RwLock::new(init.fonts.to_vec()),
            font_names: Mutex::new(HashMap::new()),
            seed: init.seed,
            texts: Mutex::new(HashMap::new()),
        });
        let mut engine = Engine::new();
        // Sandbox limits: a runaway loop fails the frame instead of hanging the render.
        engine.set_max_operations(30_000_000);
        engine.set_max_call_levels(64);
        engine.set_max_array_size(2_000_000);
        engine.set_max_string_size(1_000_000);
        let label = init.label.clone();
        engine.on_print(move |s| eprintln!("[script {}] {}", label, s));
        let label = init.label.clone();
        engine.on_debug(move |s, _, pos| eprintln!("[script {}] {} @ {}", label, s, pos));
        register_api(&mut engine, shared.clone(), init.unit);
        let ast = engine
            .compile(&init.source)
            .map_err(|e| anyhow!("{}: script syntax error: {}", init.label, e))?;
        let mut scope: Scope<'static> = Scope::new();
        scope.push_constant("W", init.w as f64);
        scope.push_constant("H", init.h as f64);
        scope.push_constant("U", init.unit as f64);
        scope.push_constant("DUR", init.duration as f64);
        scope.push_constant("P", init.params.clone());
        // setup() runs once; its result is shared read-only by every frame as S.
        let setup = ast.iter_functions().find(|f| f.name == "setup").map(|f| f.params.len());
        let state = match setup {
            None => Dynamic::UNIT,
            Some(n) if n <= 1 => {
                let opts = CallFnOptions::new().eval_ast(false).rewind_scope(true);
                let r = if n == 0 {
                    engine.call_fn_with_options::<Dynamic>(opts, &mut scope, &ast, "setup", ())
                } else {
                    engine.call_fn_with_options::<Dynamic>(opts, &mut scope, &ast, "setup", (init.params.clone(),))
                };
                r.map_err(|e| anyhow!("{}: setup() failed: {}", init.label, e))?
            }
            Some(n) => bail!("{}: setup takes 0 or 1 parameter (params), not {}", init.label, n),
        };
        scope.push_constant("S", state);
        scope.push("t", 0.0f64);
        let layer = ScriptLayer { engine, ast, scope, pool: Mutex::new(Vec::new()), shared, failed: AtomicBool::new(false), label: init.label };
        // Dry-run frames every 0.5 s (and the last one) so script errors fail at validate time,
        // not halfway through a render.
        let n = ((init.duration / 0.5).ceil() as usize).min(60);
        for i in 0..=n {
            let t = (init.duration * i as f32 / n.max(1) as f32).min(init.duration);
            layer.record(t).map_err(|e| {
                let hint = if e.to_string().contains("Function not found") {
                    " (check the name and argument count against .claude/skills/video-engine/references/scripting.md)"
                } else {
                    ""
                };
                anyhow!("{}: script error at t={:.2}: {}{}", layer.label, t, e, hint)
            })?;
        }
        Ok(layer)
    }

    fn record(&self, t: f32) -> RResult<Vec<Cmd>> {
        DS.with(|d| {
            let mut d = d.borrow_mut();
            d.g = GState { tf: Transform::identity(), alpha: 1.0, font: 0 };
            d.stack.clear();
            d.cmds.clear();
        });
        let pooled = self.pool.lock().unwrap().pop();
        let mut scope = pooled.unwrap_or_else(|| self.scope.clone());
        scope.set_value("t", t as f64);
        let n = scope.len();
        let r = self.engine.run_ast_with_scope(&mut scope, &self.ast);
        // Drop the frame's own `let` variables so the scope can be reused.
        scope.rewind(n);
        self.pool.lock().unwrap().push(scope);
        let cmds = DS.with(|d| std::mem::take(&mut d.borrow_mut().cmds));
        r.map(|_| cmds)
    }

    pub fn draw(&self, pm: &mut Pixmap, t: f32, parent: Transform, op: f32) {
        let cmds = match self.record(t) {
            Ok(c) => c,
            Err(e) => {
                if !self.failed.swap(true, Ordering::Relaxed) {
                    eprintln!("warning: {}: script error at t={:.2}: {} (layer skipped on failing frames)", self.label, t, e);
                }
                return;
            }
        };
        let _ = &self.shared;
        for c in cmds {
            let tf = parent.pre_concat(c.tf);
            let a = (op * c.alpha).clamp(0.0, 1.0);
            if a <= 0.002 {
                continue;
            }
            match c.kind {
                CmdKind::Fill(p, col) => {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    paint.set_color(col.mul_alpha(a).sk());
                    pm.fill_path(&p, &paint, FillRule::Winding, tf, None);
                }
                CmdKind::Stroke(p, col, w) => {
                    let mut paint = Paint::default();
                    paint.anti_alias = true;
                    paint.set_color(col.mul_alpha(a).sk());
                    let st = Stroke { width: w.max(0.1), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
                    pm.stroke_path(&p, &paint, &st, tf, None);
                }
                CmdKind::Sprite(sp, x, y) => {
                    crate::render::draw_sprite(pm, &sp, tf.pre_translate(x, y), a, tiny_skia::BlendMode::SourceOver, None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn noise_and_rand_are_deterministic_and_in_range() {
        for i in 0..200 {
            let v = hash(7, i, 3);
            assert!((0.0..1.0).contains(&v));
            assert_eq!(v, hash(7, i, 3));
            let n = noise2(7, i as f32 * 0.37, 1.3);
            assert!((0.0..=1.0).contains(&n));
        }
        assert_ne!(hash(1, 5, 0), hash(2, 5, 0));
    }
    #[test]
    fn hsl_primaries() {
        let (r, g, b) = hsl_to_rgb(0.0, 1.0, 0.5);
        assert!((r - 1.0).abs() < 1e-5 && g.abs() < 1e-5 && b.abs() < 1e-5);
        let (r, g, b) = hsl_to_rgb(240.0, 1.0, 0.5);
        assert!(r.abs() < 1e-5 && g.abs() < 1e-5 && (b - 1.0).abs() < 1e-5);
    }
    #[test]
    fn params_convert() {
        let d = to_dynamic(&serde_json::json!({"n": 3, "x": 0.5, "s": "a", "l": [1, 2]}));
        let m = d.cast::<Map>();
        assert_eq!(m["n"].as_int().unwrap(), 3);
        assert_eq!(m["x"].as_float().unwrap(), 0.5);
        assert_eq!(m["l"].clone().into_array().unwrap().len(), 2);
    }
}
