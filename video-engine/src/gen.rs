//! Spec generator: niche copy (content/niches.json) x style presets -> scene specs.
//!
//! Numbering: within niche n, the video at position p (0..9) uses style (p + n) % 10, so the
//! landscape slot (every 10th video overall, position 9) lands on a different style per niche.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Deserialize)]
struct Hook {
    kicker: Option<String>,
    text: String,
}

#[derive(Deserialize)]
struct Cta {
    text: String,
    sub: Option<String>,
}

#[derive(Deserialize)]
struct Video {
    hook: Hook,
    beats: Vec<Value>,
    cta: Cta,
}

#[derive(Deserialize)]
struct Niche {
    label: String,
    icon: String,
    videos: Vec<Video>,
}

fn words(s: &str) -> usize {
    s.split_whitespace().count()
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string()).filter(|x| !x.is_empty())
}

/// Convert one content beat into (scene layers, reading words, extra seconds).
fn beat_layers(b: &Value, warn: &mut Vec<String>, ctx: &str) -> Result<(Vec<Value>, usize, f32)> {
    let ty = b.get("type").and_then(|t| t.as_str()).unwrap_or("");
    let mut wc = 0;
    let mut check = |field: &str, text: &str, max: usize| {
        let n = words(text);
        if n > max {
            warn.push(format!("{}: {} has {} words (max {}): \"{}\"", ctx, field, n, max, text));
        }
        n
    };
    let out = match ty {
        "headline" => {
            let text = s(b, "text").context("headline.text")?;
            wc += check("headline", &text, 8);
            let mut l = json!({"type": "headline", "text": text});
            if let Some(sub) = s(b, "sub") {
                wc += check("sub", &sub, 9);
                l["sub"] = json!(sub);
            }
            (vec![l], 0.0)
        }
        "bullets" => {
            let items: Vec<String> = serde_json::from_value(b["items"].clone()).context("bullets.items")?;
            for it in &items {
                wc += check("bullet", it, 5);
            }
            let mut l = json!({"type": "bullet_list", "items": items});
            if let Some(t) = s(b, "title") {
                wc += check("bullets.title", &t, 4);
                l["title"] = json!(t);
            }
            (vec![l], 0.5)
        }
        "stat" => {
            let mut l = json!({"type": "stat_counter", "value": b["value"].clone()});
            for k in ["prefix", "suffix"] {
                if let Some(v) = s(b, k) {
                    l[k] = json!(v);
                }
            }
            if let Some(d) = b.get("decimals") {
                l["decimals"] = d.clone();
            }
            if let Some(label) = s(b, "label") {
                wc += check("stat.label", &label, 6);
                l["label"] = json!(label);
            }
            (vec![l], 0.3)
        }
        "quote" => {
            let text = s(b, "text").context("quote.text")?;
            wc += check("quote", &text, 14);
            let mut l = json!({"type": "quote", "text": text});
            if let Some(a) = s(b, "author") {
                l["author"] = json!(a);
            }
            (vec![l], 0.4)
        }
        "chart" => {
            let mut l = json!({"type": "bar_chart", "bars": b["bars"].clone()});
            if let Some(t) = s(b, "title") {
                wc += check("chart.title", &t, 5);
                l["title"] = json!(t);
            }
            if let Some(u) = s(b, "unit") {
                l["unit"] = json!(u);
            }
            wc += 3;
            (vec![l], 0.8)
        }
        "progress" => {
            let label = s(b, "label").unwrap_or_default();
            wc += check("progress.label", &label, 6);
            (vec![json!({"type": "progress_bar", "label": label, "value": b["value"].clone()})], 0.3)
        }
        other => bail!("{}: unknown beat type '{}'", ctx, other),
    };
    Ok((out.0, wc, out.1))
}

pub fn generate(root: &Path, content: &Path, out: &Path, only_styles: Option<&str>, sample: bool) -> Result<()> {
    let text = std::fs::read_to_string(content).with_context(|| format!("reading {}", content.display()))?;
    let niches: BTreeMap<String, Niche> = serde_json::from_str(&text).context("parsing content file")?;
    let order = [
        "real_estate", "fitness", "finance", "cooking", "travel", "tech_news", "motivation", "science", "music_promo", "ecommerce",
    ];
    let styles = [
        "minimal_clean", "kinetic_typography", "neon_synthwave", "corporate_professional", "retro_vhs", "brutalist", "glassmorphism",
        "hand_drawn", "luxury", "playful_bouncy",
    ];
    for st in styles {
        if !root.join("styles").join(format!("{}.json", st)).exists() {
            bail!("style preset {} missing", st);
        }
    }
    let only: Option<Vec<&str>> = only_styles.map(|s| s.split(',').map(|x| x.trim()).collect());
    std::fs::create_dir_all(out)?;
    let mut warn = Vec::new();
    let mut count = 0;
    for (n, niche_key) in order.iter().enumerate() {
        let niche = niches.get(*niche_key).with_context(|| format!("content has no niche '{}'", niche_key))?;
        if niche.videos.len() < 10 {
            bail!("niche {} has only {} videos", niche_key, niche.videos.len());
        }
        for p in 0..10 {
            let si = (p + n) % 10;
            let style = styles[si];
            if let Some(o) = &only {
                if !o.contains(&style) {
                    continue;
                }
            }
            // --sample: one video per style (style i with niche i), for milestone 2.
            if sample && si != n {
                continue;
            }
            let k = n * 10 + p; // 0-based global index
            let landscape = (k + 1) % 10 == 0;
            let v = &niche.videos[si];
            let ctx = format!("{}#{}", niche_key, si);
            let mut scenes: Vec<(f32, Vec<Value>)> = Vec::new();
            // Hook
            let mut hook_layers = Vec::new();
            let hook_icon = !matches!(style, "kinetic_typography" | "brutalist" | "retro_vhs");
            if hook_icon {
                hook_layers.push(json!({"type": "icon", "name": niche.icon, "size": 150}));
            }
            let mut h = json!({"type": "headline", "text": v.hook.text, "size": "xl"});
            if words(&v.hook.text) > 7 {
                warn.push(format!("{}: hook has {} words (max 7)", ctx, words(&v.hook.text)));
            }
            if let Some(kk) = &v.hook.kicker {
                h["kicker"] = json!(kk);
            }
            hook_layers.push(h);
            scenes.push((2.4, hook_layers));
            if !(3..=5).contains(&v.beats.len()) {
                warn.push(format!("{}: {} beats (want 3-5)", ctx, v.beats.len()));
            }
            for (bi, b) in v.beats.iter().enumerate() {
                let (layers, wc, extra) = beat_layers(b, &mut warn, &format!("{} beat {}", ctx, bi))?;
                // ~3.3 words/s reading speed plus time for the entrance.
                let d = (1.4 + wc as f32 / 3.3 + extra).clamp(2.4, 4.2);
                scenes.push((d, layers));
            }
            let mut cta = json!({"type": "cta", "text": v.cta.text});
            if let Some(sub) = &v.cta.sub {
                cta["sub"] = json!(sub);
            }
            if words(&v.cta.text) > 5 {
                warn.push(format!("{}: cta has {} words (max 5)", ctx, words(&v.cta.text)));
            }
            scenes.push((2.8, vec![cta]));
            // Fit total into 12-20 s.
            let total: f32 = scenes.iter().map(|s| s.0).sum();
            let target = total.clamp(12.5, 19.5);
            let k_scale = target / total;
            let mut scene_vals = Vec::new();
            for (d, layers) in scenes {
                let d = ((d * k_scale) as f64 * 10.0).round() / 10.0;
                scene_vals.push(json!({"duration": d, "layers": layers}));
            }
            let mut meta = Map::new();
            meta.insert("index".into(), json!(k + 1));
            meta.insert("niche".into(), json!(niche_key));
            meta.insert("niche_label".into(), json!(niche.label));
            meta.insert("style".into(), json!(style));
            meta.insert("title".into(), json!(v.hook.text));
            meta.insert("orientation".into(), json!(if landscape { "landscape" } else { "portrait" }));
            let spec = json!({
                "canvas": if landscape { json!({"w": 1920, "h": 1080, "fps": 30}) } else { json!({"w": 1080, "h": 1920, "fps": 30}) },
                "style": style,
                "audio": {"seed": k as u64 * 7 + 3},
                "meta": Value::Object(meta),
                "scenes": scene_vals,
            });
            let name = format!("{:03}_{}_{}.json", k + 1, niche_key, style);
            std::fs::write(out.join(&name), serde_json::to_string_pretty(&spec)?)?;
            count += 1;
        }
    }
    for w in &warn {
        eprintln!("  content warning: {}", w);
    }
    println!("wrote {} specs to {} ({} content warnings)", count, out.display(), warn.len());
    Ok(())
}
