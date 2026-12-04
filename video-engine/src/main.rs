//! video-engine: a from-scratch short-form video renderer.
//! Frames are drawn with tiny-skia + fontdue; ffmpeg is only the encoder/muxer.

mod audio;
mod blocks;
mod captions;
mod color;
mod compile;
mod effects;
mod encode;
mod fonts;
mod gen;
mod layers;
mod media;
mod qa;
mod render;
mod script;
mod spec;
mod style;
mod text;
mod timeline;
mod transitions;

use anyhow::{anyhow, bail, Context, Result};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Parser)]
#[command(name = "video-engine", about = "Render short-form videos from JSON scene specs")]
struct Cli {
    /// Engine root (folder containing styles/). Default: auto-detect from the current directory.
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Render one spec to MP4 (+ thumbnail).
    Render {
        spec: PathBuf,
        /// Output folder, or an .mp4 file name (default: <root>/out for specs inside the engine
        /// folder, otherwise an out/ folder next to the spec)
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long, default_value = "veryfast")]
        preset: String,
        #[arg(long, default_value_t = 20)]
        crf: u32,
    },
    /// Render every *.json spec in a folder, a few videos at a time.
    RenderBatch {
        dir: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
        /// Concurrent videos (default: CPU cores / 2).
        #[arg(long)]
        jobs: Option<usize>,
        /// Only specs whose file name contains this text.
        #[arg(long)]
        only: Option<String>,
        /// Skip specs whose MP4 already exists.
        #[arg(long)]
        skip_existing: bool,
        #[arg(long, default_value = "veryfast")]
        preset: String,
        #[arg(long, default_value_t = 20)]
        crf: u32,
    },
    /// Render chosen frames to PNG without encoding. Frames: numbers or percentages (0,45,50%).
    Preview {
        spec: PathBuf,
        #[arg(long, default_value = "0%,25%,50%,75%,95%")]
        frames: String,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Parse and compile specs, print layout/contrast warnings. Exit code 1 on errors.
    Validate { specs: Vec<PathBuf> },
    /// Generate niche x style specs from a content file.
    GenSpecs {
        #[arg(long, default_value = "content/niches.json")]
        content: PathBuf,
        #[arg(long, default_value = "specs")]
        out: PathBuf,
        /// Only these styles (comma separated)
        #[arg(long)]
        styles: Option<String>,
        /// Only video index N of each niche x style pairing scheme (see gen.rs)
        #[arg(long)]
        sample: bool,
    },
    /// Contact sheet: N frames per video extracted from the MP4s with ffmpeg.
    ContactSheet {
        /// MP4 files or folders
        inputs: Vec<PathBuf>,
        #[arg(long, default_value = "out/contact_sheet.png")]
        out: PathBuf,
        #[arg(long, default_value_t = 5)]
        frames: usize,
        /// Width of each cell in px
        #[arg(long, default_value_t = 180)]
        cell: u32,
    },
    /// ffprobe checks for every MP4 in a folder; writes qa_probe.csv next to them.
    Probe { dir: PathBuf },
    /// Build gallery/index.html from rendered videos.
    Gallery {
        #[arg(long, default_value = "out")]
        out: PathBuf,
        #[arg(long, default_value = "specs")]
        specs: PathBuf,
        #[arg(long, default_value = "gallery/index.html")]
        html: PathBuf,
    },
    /// List style presets with descriptions.
    Styles,
    /// Time single-threaded frame rendering (no encoding). VE_SKIP=bg,scene,overlay,post disables stages.
    Bench {
        spec: PathBuf,
        #[arg(long, default_value_t = 120)]
        frames: u32,
    },
}

fn find_root(explicit: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(r) = explicit {
        return Ok(r);
    }
    let mut cands: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        cands.extend(cwd.ancestors().map(|p| p.to_path_buf()));
        cands.push(cwd.join("video-engine"));
    }
    if let Ok(exe) = std::env::current_exe() {
        cands.extend(exe.ancestors().map(|p| p.to_path_buf()));
    }
    for c in cands {
        if c.join("styles").is_dir() && c.join("Cargo.toml").exists() {
            return Ok(c);
        }
    }
    bail!("cannot find the engine root (a folder with styles/ and Cargo.toml). Pass --root")
}

fn print_warnings(name: &str, w: &[String]) {
    for x in w {
        eprintln!("  warning [{}]: {}", name, x);
    }
}

fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "video".into())
}

/// Default output folder: `<root>/out` for specs inside the engine folder, so the repo's own
/// workflow is unchanged; `out/` next to the spec (or inside the spec folder) for anything else, so
/// the engine can be used from any project.
fn default_out(spec_or_dir: &Path, root: &Path, sub: Option<&str>) -> PathBuf {
    let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let sp = canon(spec_or_dir);
    let base = if sp.starts_with(canon(root)) {
        root.join("out")
    } else if sp.is_dir() {
        spec_or_dir.join("out")
    } else {
        spec_or_dir.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).join("out")
    };
    match sub {
        Some(s) => base.join(s),
        None => base,
    }
}

fn render_one(spec_path: &Path, root: &Path, out_dir: &Path, opts: &encode::EncodeOpts) -> Result<(encode::RenderStats, Vec<String>)> {
    render_to(spec_path, root, &out_dir.join(format!("{}.mp4", stem(spec_path))), opts)
}

fn render_to(spec_path: &Path, root: &Path, out: &Path, opts: &encode::EncodeOpts) -> Result<(encode::RenderStats, Vec<String>)> {
    let t0 = Instant::now();
    let (spec, c) = compile::load_and_compile(spec_path, root)?;
    let compile_secs = t0.elapsed().as_secs_f32();
    if std::env::var_os("VE_PROFILE").is_some() {
        eprintln!("[profile] compile {:.2}s", compile_secs);
    }
    let mut st = encode::render_video(&c, &spec, out, opts)?;
    st.wall_secs += compile_secs;
    st.fps = st.frames as f32 / st.wall_secs.max(1e-3);
    Ok((st, c.plan.warnings.clone()))
}

fn parse_frames(s: &str, total: u32) -> Result<Vec<u32>> {
    s.split(',')
        .map(|x| x.trim())
        .filter(|x| !x.is_empty())
        .map(|x| {
            if let Some(p) = x.strip_suffix('%') {
                let v: f32 = p.parse().with_context(|| format!("bad frame '{}'", x))?;
                Ok(((v / 100.0) * total as f32).floor().min(total.saturating_sub(1) as f32) as u32)
            } else {
                x.parse::<u32>().with_context(|| format!("bad frame '{}'", x))
            }
        })
        .collect()
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let root = find_root(cli.root.clone())?;
    fonts::set_root(&root);
    match cli.cmd {
        Cmd::Render { spec, out, preset, crf } => {
            let target = out.unwrap_or_else(|| default_out(&spec, &root, None));
            let file = if target.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
                target
            } else {
                target.join(format!("{}.mp4", stem(&spec)))
            };
            let out_dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
            let opts = encode::EncodeOpts { preset, crf, thumb_dir: Some(out_dir.join("thumbs")), ..Default::default() };
            let (st, w) = render_to(&spec, &root, &file, &opts)?;
            print_warnings(&stem(&spec), &w);
            println!(
                "rendered {} : {} frames, {:.1}s video in {:.2}s wall = {:.1} fps ({:.2}x realtime; audio synth {:.2}s)",
                file.display(),
                st.frames,
                st.duration,
                st.wall_secs,
                st.fps,
                st.duration / st.wall_secs,
                st.audio_secs
            );
        }
        Cmd::RenderBatch { dir, out, jobs, only, skip_existing, preset, crf } => {
            let out_dir = out.unwrap_or_else(|| default_out(&dir, &root, None));
            std::fs::create_dir_all(&out_dir)?;
            let mut specs: Vec<PathBuf> = std::fs::read_dir(&dir)
                .with_context(|| format!("cannot read {}", dir.display()))?
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
                .filter(|p| only.as_ref().map(|o| stem(p).contains(o.as_str())).unwrap_or(true))
                .filter(|p| !skip_existing || !out_dir.join(format!("{}.mp4", stem(p))).exists())
                .collect();
            specs.sort();
            let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
            let jobs = jobs.unwrap_or((cores / 2).max(1)).max(1);
            let x264_threads = (cores / jobs).max(1);
            println!("rendering {} specs with {} concurrent jobs ({} cores, x264 threads {})", specs.len(), jobs, cores, x264_threads);
            let opts = encode::EncodeOpts { preset, crf, threads: x264_threads, thumb_dir: Some(out_dir.join("thumbs")), ..Default::default() };
            let next = Arc::new(AtomicUsize::new(0));
            let specs = Arc::new(specs);
            let log: Arc<Mutex<Vec<(String, Result<encode::RenderStats, String>, Vec<String>)>>> = Arc::new(Mutex::new(Vec::new()));
            let t0 = Instant::now();
            let mut handles = Vec::new();
            for _ in 0..jobs.min(specs.len()) {
                let (next, specs, log, root, out_dir, opts) = (next.clone(), specs.clone(), log.clone(), root.clone(), out_dir.clone(), opts.clone());
                handles.push(std::thread::spawn(move || loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= specs.len() {
                        break;
                    }
                    let p = &specs[i];
                    let name = stem(p);
                    match render_one(p, &root, &out_dir, &opts) {
                        Ok((st, w)) => {
                            println!(
                                "[{:>3}/{}] {:<40} {:>5.1}s video  {:>6.2}s wall  {:>6.1} fps{}",
                                i + 1,
                                specs.len(),
                                name,
                                st.duration,
                                st.wall_secs,
                                st.fps,
                                if w.is_empty() { String::new() } else { format!("  ({} warnings)", w.len()) }
                            );
                            log.lock().unwrap().push((name, Ok(st), w));
                        }
                        Err(e) => {
                            eprintln!("[{:>3}/{}] {} FAILED: {:#}", i + 1, specs.len(), name, e);
                            log.lock().unwrap().push((name, Err(format!("{:#}", e)), vec![]));
                        }
                    }
                }));
            }
            for h in handles {
                let _ = h.join();
            }
            let wall = t0.elapsed().as_secs_f32();
            let mut log = log.lock().unwrap();
            log.sort_by(|a, b| a.0.cmp(&b.0));
            let mut csv = String::from("video,duration_s,frames,wall_s,fps,realtime_x,warnings,error\n");
            let (mut ok, mut frames, mut vid_secs, mut sum_wall) = (0, 0u64, 0.0f32, 0.0f32);
            for (name, r, w) in log.iter() {
                match r {
                    Ok(st) => {
                        ok += 1;
                        frames += st.frames as u64;
                        vid_secs += st.duration;
                        sum_wall += st.wall_secs;
                        csv += &format!("{},{:.2},{},{:.2},{:.1},{:.2},\"{}\",\n", name, st.duration, st.frames, st.wall_secs, st.fps, st.duration / st.wall_secs, w.join(" | ").replace('"', "'"));
                    }
                    Err(e) => csv += &format!("{},,,,,,,\"{}\"\n", name, e.replace('"', "'")),
                }
            }
            std::fs::write(out_dir.join("render_log.csv"), csv)?;
            println!(
                "\n{} / {} ok. Batch wall {:.1}s for {:.0}s of video ({} frames): throughput {:.1} fps overall; mean per-video {:.1} fps ({:.2}x realtime per video while {} run concurrently)",
                ok,
                log.len(),
                wall,
                vid_secs,
                frames,
                frames as f32 / wall,
                frames as f32 / sum_wall.max(1e-3),
                vid_secs / sum_wall.max(1e-3),
                jobs
            );
            if ok < log.len() {
                bail!("{} videos failed", log.len() - ok);
            }
        }
        Cmd::Preview { spec, frames, out } => {
            let (_, c) = compile::load_and_compile(&spec, &root)?;
            print_warnings(&stem(&spec), &c.plan.warnings);
            let fr = parse_frames(&frames, c.plan.frames)?;
            let out_dir = out.unwrap_or_else(|| default_out(&spec, &root, Some("preview")));
            let t0 = Instant::now();
            let files = encode::preview(&c, &fr, &out_dir, &stem(&spec))?;
            for f in &files {
                println!("{}", f.display());
            }
            eprintln!("{} frames in {:.2}s (fonts: {})", files.len(), t0.elapsed().as_secs_f32(), c.fonts_used.join(", "));
        }
        Cmd::Validate { specs } => {
            let mut failed = 0;
            for s in &specs {
                match compile::load_and_compile(s, &root) {
                    Ok((sp, c)) => {
                        println!("ok   {} ({:.1}s, {} scenes, style {})", s.display(), c.plan.duration, sp.scenes.len(), c.style.name);
                        print_warnings(&stem(s), &c.plan.warnings);
                    }
                    Err(e) => {
                        failed += 1;
                        println!("FAIL {}: {:#}", s.display(), e);
                    }
                }
            }
            if failed > 0 {
                return Err(anyhow!("{} spec(s) failed validation", failed));
            }
        }
        Cmd::GenSpecs { content, out, styles, sample } => {
            let content = if content.is_absolute() { content } else { root.join(content) };
            let out = if out.is_absolute() { out } else { root.join(out) };
            gen::generate(&root, &content, &out, styles.as_deref(), sample)?;
        }
        Cmd::ContactSheet { inputs, out, frames, cell } => {
            qa::contact_sheet(&inputs, &out, frames, cell)?;
            println!("{}", out.display());
        }
        Cmd::Probe { dir } => qa::probe_dir(&dir)?,
        Cmd::Gallery { out, specs, html } => {
            let r = |p: PathBuf| if p.is_absolute() { p } else { root.join(p) };
            qa::gallery(&root, &r(out), &r(specs), &r(html))?;
        }
        Cmd::Bench { spec, frames } => {
            let (_, c) = compile::load_and_compile(&spec, &root)?;
            let p = &c.plan;
            let mut buf = vec![0u8; (p.w * p.h * 4) as usize];
            let n = frames.min(p.frames);
            let step = (p.frames / n.max(1)).max(1);
            let t0 = Instant::now();
            for i in 0..n {
                p.render_frame((i * step).min(p.frames - 1), &mut buf);
            }
            let ms = t0.elapsed().as_secs_f32() * 1000.0 / n as f32;
            println!("{}: {:.2} ms/frame single-threaded ({:.0} fps/core) VE_SKIP={}", stem(&spec), ms, 1000.0 / ms, std::env::var("VE_SKIP").unwrap_or_default());
        }
        Cmd::Styles => {
            for name in style::list_presets(&root.join("styles")) {
                match style::load(&root.join("styles"), &name, None) {
                    Ok(s) => println!("{:<22} {} — {}
{:<22} suits: {}", s.name, s.label, s.description, "", s.suits.join(", ")),
                    Err(e) => println!("{:<22} ERROR {:#}", name, e),
                }
            }
        }
    }
    Ok(())
}
