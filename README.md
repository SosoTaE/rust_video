# rust_video: a from-scratch short-form video engine in Rust

A video engine that turns a semantic JSON spec (hook, beats, CTA, style) into a finished MP4. Every frame is drawn by
our own code: tiny-skia for rasterising and fontdue for text. Keyframes, easing, compositing, transitions and
audio synthesis are written here too. ffmpeg encodes and muxes: raw RGBA goes in on stdin, and the output is
libx264, yuv420p, `+faststart`, with the mixed WAV muxed in. It also decodes any footage and audio files a spec uses.

Besides the semantic blocks (headline, stat, chart, CTA ...), specs can compose freely: nested groups with
their own clocks, masks and blend modes, SVG paths with draw-on, arrows and morphing, motion paths, a scene
camera, and repeaters. See `.claude/skills/video-engine/references/composition.md`. For what JSON can't describe
(simulations, generative art, recursion) a `script` layer runs sandboxed Rhai code every frame through a canvas-style
drawing API (`references/scripting.md`). Footage-based shorts use `video` layers, voice-over and music `tracks`
(music ducks under the voice automatically) and word-highlighted `captions` (`references/media.md`).

This repo includes 100 rendered videos: 10 niches × 10 visual styles, 1080×1920 at 30 fps, 12–20 s each, with every
10th video 1920×1080.

## Layout

| Path | What |
|---|---|
| `video-engine/src/` | The engine: spec → compile → parallel render → ffmpeg pipe, plus the audio synth, effects, transitions and blocks |
| `video-engine/styles/` | The 10 style presets (JSON) |
| `video-engine/content/niches.json` | Copy for the 10 niches, used by `gen-specs` |
| `video-engine/specs/` | The 100 generated specs |
| `video-engine/out/` | The 100 MP4s, `thumbs/`, `contact/` sheets, `render_log.csv`, `qa_probe.csv` |
| `video-engine/gallery/index.html` | Gallery filterable by niche and style (open it locally) |
| `video-engine/milestones/` | Milestone 1 (one video) and milestone 2 (10 styles + contact sheet) |
| `video-engine/demos/` | Explainer showcase (`how_planes_fly.json`), scripted simulations (`bell_curve.json`: random walks, a Galton board, a recursive tree), a footage short with voice-over, ducked music and captions (`media_demo.json`, inputs in `demos/media/`), line and pie/donut charts (`charts_demo.json`), a layer-filters showcase (`fx_showcase.json`: focus-pull blur, neon glow, drop shadows) and a feature test for groups, masks, blend modes, paths, morphing, motion paths, camera and repeat. Renders are in `demos/out/` |
| `video-engine/QA.md` | QA method, issues found, and fixes |
| `video-engine/DECISIONS.md` | Design and dependency decisions |
| `.claude/skills/video-engine/` | A Claude Code skill: how to write specs, pick styles, QA, and the pitfalls hit along the way |

## Build and run

Requires Rust (stable) and `ffmpeg`/`ffprobe` on `PATH`.

```sh
cd video-engine
cargo build --release

# one video
./target/release/video-engine render specs/001_real_estate_minimal_clean.json

# check frames without encoding
./target/release/video-engine preview specs/001_real_estate_minimal_clean.json --frames 0,50%,95%

# all 100 (about cores/2 concurrent jobs), then QA and gallery
./target/release/video-engine render-batch specs
./target/release/video-engine probe out
./target/release/video-engine contact-sheet out
./target/release/video-engine gallery
```

Other commands: `validate`, `gen-specs`, `styles`, `bench` (see `--help`).

## Results

- All 100 videos rendered OK and pass ffprobe, with 0 compile warnings and 0 `cargo build` warnings.
- The batch renders 1848 s of video in 196 s with 10 concurrent jobs: 283 fps aggregate, 9.4× realtime.
- A single video renders at 150–250 fps.
- Output is 301 MB in total.

See `video-engine/QA.md` for what was found and fixed, and for the known weak spots.

Not in the repo: the pre-fix milestone-2 VHS render (186 MB, over GitHub's file limit). Its fixed version is
`video-engine/out/041_travel_retro_vhs.mp4`.

## Fonts

No fonts are bundled. The engine uses system fonts and falls back to open fonts. See
`video-engine/assets/fonts/LICENSES.md`.
