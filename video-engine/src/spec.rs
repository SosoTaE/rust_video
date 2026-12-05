//! Scene spec: serde types plus validation with precise, path-qualified error messages.
//!
//! Layers are parsed from raw JSON so that unknown fields can be reported per layer type with a
//! "did you mean" suggestion: LLM-written specs fail loudly instead of silently ignoring typos.

use crate::timeline::{Easing, Prop};
use anyhow::{anyhow, bail, Context, Result};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::path::Path;

fn d_w() -> u32 {
    1080
}
fn d_h() -> u32 {
    1920
}
fn d_fps() -> u32 {
    30
}
fn d_true() -> bool {
    true
}
fn d_vol() -> f32 {
    0.8
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Canvas {
    #[serde(default = "d_w")]
    pub w: u32,
    #[serde(default = "d_h")]
    pub h: u32,
    #[serde(default = "d_fps")]
    pub fps: u32,
}

impl Default for Canvas {
    fn default() -> Self {
        Canvas {
            w: 1080,
            h: 1920,
            fps: 30,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum StyleRef {
    Name(String),
    Full {
        preset: String,
        #[serde(default)]
        overrides: Value,
    },
}

impl StyleRef {
    pub fn preset(&self) -> &str {
        match self {
            StyleRef::Name(n) => n,
            StyleRef::Full { preset, .. } => preset,
        }
    }
    pub fn overrides(&self) -> Option<&Value> {
        match self {
            StyleRef::Name(_) => None,
            StyleRef::Full { overrides, .. } => Some(overrides),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioSpec {
    #[serde(default = "d_true")]
    pub enabled: bool,
    /// Override the style's tempo.
    pub bpm: Option<f32>,
    /// Varies chord progression and patterns.
    pub seed: Option<u64>,
    #[serde(default = "d_vol")]
    pub volume: f32,
    /// Whooshes / hits on scene changes.
    #[serde(default = "d_true")]
    pub sfx: bool,
    /// Procedural music. Default: on, unless a track has role "music".
    pub synth: Option<bool>,
    /// Music gain while a voice track plays (0..1).
    #[serde(default = "d_duck")]
    pub duck: f32,
}

fn d_duck() -> f32 {
    0.3
}

impl Default for AudioSpec {
    fn default() -> Self {
        AudioSpec {
            enabled: true,
            bpm: None,
            seed: None,
            volume: 0.8,
            sfx: true,
            synth: None,
            duck: 0.3,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum TransitionSpec {
    Name(String),
    Full {
        #[serde(rename = "type")]
        kind: String,
        duration: Option<f32>,
        easing: Option<String>,
        dir: Option<String>,
        color: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneSpec {
    pub duration: f32,
    pub transition: Option<TransitionSpec>,
    /// Solid colour (palette refs allowed) replacing the style background for this scene.
    pub background: Option<String>,
    /// Vertical placement of auto-laid-out blocks: top, center, bottom.
    pub valign: Option<String>,
    #[serde(default)]
    pub layers: Vec<Value>,
    /// Pan / zoom / rotate the scene's layers: {"x","y","zoom","rotation","keyframes"}.
    pub camera: Option<Value>,
    /// Free-form note for humans/LLMs; ignored.
    #[serde(default, rename = "note")]
    pub _note: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    #[serde(default)]
    pub canvas: Canvas,
    pub duration: Option<f32>,
    pub style: StyleRef,
    #[serde(default)]
    pub audio: AudioSpec,
    /// Free-form metadata (title, niche, ...). Not rendered.
    #[serde(default)]
    pub meta: Map<String, Value>,
    pub scenes: Vec<SceneSpec>,
    /// Audio files on the timeline: voice-over, music, effects.
    #[serde(default)]
    pub tracks: Vec<Value>,
    /// Subtitles over the whole video: inline cues or an SRT file.
    pub captions: Option<Value>,
}

// ------------------------------------------------------------------------------------------------
// Layers

pub const COMMON_FIELDS: &[&str] = &[
    "type", "id", "start", "end", "x", "y", "keyframes", "enter", "exit", "opacity", "scale",
    "rotation", "ambient", "note", "card", "motion_path", "blend", "blur", "shadow", "glow",
];

/// (type, specific fields, required fields, is_semantic)
pub const LAYER_TYPES: &[(&str, &[&str], &[&str], bool)] = &[
    ("headline", &["text", "sub", "kicker", "size", "align", "color", "animate"], &["text"], true),
    ("paragraph", &["text", "size", "align", "color"], &["text"], true),
    ("bullet_list", &["items", "title", "numbered"], &["items"], true),
    (
        "stat_counter",
        &["value", "from", "prefix", "suffix", "decimals", "label", "thousands", "count_duration"],
        &["value"],
        true,
    ),
    ("quote", &["text", "author"], &["text"], true),
    ("cta", &["text", "sub"], &["text"], true),
    ("bar_chart", &["bars", "title", "unit", "decimals"], &["bars"], true),
    ("line_chart", &["values", "series", "labels", "title", "unit", "decimals", "min", "max", "smooth", "area", "color"], &[], true),
    ("pie_chart", &["slices", "title", "unit", "decimals", "donut", "center", "show"], &["slices"], true),
    ("progress_bar", &["value", "label", "w", "h", "color"], &["value"], true),
    ("icon", &["name", "size", "color", "badge"], &["name"], true),
    ("badge", &["text", "color"], &["text"], true),
    ("spacer", &["size"], &[], true),
    ("solid", &["color"], &["color"], false),
    ("gradient", &["colors", "angle", "kind", "center", "radius"], &["colors"], false),
    (
        "shape",
        &[
            "shape", "w", "h", "r", "color", "stroke", "stroke_width", "radius", "points", "sides",
            "inner", "slices", "sketchy", "gradient", "draw_on", "x2", "y2", "soft", "inset",
        ],
        &["shape"],
        false,
    ),
    (
        "text",
        &[
            "text", "size", "font", "color", "align", "max_width", "uppercase", "tracking",
            "animate", "glow", "anchor", "markup", "emphasis",
        ],
        &["text"],
        false,
    ),
    ("image", &["path", "w", "h", "fit", "radius"], &["path"], false),
    (
        "particles",
        &[
            "kind", "count", "colors", "size", "speed", "angle", "area", "seed", "twinkle",
            "burst", "gravity", "spread", "life",
        ],
        &[],
        false,
    ),
    (
        "pattern",
        &[
            "pattern", "color", "spacing", "thickness", "angle", "speed", "horizon", "vx", "vy",
            "glow",
        ],
        &["pattern"],
        false,
    ),
    ("timecode", &["size", "font", "color", "align", "from"], &[], false),
    ("group", &["layers", "pivot", "mask", "mask_mode", "speed", "loop"], &["layers"], false),
    ("script", &["code", "file", "params", "seed"], &[], false),
    ("video", &["path", "w", "h", "fit", "trim", "speed", "loop", "volume", "radius"], &["path"], false),
    (
        "repeat",
        &[
            "layer", "count", "arrange", "cols", "dx", "dy", "center", "radius", "start_angle",
            "sweep", "orient", "rotate", "scale_step", "opacity_step", "delay", "vary", "pivot",
        ],
        &["layer", "count"],
        false,
    ),
    (
        "path",
        &[
            "d", "points", "smooth", "closed", "coords", "viewbox", "w", "h", "color", "stroke",
            "stroke_width", "gradient", "fill_rule", "draw_on", "dash", "arrow", "morph_to",
            "sketchy",
        ],
        &[],
        false,
    ),
];

pub fn layer_type_names() -> Vec<&'static str> {
    LAYER_TYPES.iter().map(|t| t.0).collect()
}

pub fn is_semantic(ty: &str) -> bool {
    LAYER_TYPES.iter().any(|t| t.0 == ty && t.3)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        prev = cur;
    }
    prev[b.len()]
}

pub fn suggest<'a>(word: &str, options: impl IntoIterator<Item = &'a str>) -> String {
    let best = options
        .into_iter()
        .map(|o| (levenshtein(word, o), o))
        .min_by_key(|x| x.0);
    match best {
        Some((d, o)) if d <= 3 => format!(" — did you mean '{}'?", o),
        _ => String::new(),
    }
}

/// Typed accessors over a layer's JSON object, all errors carrying the layer path.
pub struct LayerSpec {
    pub ty: String,
    pub path: String,
    pub obj: Map<String, Value>,
}

impl LayerSpec {
    pub fn parse(v: &Value, path: &str) -> Result<LayerSpec> {
        let obj = v
            .as_object()
            .ok_or_else(|| anyhow!("{}: a layer must be a JSON object", path))?;
        let ty = obj
            .get("type")
            .and_then(|t| t.as_str())
            .ok_or_else(|| {
                anyhow!(
                    "{}: missing \"type\". Valid types: {}",
                    path,
                    layer_type_names().join(", ")
                )
            })?
            .to_string();
        let Some(def) = LAYER_TYPES.iter().find(|t| t.0 == ty) else {
            bail!(
                "{}: unknown layer type '{}'{}. Valid types: {}",
                path,
                ty,
                suggest(&ty, layer_type_names()),
                layer_type_names().join(", ")
            );
        };
        for k in obj.keys() {
            if !COMMON_FIELDS.contains(&k.as_str()) && !def.1.contains(&k.as_str()) && !k.starts_with('_') {
                let all = COMMON_FIELDS.iter().chain(def.1.iter()).copied();
                bail!(
                    "{} ({}): unknown field '{}'{}. Fields for {}: {}",
                    path,
                    ty,
                    k,
                    suggest(k, all),
                    ty,
                    def.1.join(", ")
                );
            }
        }
        for r in def.2 {
            if !obj.contains_key(*r) {
                bail!("{} ({}): missing required field '{}'", path, ty, r);
            }
        }
        let ls = LayerSpec {
            ty: ty.clone(),
            path: format!("{} ({})", path, ty),
            obj: obj.clone(),
        };
        ls.validate_common()?;
        Ok(ls)
    }

    pub fn has(&self, k: &str) -> bool {
        self.obj.get(k).map(|v| !v.is_null()).unwrap_or(false)
    }

    pub fn get<T: DeserializeOwned>(&self, k: &str) -> Result<Option<T>> {
        match self.obj.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => serde_json::from_value(v.clone())
                .map(Some)
                .with_context(|| format!("{}: field '{}' has the wrong type ({})", self.path, k, v)),
        }
    }
    pub fn f(&self, k: &str, d: f32) -> Result<f32> {
        Ok(self.get::<f32>(k)?.unwrap_or(d))
    }
    pub fn s(&self, k: &str) -> Result<Option<String>> {
        // Accept numbers where text is expected ("value": 3 as label text, etc.).
        match self.obj.get(k) {
            Some(Value::Number(n)) => Ok(Some(n.to_string())),
            _ => self.get::<String>(k),
        }
    }
    /// A length in px: a number is in units (x `unit`); a string "N%" is a percentage of
    /// `canvas_dim` (pass canvas width for horizontal sizes, height for vertical ones).
    pub fn len(&self, k: &str, d_units: f32, unit: f32, canvas_dim: f32) -> Result<f32> {
        match self.obj.get(k) {
            None | Some(Value::Null) => Ok(d_units * unit),
            Some(Value::Number(n)) => Ok(n.as_f64().unwrap_or(0.0) as f32 * unit),
            Some(Value::String(st)) => match st.trim().strip_suffix('%').and_then(|n| n.trim().parse::<f32>().ok()) {
                Some(p) => Ok(p / 100.0 * canvas_dim),
                None => bail!("{}: '{}' must be a number (units) or a percentage like \"25%\", got \"{}\"", self.path, k, st),
            },
            Some(v) => bail!("{}: '{}' must be a number (units) or a percentage string, got {}", self.path, k, v),
        }
    }
    pub fn b(&self, k: &str, d: bool) -> Result<bool> {
        Ok(self.get::<bool>(k)?.unwrap_or(d))
    }
    pub fn req_s(&self, k: &str) -> Result<String> {
        self.s(k)?
            .ok_or_else(|| anyhow!("{}: missing '{}'", self.path, k))
    }

    fn validate_common(&self) -> Result<()> {
        if let Some(kf) = self.obj.get("keyframes") {
            let m = kf.as_object().ok_or_else(|| {
                anyhow!("{}: keyframes must be an object {{\"opacity\": [{{\"t\":0,\"value\":0}}, ...]}}", self.path)
            })?;
            for (prop, keys) in m {
                Prop::parse(prop).map_err(|e| anyhow!("{}: keyframes: {}", self.path, e))?;
                let arr = keys
                    .as_array()
                    .ok_or_else(|| anyhow!("{}: keyframes.{} must be an array", self.path, prop))?;
                if arr.is_empty() {
                    bail!("{}: keyframes.{} is empty", self.path, prop);
                }
                let mut last = f32::NEG_INFINITY;
                for (i, k) in arr.iter().enumerate() {
                    let kp = format!("{}: keyframes.{}[{}]", self.path, prop, i);
                    let t = k
                        .get("t")
                        .and_then(|v| v.as_f64())
                        .ok_or_else(|| anyhow!("{}: needs numeric 't' (seconds from scene start)", kp))?
                        as f32;
                    k.get("value")
                        .and_then(|v| v.as_f64())
                        .ok_or_else(|| anyhow!("{}: needs numeric 'value'", kp))?;
                    if let Some(e) = k.get("easing") {
                        let e = e.as_str().ok_or_else(|| anyhow!("{}: easing must be a string", kp))?;
                        Easing::parse(e).map_err(|err| anyhow!("{}: {}", kp, err))?;
                    }
                    if let Some(obj) = k.as_object() {
                        for key in obj.keys() {
                            if !["t", "value", "easing"].contains(&key.as_str()) {
                                bail!("{}: unknown key '{}' (use t, value, easing)", kp, key);
                            }
                        }
                    }
                    if t < last {
                        bail!("{}: keyframes must be sorted by t ({} after {})", kp, t, last);
                    }
                    last = t;
                }
            }
        }
        for k in ["start", "end", "x", "y", "opacity", "scale", "rotation"] {
            if let Some(v) = self.obj.get(k) {
                if !v.is_number() {
                    bail!("{}: '{}' must be a number, got {}", self.path, k, v);
                }
            }
        }
        if let Some(o) = self.obj.get("opacity").and_then(|v| v.as_f64()) {
            if !(0.0..=1.0).contains(&o) {
                bail!("{}: opacity must be within 0..1, got {}", self.path, o);
            }
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------

pub fn load(path: &Path) -> Result<Spec> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read spec {}", path.display()))?;
    let spec: Spec = serde_json::from_str(&text).map_err(|e| {
        anyhow!(
            "{}: invalid spec JSON at line {}, column {}: {}",
            path.display(),
            e.line(),
            e.column(),
            e
        )
    })?;
    validate(&spec).with_context(|| format!("invalid spec {}", path.display()))?;
    Ok(spec)
}

pub fn validate(spec: &Spec) -> Result<()> {
    let c = &spec.canvas;
    if c.w < 64 || c.h < 64 || c.w > 4096 || c.h > 4096 {
        bail!("canvas: w/h must be within 64..4096, got {}x{}", c.w, c.h);
    }
    if c.w % 2 != 0 || c.h % 2 != 0 {
        bail!("canvas: w and h must be even for yuv420p encoding, got {}x{}", c.w, c.h);
    }
    if c.fps == 0 || c.fps > 120 {
        bail!("canvas: fps must be within 1..120, got {}", c.fps);
    }
    if spec.scenes.is_empty() {
        bail!("scenes: at least one scene is required");
    }
    let mut total = 0.0;
    for (i, s) in spec.scenes.iter().enumerate() {
        let p = format!("scenes[{}]", i);
        if !(s.duration > 0.05) {
            bail!("{}: duration must be > 0.05 s, got {}", p, s.duration);
        }
        if let Some(TransitionSpec::Full { duration: Some(d), .. }) = &s.transition {
            if *d < 0.0 || *d >= s.duration {
                bail!("{}.transition: duration {} must be >= 0 and shorter than the scene ({} s)", p, d, s.duration);
            }
            if i > 0 && *d >= spec.scenes[i - 1].duration {
                bail!("{}.transition: duration {} must be shorter than the previous scene", p, d);
            }
        }
        if let Some(v) = &s.valign {
            if !["top", "center", "bottom"].contains(&v.as_str()) {
                bail!("{}: valign must be top, center or bottom, got '{}'", p, v);
            }
        }
        for (j, l) in s.layers.iter().enumerate() {
            let lp = format!("{}.layers[{}]", p, j);
            let ls = LayerSpec::parse(l, &lp)?;
            if let (Some(st), Some(en)) = (ls.get::<f32>("start")?, ls.get::<f32>("end")?) {
                if en <= st {
                    bail!("{}: end ({}) must be after start ({})", ls.path, en, st);
                }
            }
        }
        total += s.duration;
    }
    if let Some(d) = spec.duration {
        let frame = 1.0 / c.fps as f32;
        if (d - total).abs() > frame {
            bail!(
                "duration: {} s does not match the sum of scene durations ({:.3} s). Remove 'duration' or fix the scenes.",
                d,
                total
            );
        }
    }
    Ok(())
}

pub fn total_duration(spec: &Spec) -> f32 {
    spec.scenes.iter().map(|s| s.duration).sum()
}
