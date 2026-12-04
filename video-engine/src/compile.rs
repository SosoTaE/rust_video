//! Spec + style -> render Plan. Expands semantic layers, lays them out, rasterises text, bakes
//! static background/overlay layers, resolves transitions and collects warnings (text overflow,
//! low contrast) that QA surfaces.

use crate::blocks;
use crate::color::Rgba;
use crate::layers::{self, apply_exit, BuildCtx, FontSet};
use crate::render::{bake, Fill, Node, NodeKind, Plan, ScenePlan, Sprite};
use crate::spec::{self, LayerSpec, Spec, TransitionSpec};
use crate::style::{self, Style};
use crate::timeline::Easing;
use crate::transitions::{Kind, Transition};
use anyhow::{anyhow, Context, Result};
use std::cell::RefCell;
use std::path::Path;
use std::sync::Arc;

pub struct Compiled {
    pub plan: Plan,
    pub style: Style,
    pub fonts_used: Vec<String>,
    pub seed: u64,
}

fn hash_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Bake consecutive runs of static nodes into single full-canvas sprites.
fn bake_runs(nodes: Vec<Node>, w: u32, h: u32) -> Vec<Node> {
    let mut out = Vec::new();
    let mut run: Vec<Node> = Vec::new();
    let flush = |run: &mut Vec<Node>, out: &mut Vec<Node>| {
        if run.len() >= 1 {
            let pm = bake(run, w, h, None);
            run.clear();
            // Crop to the visible bounds so sparse layers (a line, a HUD label) blit cheaply.
            let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0u32, 0u32);
            for (i, px) in pm.data().chunks_exact(4).enumerate() {
                if px[3] != 0 {
                    let (x, y) = (i as u32 % w, i as u32 / w);
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
            if x1 < x0 {
                return;
            }
            let rect = tiny_skia::IntRect::from_xywh(x0 as i32, y0 as i32, x1 - x0 + 1, y1 - y0 + 1).unwrap();
            let crop = pm.clone_rect(rect).unwrap();
            let sp = Sprite { soft: false, ox: 0.0, oy: 0.0, pix: crop };
            out.push(Node::sprite(Arc::new(sp), x0 as f32, y0 as f32));
        }
    };
    for n in nodes {
        if n.is_static() {
            run.push(n);
        } else {
            flush(&mut run, &mut out);
            out.push(n);
        }
    }
    flush(&mut run, &mut out);
    out
}

fn transition_for(spec_t: Option<&TransitionSpec>, st: &Style, idx: usize, prev_dur: f32, dur: f32) -> Result<Transition> {
    let ts = &st.transition;
    let (mut name, mut dir) = if !ts.cycle.is_empty() {
        let c = &ts.cycle[(idx - 1) % ts.cycle.len()];
        match c.split_once(':') {
            Some((k, d)) => (k.to_string(), d.to_string()),
            None => (c.clone(), ts.dir.clone()),
        }
    } else {
        (ts.kind.clone(), ts.dir.clone())
    };
    let mut d = ts.duration;
    let mut easing = ts.easing.clone();
    let mut color = ts.color.clone();
    match spec_t {
        // "slide" or "slide:left" (same shorthand as the style's transition cycle).
        Some(TransitionSpec::Name(n)) => match n.split_once(':') {
            Some((k, dr)) => {
                name = k.to_string();
                dir = dr.to_string();
            }
            None => name = n.clone(),
        },
        Some(TransitionSpec::Full { kind, duration, easing: e, dir: dr, color: c }) => {
            match kind.split_once(':') {
                Some((k, dr)) => {
                    name = k.to_string();
                    dir = dr.to_string();
                }
                None => name = kind.clone(),
            }
            if let Some(x) = duration {
                d = *x;
            }
            if let Some(x) = e {
                easing = x.clone();
            }
            if let Some(x) = dr {
                dir = x.clone();
            }
            if let Some(x) = c {
                color = x.clone();
            }
        }
        None => {}
    }
    let kind = Transition::parse_kind(&name, &dir).with_context(|| format!("scenes[{}].transition", idx))?;
    if kind == Kind::Cut {
        d = 0.0;
    }
    // Never let a transition eat more than half of either scene.
    d = d.min(prev_dur * 0.5).min(dur * 0.5);
    Ok(Transition {
        kind,
        duration: d,
        easing: Easing::parse(&easing)?,
        color: st.palette.color(&color)?,
    })
}

pub fn compile(spec: &Spec, spec_path: &Path, root: &Path) -> Result<Compiled> {
    let st = style::load_for(&root.join("styles"), spec.style.preset(), spec.style.overrides(), spec.canvas.w > spec.canvas.h)?;
    let fonts = FontSet::load(&st)?;
    let (w, h, fps) = (spec.canvas.w, spec.canvas.h, spec.canvas.fps);
    let unit = w.min(h) as f32 / 1080.0;
    let duration = spec::total_duration(spec);
    let frames = (duration * fps as f32).round() as u32;
    let seed = spec.audio.seed.unwrap_or_else(|| hash_str(&spec_path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()));
    let warnings = RefCell::new(Vec::new());
    let clip_tracks = RefCell::new(Vec::new());
    let spec_dir = spec_path.parent().unwrap_or(Path::new("."));
    crate::media::probe_all(media_paths(spec, spec_dir));
    let n_scenes = spec.scenes.len();
    let title = spec.meta.get("title").and_then(|v| v.as_str()).unwrap_or("").to_uppercase();
    let mk_ctx = |scene_idx: usize, scene_dur: f32, where_: String| BuildCtx {
        w: w as f32,
        h: h as f32,
        unit,
        style: &st,
        fonts: &fonts,
        spec_dir,
        scene_dur,
        scene_idx,
        scene_count: n_scenes,
        seed: seed as u32,
        warnings: &warnings,
        where_,
        title: title.clone(),
        time_base: 0.0,
        time_scale: 1.0,
        fps,
        looping: false,
        tracks: &clip_tracks,
    };

    // Style background and overlay (global time).
    let gctx = mk_ctx(0, duration, "style.background".into());
    let mut bg_nodes = Vec::new();
    for (i, v) in st.background.iter().enumerate() {
        let ls = LayerSpec::parse(v, &format!("style '{}' background[{}]", st.name, i))?;
        bg_nodes.push(layers::build_primitive(&ls, &gctx)?);
    }
    let bg_color = st.palette.color("bg")?;
    let (bg_static, bg_dynamic) = if st.bg_cycle.is_empty() {
        // Bake the leading static layers over the bg colour into one opaque frame.
        let split = bg_nodes.iter().position(|n| !n.is_static()).unwrap_or(bg_nodes.len());
        let dynamic = bg_nodes.split_off(split);
        let base = bake(&bg_nodes, w, h, Some(bg_color));
        (Some(Arc::new(base)), bake_runs(dynamic, w, h))
    } else {
        (None, bake_runs(bg_nodes, w, h))
    };
    let octx = mk_ctx(0, duration, "style.overlay".into());
    let mut ov = Vec::new();
    for (i, v) in st.overlay.iter().enumerate() {
        let ls = LayerSpec::parse(v, &format!("style '{}' overlay[{}]", st.name, i))?;
        ov.push(layers::build_primitive(&ls, &octx)?);
    }
    let mut overlay = bake_runs(ov, w, h);
    if let Some(cv) = &spec.captions {
        let cctx = mk_ctx(0, duration, "captions".into());
        overlay.extend(crate::captions::build(cv, &cctx, spec_dir, duration)?);
    }

    // Which scenes are entered with a hard cut (decides whether exits play).
    let mut next_cut = vec![true; n_scenes];
    for i in 1..n_scenes {
        let tr = transition_for(spec.scenes[i].transition.as_ref(), &st, i, spec.scenes[i - 1].duration, spec.scenes[i].duration)?;
        next_cut[i] = tr.kind == Kind::Cut || tr.duration < 0.05;
    }
    // Scenes.
    let mut scenes = Vec::new();
    let mut t = 0.0f32;
    for (i, sc) in spec.scenes.iter().enumerate() {
        let mut ctx = mk_ctx(i, sc.duration, format!("scenes[{}]", i));
        ctx.time_base = t;
        let transition = if i == 0 {
            Transition::cut()
        } else {
            transition_for(sc.transition.as_ref(), &st, i, spec.scenes[i - 1].duration, sc.duration)?
        };
        let bg = if let Some(c) = &sc.background {
            Some(vec![Node::new(NodeKind::FullFill(Fill::Solid(st.palette.color(c).with_context(|| format!("scenes[{}].background", i))?)), 0.0, 0.0)])
        } else if !st.bg_cycle.is_empty() {
            let c = st.palette.color(&st.bg_cycle[i % st.bg_cycle.len()])?;
            let mut v = vec![Node::new(NodeKind::FullFill(Fill::Solid(c)), 0.0, 0.0)];
            // Style background layers still draw over the cycled colour (global time ~ scene time).
            let _ = &mut v;
            Some(v)
        } else {
            None
        };
        let mut nodes: Vec<Node> = Vec::new();
        for (j, v) in st.scene_decor.iter().enumerate() {
            let ls = LayerSpec::parse(v, &format!("style '{}' scene_decor[{}]", st.name, j))?;
            nodes.push(layers::build_primitive(&ls, &ctx)?);
        }
        let mut flow = Vec::new();
        let mut placed: Vec<(usize, Node)> = Vec::new();
        for (j, v) in sc.layers.iter().enumerate() {
            let ls = LayerSpec::parse(v, &format!("scenes[{}].layers[{}]", i, j))?;
            if spec::is_semantic(&ls.ty) && !ls.has("x") && !ls.has("y") {
                flow.push((j, ls));
            } else {
                placed.push((j, layers::build_layer(&ls, &ctx)?));
            }
        }
        // Common fields (start/end/keyframes/exit) for flowed blocks.
        let flow_meta: Vec<(usize, LayerSpec)> = flow.iter().map(|(j, l)| (*j, LayerSpec { ty: l.ty.clone(), path: l.path.clone(), obj: l.obj.clone() })).collect();
        let valign = sc.valign.clone().unwrap_or_else(|| st.layout.valign.clone());
        let laid = blocks::layout_scene(flow, &ctx, &valign)?;
        for (j, mut n) in laid {
            let ls = &flow_meta.iter().find(|(k, _)| *k == j).unwrap().1;
            let mut ls2 = strip_enter(ls);
            ls2.obj.remove("x");
            ls2.obj.remove("y");
            ls2.obj.remove("start");
            layers::apply_common(&mut n, &ls2, &ctx, None, 100.0)?;
            if let Some(e) = ls.get::<f32>("end")? {
                n.end = e;
            }
            // Style exits only play before hard cuts: with a real transition the content would
            // leave first and the transition would show an empty frame.
            let next_is_cut = i + 1 < n_scenes && next_cut[i + 1];
            if st.motion.exit != "none" && !ls.has("exit") && next_is_cut {
                apply_exit(&mut n.anim, &st.motion.exit, sc.duration, st.motion.exit_duration, unit);
            }
            let n = layers::wrap_effects(ls, &ctx, n)?;
            placed.push((j, n));
        }
        placed.sort_by_key(|(j, _)| *j);
        let content: Vec<Node> = placed.into_iter().map(|(_, n)| n).collect();
        match &sc.camera {
            Some(cam) => nodes.push(camera(cam, content, &ctx).with_context(|| format!("scenes[{}].camera", i))?),
            None => nodes.extend(content),
        }
        scenes.push(ScenePlan { start: t, dur: sc.duration, transition, bg, nodes });
        t += sc.duration;
    }

    // Contrast checks against every background the text will sit on.
    let text_c = st.palette.color("text")?;
    let muted = st.palette.color("muted")?;
    let bgs: Vec<Rgba> = if st.bg_cycle.is_empty() {
        vec![bg_color]
    } else {
        st.bg_cycle.iter().map(|c| st.palette.color(c)).collect::<Result<_>>()?
    };
    for b in &bgs {
        let c = text_c.contrast(*b);
        if c < 4.5 && st.typo.highlight != "box" {
            warnings.borrow_mut().push(format!("low contrast: text vs background {:.2}:1 (want >= 4.5)", c));
        }
        let cm = muted.contrast(*b);
        if cm < 3.0 && st.typo.highlight != "box" {
            warnings.borrow_mut().push(format!("low contrast: muted vs background {:.2}:1 (want >= 3)", cm));
        }
    }
    let acc = st.palette.color("accent")?;
    let on = st.palette.color("on_accent")?;
    if acc.contrast(on) < 3.0 {
        warnings.borrow_mut().push(format!("low contrast: on_accent vs accent {:.2}:1 (want >= 3)", acc.contrast(on)));
    }
    let post = st.post.clone();
    let mut tracks = Vec::new();
    for (i, v) in spec.tracks.iter().enumerate() {
        tracks.push(track(v, spec_dir, duration).with_context(|| format!("tracks[{}]", i))?);
    }
    tracks.extend(clip_tracks.into_inner());
    let plan = Plan {
        w,
        h,
        fps,
        duration,
        frames,
        unit,
        bg_static,
        bg_color,
        bg_dynamic,
        overlay,
        post,
        scenes,
        tracks,
        warnings: warnings.into_inner(),
    };
    Ok(Compiled {
        plan,
        style: st.clone(),
        fonts_used: fonts.used.clone(),
        seed,
    })
}

use layers::strip_enter;

pub const TRACK_KEYS: &[&str] = &["path", "start", "trim", "duration", "volume", "fade_in", "fade_out", "role", "loop", "note"];

/// One entry of the spec's `tracks`: an audio (or video) file placed on the timeline.
fn track(v: &serde_json::Value, spec_dir: &Path, video_dur: f32) -> Result<crate::audio::TrackPlan> {
    use crate::audio::{Role, TrackPlan};
    let m = v.as_object().ok_or_else(|| anyhow!("a track must be an object {{\"path\", \"start\", \"volume\", \"role\"}}"))?;
    for k in m.keys() {
        if !TRACK_KEYS.contains(&k.as_str()) {
            anyhow::bail!("unknown key '{}'{}. Keys: {}", k, spec::suggest(k, TRACK_KEYS.iter().copied()), TRACK_KEYS.join(", "));
        }
    }
    let rel = m.get("path").and_then(|p| p.as_str()).ok_or_else(|| anyhow!("missing 'path'"))?;
    let path = if Path::new(rel).is_absolute() { rel.into() } else { spec_dir.join(rel) };
    let info = crate::media::probe(&path)?;
    if !info.has_audio {
        anyhow::bail!("{} has no audio stream", path.display());
    }
    let num = |k: &str, d: f32| -> Result<f32> {
        match m.get(k) {
            None => Ok(d),
            Some(v) => v.as_f64().map(|x| x as f32).ok_or_else(|| anyhow!("'{}' must be a number", k)),
        }
    };
    let role = match m.get("role").and_then(|r| r.as_str()).unwrap_or("voice") {
        "voice" => Role::Voice,
        "music" => Role::Music,
        "sfx" => Role::Sfx,
        o => anyhow::bail!("role '{}' must be voice, music or sfx", o),
    };
    let start = num("start", 0.0)?;
    if start >= video_dur {
        anyhow::bail!("start {:.2}s is after the end of the video ({:.2}s)", start, video_dur);
    }
    let trim = num("trim", 0.0)?.max(0.0);
    let dur = m.get("duration").map(|_| num("duration", 0.0)).transpose()?;
    let looped = m.get("loop").and_then(|b| b.as_bool()).unwrap_or(false);
    Ok(TrackPlan {
        path,
        start,
        trim,
        dur,
        volume: num("volume", 1.0)?.max(0.0),
        fade_in: num("fade_in", if role == Role::Music { 0.5 } else { 0.0 })?.max(0.0),
        fade_out: num("fade_out", if role == Role::Music { 1.0 } else { 0.05 })?.max(0.0),
        role,
        looped,
        tempo: 1.0,
    })
}

/// Wrap a scene's layers in a camera: `x`/`y` (canvas fractions) is the point shown at the centre
/// of the frame, `zoom` magnifies around it, `rotation` turns the view (degrees). All four can be
/// keyframed like layer properties.
fn camera(v: &serde_json::Value, content: Vec<Node>, ctx: &BuildCtx) -> Result<Node> {
    use crate::timeline::{key, Prop};
    let m = v.as_object().ok_or_else(|| anyhow!("camera must be an object {{\"x\", \"y\", \"zoom\", \"rotation\", \"keyframes\"}}"))?;
    for k in m.keys() {
        if !["x", "y", "zoom", "rotation", "keyframes", "note"].contains(&k.as_str()) {
            anyhow::bail!("unknown camera key '{}' (x, y, zoom, rotation, keyframes)", k);
        }
    }
    let num = |k: &str, d: f32| -> Result<f32> {
        match m.get(k) {
            None => Ok(d),
            Some(v) => v.as_f64().map(|x| x as f32).ok_or_else(|| anyhow!("camera.{} must be a number", k)),
        }
    };
    let (w, h) = (ctx.w, ctx.h);
    // outer: at the frame centre, zoom + inverse rotation; inner: shifts the look-at point to 0,0.
    let mut inner = Node::group(-num("x", 0.5)? * w, -num("y", 0.5)? * h, content);
    let mut outer = Node::group(w / 2.0, h / 2.0, Vec::new());
    let zoom = num("zoom", 1.0)?;
    if zoom <= 0.0 {
        anyhow::bail!("camera.zoom must be > 0");
    }
    outer.base.scale_x = zoom;
    outer.base.scale_y = zoom;
    outer.base.rotation = -num("rotation", 0.0)?;
    if let Some(kf) = m.get("keyframes") {
        let kf = kf.as_object().ok_or_else(|| anyhow!("camera.keyframes must be an object"))?;
        for (prop, arr) in kf {
            let arr = arr.as_array().ok_or_else(|| anyhow!("camera.keyframes.{} must be an array", prop))?;
            let mut keys = Vec::new();
            for (i, k) in arr.iter().enumerate() {
                let t = k.get("t").and_then(|v| v.as_f64()).ok_or_else(|| anyhow!("camera.keyframes.{}[{}] needs numeric 't'", prop, i))? as f32;
                let v = k.get("value").and_then(|v| v.as_f64()).ok_or_else(|| anyhow!("camera.keyframes.{}[{}] needs numeric 'value'", prop, i))? as f32;
                let e = match k.get("easing").and_then(|e| e.as_str()) {
                    Some(e) => Easing::parse(e)?,
                    None => Easing::EaseInOut,
                };
                keys.push(key(t, v, e));
            }
            match prop.as_str() {
                "x" => inner.anim.set_track(Prop::X, keys.iter().map(|k| key(k.t, -k.v * w, k.ease)).collect()),
                "y" => inner.anim.set_track(Prop::Y, keys.iter().map(|k| key(k.t, -k.v * h, k.ease)).collect()),
                "zoom" => {
                    if keys.iter().any(|k| k.v <= 0.0) {
                        anyhow::bail!("camera.keyframes.zoom values must be > 0");
                    }
                    outer.base.scale_x = 1.0;
                    outer.base.scale_y = 1.0;
                    outer.anim.set_track(Prop::Scale, keys);
                }
                "rotation" => outer.anim.set_track(Prop::Rotation, keys.iter().map(|k| key(k.t, -k.v - outer.base.rotation, k.ease)).collect()),
                o => anyhow::bail!("camera.keyframes: unknown property '{}' (x, y, zoom, rotation)", o),
            }
        }
    }
    outer.children = vec![inner];
    Ok(outer)
}

/// Every video layer and audio track file the spec names, to probe them in parallel up front.
fn media_paths(spec: &Spec, spec_dir: &Path) -> Vec<std::path::PathBuf> {
    use serde_json::Value;
    fn walk(v: &Value, dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        match v {
            Value::Object(m) => {
                if m.get("type").and_then(|t| t.as_str()) == Some("video") {
                    if let Some(p) = m.get("path").and_then(|p| p.as_str()) {
                        out.push(if Path::new(p).is_absolute() { p.into() } else { dir.join(p) });
                    }
                }
                m.values().for_each(|c| walk(c, dir, out));
            }
            Value::Array(a) => a.iter().for_each(|c| walk(c, dir, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for sc in &spec.scenes {
        sc.layers.iter().for_each(|l| walk(l, spec_dir, &mut out));
    }
    for t in &spec.tracks {
        if let Some(p) = t.get("path").and_then(|p| p.as_str()) {
            out.push(if Path::new(p).is_absolute() { p.into() } else { spec_dir.join(p) });
        }
    }
    out
}

pub fn load_and_compile(spec_path: &Path, root: &Path) -> Result<(Spec, Compiled)> {
    let spec = spec::load(spec_path)?;
    let c = compile(&spec, spec_path, root).map_err(|e| anyhow!("{}: {:#}", spec_path.display(), e))?;
    Ok((spec, c))
}
