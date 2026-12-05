//! Style presets (styles/<name>.json). A spec references a preset by name and may deep-merge
//! `overrides` onto it. A style controls palette, fonts, typography, layout, motion, transitions,
//! cards and decorations, background/overlay layers, post effects and the music.

use crate::color::Palette;
use crate::effects::PostFx;
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fonts {
    pub heading: Vec<String>,
    pub body: Vec<String>,
    /// Kickers, labels, numbers.
    pub accent: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Glow {
    pub color: String,
    #[serde(default = "d24")]
    pub radius: f32,
    #[serde(default = "d1")]
    pub strength: f32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shadow {
    pub color: String,
    #[serde(default)]
    pub dx: f32,
    #[serde(default = "d8")]
    pub dy: f32,
    #[serde(default = "d16")]
    pub blur: f32,
}

fn d1() -> f32 {
    1.0
}
fn d8() -> f32 {
    8.0
}
fn d16() -> f32 {
    16.0
}
fn d24() -> f32 {
    24.0
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Typo {
    pub heading_size: f32,
    pub body_size: f32,
    pub kicker_size: f32,
    pub stat_size: f32,
    pub heading_upper: bool,
    pub kicker_upper: bool,
    pub heading_tracking: f32,
    pub kicker_tracking: f32,
    pub body_tracking: f32,
    pub line_height: f32,
    pub align: String,
    /// "wrap" (normal) or "fit_lines" (each line scaled to fill the width).
    pub heading_mode: String,
    pub heading_color: String,
    /// Optional vertical gradient for headings (overrides heading_color).
    pub heading_fill: Vec<String>,
    /// Colour every other line of a fit_lines heading with these colours in turn.
    pub line_colors: Vec<String>,
    pub glow: Option<Glow>,
    pub shadow: Option<Shadow>,
    /// "none", "box" (solid slab behind each line), "marker" (highlighter swipe).
    pub highlight: String,
    pub highlight_color: String,
    /// Rich-text markup in every text block (`*emphasis*`, `x^2`, `H_2O`, `{color|text}`).
    pub markup: bool,
    /// Colour of `*emphasis*` when markup is on.
    pub emphasis_color: String,
}

impl Default for Typo {
    fn default() -> Self {
        Typo {
            heading_size: 100.0,
            body_size: 44.0,
            kicker_size: 32.0,
            stat_size: 220.0,
            heading_upper: false,
            kicker_upper: true,
            heading_tracking: 0.0,
            kicker_tracking: 0.2,
            body_tracking: 0.0,
            line_height: 1.08,
            align: "center".into(),
            heading_mode: "wrap".into(),
            heading_color: "text".into(),
            heading_fill: vec![],
            line_colors: vec![],
            glow: None,
            shadow: None,
            highlight: "none".into(),
            highlight_color: "accent".into(),
            markup: false,
            emphasis_color: "accent".into(),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LayoutStyle {
    /// Horizontal safe margin as a fraction of canvas width.
    pub margin_x: f32,
    /// Vertical safe margin as a fraction of canvas height.
    pub margin_y: f32,
    /// Gap between stacked blocks, in units.
    pub gap: f32,
    pub valign: String,
    /// Override margin_y at the top / bottom (e.g. keep text above a synthwave sun).
    pub margin_top: Option<f32>,
    pub margin_bottom: Option<f32>,
}

impl Default for LayoutStyle {
    fn default() -> Self {
        LayoutStyle {
            margin_x: 0.09,
            margin_y: 0.11,
            gap: 56.0,
            valign: "center".into(),
            margin_top: None,
            margin_bottom: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Motion {
    /// Enter preset applied to blocks: fade, fade_up, slide_left, slide_right, pop, zoom_in,
    /// drop, slam, typewriter, cut.
    pub enter: String,
    /// How headline text animates: block, lines, words, chars.
    pub split: String,
    pub easing: String,
    pub duration: f32,
    /// Delay between words/lines/items inside a block.
    pub stagger: f32,
    /// Delay between consecutive blocks in a scene.
    pub block_stagger: f32,
    /// Time of the first enter in each scene.
    pub start: f32,
    pub exit: String,
    pub exit_duration: f32,
    /// Idle motion after entering: none, float, pulse, wobble.
    pub ambient: String,
    pub count_duration: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Motion {
            enter: "fade_up".into(),
            split: "lines".into(),
            easing: "ease_out".into(),
            duration: 0.6,
            stagger: 0.08,
            block_stagger: 0.25,
            start: 0.12,
            exit: "none".into(),
            exit_duration: 0.3,
            ambient: "none".into(),
            count_duration: 1.3,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TransitionStyle {
    #[serde(rename = "type")]
    pub kind: String,
    pub duration: f32,
    pub easing: String,
    pub dir: String,
    /// Edge bar colour for wipes / flash colour. "transparent" for none.
    pub color: String,
    /// Optional per-scene rotation of kinds (overrides `type` when non-empty).
    pub cycle: Vec<String>,
}

impl Default for TransitionStyle {
    fn default() -> Self {
        TransitionStyle {
            kind: "crossfade".into(),
            duration: 0.5,
            easing: "ease_in_out".into(),
            dir: "left".into(),
            color: "transparent".into(),
            cycle: vec![],
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Card {
    /// none, solid, glass, sketch, outline, brutal
    pub kind: String,
    pub radius: f32,
    pub padding: f32,
    pub color: String,
    pub border: String,
    pub border_width: f32,
    pub shadow: bool,
    pub blur: f32,
    /// Block types that get a card.
    pub apply_to: Vec<String>,
}

impl Default for Card {
    fn default() -> Self {
        Card {
            kind: "none".into(),
            radius: 24.0,
            padding: 48.0,
            color: "surface".into(),
            border: "transparent".into(),
            border_width: 2.0,
            shadow: false,
            blur: 40.0,
            apply_to: vec![
                "stat_counter".into(),
                "bullet_list".into(),
                "bar_chart".into(),
                "line_chart".into(),
                "pie_chart".into(),
                "quote".into(),
                "progress_bar".into(),
            ],
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Decor {
    /// Kicker treatment: text, pill, box, lines, prompt, circled
    pub kicker: String,
    /// Under-headline decoration: none, bar, rule, scribble, neon
    pub underline: String,
    /// Bullet markers: dash, check, dot_num, square_num, diamond, chevron, checkbox, glass_dot
    pub bullet: String,
    /// CTA button: pill, brutal, outline, sketch, neon, underline, block, inverted
    pub button: String,
    /// Draw strokes wobbly (hand-drawn) and re-randomise them at `boil_fps`.
    pub sketchy: bool,
    pub boil_fps: f32,
    /// Show the niche icon on hook scenes.
    pub hook_icon: bool,
    /// Burst of confetti behind the CTA.
    pub cta_confetti: bool,
}

impl Default for Decor {
    fn default() -> Self {
        Decor {
            kicker: "text".into(),
            underline: "none".into(),
            bullet: "dash".into(),
            button: "pill".into(),
            sketchy: false,
            boil_fps: 0.0,
            hook_icon: true,
            cta_confetti: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Music {
    pub bpm: f32,
    /// MIDI note of the key's root (57 = A3).
    pub root: i32,
    /// major, minor, dorian, mixolydian, pentatonic, phrygian
    pub scale: String,
    /// Candidate progressions (scale degrees, 1-based); the seed picks one.
    pub progressions: Vec<Vec<i32>>,
    /// 16-step patterns: 'x' hit, 'o' accent/open, '.' rest.
    pub kick: String,
    pub snare: String,
    pub hat: String,
    pub bass_wave: String,
    pub bass_pattern: String,
    pub bass_cutoff: f32,
    /// none, saw, sine, organ, choir
    pub pad: String,
    pub pad_level: f32,
    pub pad_cutoff: f32,
    /// none, arp, pluck, bell, square
    pub lead: String,
    pub lead_pattern: String,
    pub lead_level: f32,
    pub lead_octave: i32,
    pub swing: f32,
    /// Tape hiss level.
    pub hiss: f32,
    /// Pitch wobble depth in cents (VHS wow & flutter).
    pub wow: f32,
    /// whoosh, thump, riser, none
    pub sfx: String,
    /// Low-pass the whole mix (lo-fi), Hz; 0 = off.
    pub lowpass: f32,
    pub level: f32,
}

impl Default for Music {
    fn default() -> Self {
        Music {
            bpm: 100.0,
            root: 57,
            scale: "major".into(),
            progressions: vec![vec![1, 5, 6, 4]],
            kick: "x...x...x...x...".into(),
            snare: "....x.......x...".into(),
            hat: "..x...x...x...x.".into(),
            bass_wave: "sine".into(),
            bass_pattern: "x.......x.......".into(),
            bass_cutoff: 600.0,
            pad: "saw".into(),
            pad_level: 0.25,
            pad_cutoff: 1500.0,
            lead: "none".into(),
            lead_pattern: "x.x.x.x.x.x.x.x.".into(),
            lead_level: 0.15,
            lead_octave: 5,
            swing: 0.0,
            hiss: 0.0,
            wow: 0.0,
            sfx: "whoosh".into(),
            lowpass: 0.0,
            level: 0.8,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Style {
    pub name: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub suits: Vec<String>,
    pub palette: Palette,
    pub fonts: Fonts,
    #[serde(default, rename = "type")]
    pub typo: Typo,
    #[serde(default)]
    pub layout: LayoutStyle,
    #[serde(default)]
    pub motion: Motion,
    #[serde(default)]
    pub transition: TransitionStyle,
    #[serde(default)]
    pub card: Card,
    #[serde(default)]
    pub decor: Decor,
    /// Primitive layers drawn behind every scene (global time).
    #[serde(default)]
    pub background: Vec<Value>,
    /// Per-scene background colours, cycled by scene index (replaces `background`).
    #[serde(default)]
    pub bg_cycle: Vec<String>,
    /// Primitive layers added to every scene (scene time). Text may use {scene} and {scenes}.
    #[serde(default)]
    pub scene_decor: Vec<Value>,
    /// Primitive layers drawn over everything (global time).
    #[serde(default)]
    pub overlay: Vec<Value>,
    #[serde(default)]
    pub post: Vec<PostFx>,
    #[serde(default)]
    pub music: Music,
}

fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(k) {
                    Some(bv) if bv.is_object() && v.is_object() => merge(bv, v),
                    _ => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (b, o) => *b = o.clone(),
    }
}

pub fn list_presets(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let p = e.path();
                    if p.extension().map(|x| x == "json").unwrap_or(false) {
                        p.file_stem().map(|s| s.to_string_lossy().to_string())
                    } else {
                        None
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn load(dir: &Path, name: &str, overrides: Option<&Value>) -> Result<Style> {
    load_for(dir, name, overrides, false)
}

/// Load a preset for a canvas orientation. A preset may carry a `"landscape": {...}` block that
/// is deep-merged over it when the canvas is wider than tall (before the spec's own overrides),
/// for things that cannot be expressed resolution-independently (e.g. synthwave's sun position).
pub fn load_for(dir: &Path, name: &str, overrides: Option<&Value>, landscape: bool) -> Result<Style> {
    let p = dir.join(format!("{}.json", name));
    if !p.exists() {
        let all = list_presets(dir);
        return Err(anyhow!(
            "style preset '{}' not found in {}{}. Available: {}",
            name,
            dir.display(),
            crate::spec::suggest(name, all.iter().map(|s| s.as_str())),
            all.join(", ")
        ));
    }
    let text = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
    let mut v: Value = serde_json::from_str(&text)
        .with_context(|| format!("style {} is not valid JSON", p.display()))?;
    let land = v.as_object_mut().and_then(|m| m.remove("landscape"));
    if let (true, Some(l)) = (landscape, &land) {
        merge(&mut v, l);
    }
    if let Some(o) = overrides {
        if !o.is_null() {
            if let Some(m) = o.as_object() {
                if m.contains_key("landscape") {
                    bail!("style overrides: put landscape-only changes in the preset's \"landscape\" block, not in spec overrides");
                }
            }
            merge(&mut v, o);
        }
    }
    let style: Style = serde_json::from_value(v).map_err(|e| {
        anyhow!("style '{}' (with overrides): {}", name, e)
    })?;
    // Fail early on bad colours.
    for k in crate::color::PALETTE_KEYS {
        let c = style.palette.get(k).unwrap();
        crate::color::parse_hex(c).with_context(|| format!("style '{}': palette.{}", name, k))?;
    }
    Ok(style)
}
