//! Font discovery. A font reference is a list of candidates; each candidate is a file name
//! (searched case-insensitively in assets/fonts and the system font folders) or, on Linux/macOS,
//! a family name resolved through `fc-match`. The first candidate that loads wins.

use anyhow::{anyhow, Result};
use fontdue::{Font, FontSettings};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

static INDEX: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();
static LOADED: OnceLock<Mutex<HashMap<PathBuf, Arc<Font>>>> = OnceLock::new();
static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Fallback chain used when none of a style's candidates exist on this machine.
pub const FALLBACKS: &[&str] = &[
    "segoeui.ttf",
    "arial.ttf",
    "DejaVuSans.ttf",
    "LiberationSans-Regular.ttf",
    "NotoSans-Regular.ttf",
    "Helvetica.ttc",
];

pub fn set_root(root: &Path) {
    let _ = ROOT.set(root.to_path_buf());
}

fn search_dirs() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(r) = ROOT.get() {
        v.push(r.join("assets").join("fonts"));
    }
    if let Ok(windir) = std::env::var("WINDIR") {
        v.push(PathBuf::from(windir).join("Fonts"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        v.push(PathBuf::from(local).join("Microsoft/Windows/Fonts"));
    }
    for d in [
        "/usr/share/fonts",
        "/usr/local/share/fonts",
        "/System/Library/Fonts",
        "/Library/Fonts",
    ] {
        v.push(PathBuf::from(d));
    }
    if let Ok(home) = std::env::var("HOME") {
        let h = PathBuf::from(home);
        v.push(h.join(".fonts"));
        v.push(h.join(".local/share/fonts"));
        v.push(h.join("Library/Fonts"));
    }
    v
}

fn walk(dir: &Path, depth: usize, out: &mut HashMap<String, PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 4 {
                walk(&p, depth + 1, out);
            }
        } else if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".ttf") || lower.ends_with(".otf") || lower.ends_with(".ttc") {
                out.entry(lower).or_insert(p.clone());
            }
        }
    }
}

fn index() -> &'static HashMap<String, PathBuf> {
    INDEX.get_or_init(|| {
        let mut m = HashMap::new();
        for d in search_dirs() {
            walk(&d, 0, &mut m);
        }
        m
    })
}

fn fc_match(family: &str) -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    let out = std::process::Command::new("fc-match")
        .arg("-f")
        .arg("%{file}")
        .arg(family)
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

fn locate(candidate: &str) -> Option<PathBuf> {
    let p = Path::new(candidate);
    if p.is_absolute() && p.exists() {
        return Some(p.to_path_buf());
    }
    let lower = candidate.to_ascii_lowercase();
    if let Some(p) = index().get(&lower) {
        return Some(p.clone());
    }
    for ext in [".ttf", ".otf"] {
        if let Some(p) = index().get(&(lower.clone() + ext)) {
            return Some(p.clone());
        }
    }
    if !lower.ends_with(".ttf") && !lower.ends_with(".otf") {
        return fc_match(candidate);
    }
    None
}

fn load_path(p: &Path) -> Result<Arc<Font>> {
    let cache = LOADED.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(f) = cache.lock().unwrap().get(p) {
        return Ok(f.clone());
    }
    let bytes = std::fs::read(p).map_err(|e| anyhow!("cannot read font {}: {}", p.display(), e))?;
    let font = Font::from_bytes(
        bytes,
        FontSettings {
            scale: 64.0,
            ..FontSettings::default()
        },
    )
    .map_err(|e| anyhow!("cannot parse font {}: {}", p.display(), e))?;
    let f = Arc::new(font);
    cache.lock().unwrap().insert(p.to_path_buf(), f.clone());
    Ok(f)
}

/// Resolve the first loadable candidate (then the global fallbacks). Returns the font and the
/// file it came from, so callers can report which font was really used.
pub fn resolve(candidates: &[String]) -> Result<(Arc<Font>, PathBuf)> {
    for c in candidates.iter().map(|s| s.as_str()).chain(FALLBACKS.iter().copied()) {
        if let Some(p) = locate(c) {
            if let Ok(f) = load_path(&p) {
                return Ok((f, p));
            }
        }
    }
    Err(anyhow!(
        "no usable font found for {:?} (also tried {:?}). Put a .ttf in assets/fonts/",
        candidates,
        FALLBACKS
    ))
}
