---
name: video-engine
description: Render short-form marketing videos, explainers, animated diagrams, motion graphics, scripted simulations or generative visuals, and footage-based shorts with voice-over, music and word-highlighted captions (Reels/Shorts/TikTok, 1080x1920 or 1920x1080) from JSON scene specs with the rust_video Rust engine (at $VIDEO_ENGINE, or video-engine/ in that repo), usable from any project, which draws every frame itself and uses ffmpeg only to decode media and encode. Use when asked to make, batch-produce, restyle, fix or QA such videos, write or edit spec JSON, add a style/layer/transition to the engine, or check rendered MP4s. Covers the spec format, the 10 styles and which niches they suit, copywriting, the QA loop and the pitfalls already hit.
---

# video-engine

A from-scratch Rust renderer: spec JSON → compiled node tree → frames (tiny-skia + fontdue, rayon) →
raw RGBA piped into ffmpeg (libx264, yuv420p, +faststart) together with a WAV mixed from a procedural
synth and any audio files. There are no video or animation libraries, no stock assets and no network access.

## When to use / when not

**Use** for:
- Text-and-motion-graphics social videos: hooks, stats, bullets, quotes, charts, CTAs. Any of 10 niches × 10 styles.
- Batches of variants (same script in several styles, or many scripts in one style).
- Explainers, animated diagrams, logo stings and motion graphics: groups, masks, blend modes, SVG paths
  with draw-on, arrows and morphing, motion paths, a scene camera, and repeaters. See **`references/composition.md`**.
- Simulations, physics, generative art, recursive shapes and live plots: `script` layers in Rhai. See
  **`references/scripting.md`**.
- Footage-based shorts: `video` layers (full-bleed or picture-in-picture clips), voice-over and music
  `tracks` with automatic ducking, and `captions` with word highlighting. See **`references/media.md`**.
- Learning-card shorts (given → result → rule → next, synced to a voice-over): fill a content file and
  run `video-engine/demos/src/make_card_video.py` (see its docstring; example `demos/cards/`).
- Rich text: one word in the accent (`Make *one* word pop`), `x^2`, `H_2O`, `{yellow|spans}` with
  `markup: true` on a text layer or `"type": {"markup": true}` in the style (example `demos/rich_text.json`).
- Chalkboard lessons (handwritten chalk on a classroom board, written in step with the voice):
  run `demos/src/make_chalk_assets.py` once, then `demos/src/make_chalk_video.py` on a content file
  (example `demos/chalk/power_rule.json`: board lines with superscripts, circles, strike-outs, arrows).
- Fixing a spec that fails validation or looks wrong, and QA of rendered MP4s.
- Extending the engine: new layer type, shape, icon, easing, transition, style preset.

**Don't use** for:
- Multi-clip editing with many cuts, colour grading or lip-sync. The engine composites a few clips per
  scene; it isn't an NLE. Footage, voice and music must be supplied as files; there are no stock assets.
- Generating the voice itself. Make it with a TTS tool (ElevenLabs MCP if available, or offline Windows SAPI)
  and sync to its timestamps (`references/media.md`).
- Long-form (> 60 s), 3D, or anything needing a timeline editor UI. Use a real NLE.
- Brand-exact work with licensed fonts that aren't installed. Fonts are resolved from the system; see `video-engine/assets/fonts/LICENSES.md`.

## Where the engine is

The skill works from any project. The engine lives in the rust_video repository
(github.com/SosoTaE/rust_video), in its `video-engine/` folder. On this machine **`$VIDEO_ENGINE`** points
there (set in Claude's user settings). Paths written `video-engine/...` in this skill and its references
are relative to that repo, so read them as `$VIDEO_ENGINE/...`. Examples worth copying from are in
`$VIDEO_ENGINE/demos/`.

From another project, keep specs and media in that project and call the binary by its full path:

```bash
BIN="$VIDEO_ENGINE/target/release/video-engine"   # .exe on Windows; build it first if missing
$BIN validate video/promo.json
$BIN render video/promo.json                        # → video/out/promo.mp4 (+ video/out/thumbs/)
$BIN render video/promo.json --out dist/promo.mp4   # or name the file
$BIN preview video/promo.json --frames 0,50%        # → video/out/preview/
```

- The binary finds its styles and fonts from its own location, so the current directory doesn't matter.
- Media paths in a spec are relative to the spec file.
- Default output: a spec outside the engine folder renders to `out/` next to the spec. Specs inside the
  engine folder render to `$VIDEO_ENGINE/out` as before.
- Engine changes (new layers, styles, fixes) are made in `$VIDEO_ENGINE`, and committed and pushed there.

If `$VIDEO_ENGINE` is unset (another machine), clone the repo, build it, and use its `video-engine/` folder.

## Build and run

Requirements: Rust stable and `ffmpeg`/`ffprobe` on PATH (or set the `FFMPEG` env var to the binary).

```bash
cd video-engine
cargo build --release            # must stay warning-free. --offline works once deps are cached
BIN=./target/release/video-engine   # .exe on Windows

$BIN validate specs/001_real_estate_minimal_clean.json      # parse + compile + layout/contrast warnings
$BIN preview  specs/001_real_estate_minimal_clean.json --frames 0,25%,50%,75%,95%   # PNGs, no encode
$BIN render   specs/001_real_estate_minimal_clean.json      # → out/<name>.mp4 + out/thumbs/<name>.png (--out dir or x.mp4)
$BIN render-batch specs --out out [--jobs N] [--only luxury] [--skip-existing]
                                   # N concurrent videos (default cores/2) → out/render_log.csv
$BIN gen-specs --content content/niches.json --out specs     # 10 niches × 10 styles = 100 specs
$BIN probe out                     # ffprobe every mp4 → out/qa_probe.csv
$BIN contact-sheet out/0*.mp4 --out out/contact/sheet.png --frames 5 --cell 150
$BIN gallery --out out             # → gallery/index.html (filter by niche and style)
$BIN styles                        # list presets with their `suits`
$BIN bench <spec> --frames 120     # single-thread ms/frame. VE_SKIP=bg,scene,overlay,post isolates stages
```

The binary finds its root (the folder with `styles/` and `Cargo.toml`) from the current directory, then from its own location, or from `--root`.

## Workflow

1. **Copy**: write hook, beats and CTA first (see Copywriting below and `references/copywriting.md`).
2. **Style**: pick one for the niche and mood (table below; full detail in `references/styles.md`).
3. **Spec**: semantic layers only, unless you need exact placement. Scene durations: hook 2.4 s, beats
   `1.4 + words/3.3` s (2.4–4.2), CTA 2.8 s. The total must be 12–20 s.
4. `validate`: fix every error and read every warning (overflow, contrast, long CTA, missing glyph).
5. `preview --frames 0,25%,50%,75%,95%` and **look at the PNGs**. Frame 0 must show the hook.
6. `render` (or `render-batch`), then `probe` and `contact-sheet`, then look again.

## Annotated example

```jsonc
{
  "canvas": { "w": 1080, "h": 1920, "fps": 30 },   // landscape: 1920x1080. Dimensions must be even
  "style": "minimal_clean",                         // or {"preset":"luxury","overrides":{"palette":{"accent":"#C9A44C"}}}
  "audio": { "seed": 7 },                           // vary the seed per video; bpm/volume/sfx optional
  "meta": { "title": "Lake views from every room" },// {title} in style decor (e.g. brutalist ticker)
  "scenes": [
    { "duration": 2.6, "layers": [                  // HOOK: visible at frame 0 (engine pre-roll)
      { "type": "icon", "name": "house", "size": 150 },          // decorative: enters with the next block
      { "type": "headline", "kicker": "JUST LISTED", "text": "Lake views from every room", "size": "xl" }
    ]},
    { "duration": 3.0, "layers": [
      { "type": "stat_counter", "value": 4, "suffix": " BD", "label": "bedrooms, 3 full baths" }
    ]},
    { "duration": 3.2, "transition": "slide:left", "layers": [   // per-scene override of the style transition
      { "type": "bullet_list", "title": "Inside", "items": ["Chef's kitchen", "Heated oak floors", "Walk-in pantry"] }
    ]},
    { "duration": 3.0, "layers": [
      { "type": "headline", "text": "Private dock. Zero neighbors.", "sub": "2.1 acres on Cedar Lake" },
      { "type": "particles", "kind": "sparkle", "count": 30, "area": [0, 0.6, 1, 1] }  // primitive: explicit area
    ]},
    { "duration": 2.8, "layers": [
      { "type": "stat_counter", "value": 849, "prefix": "$", "suffix": "K", "label": "asking price" }
    ]},
    { "duration": 3.0, "layers": [                  // CTA: 2-4 words, verb first
      { "type": "cta", "text": "Book a private tour", "sub": "Link in bio" }
    ]}
  ]
}
```

JSON has no comments: strip them. Full field reference: **`references/spec-reference.md`**.

## Spec essentials

- **Units**:
  - `x`/`y` are canvas fractions measured to the centre.
  - Sizes are *units* (1u = min(w,h)/1080 px). Shape `w`/`h`/`r` also take `"25%"`.
  - Times are seconds from scene start.
- **Semantic blocks** (auto-layout, styled by the preset): `headline paragraph bullet_list stat_counter quote cta
  bar_chart line_chart pie_chart progress_bar icon badge spacer`. Giving one `x`/`y` opts it out of the layout.
  Line charts draw on (several series are labelled at their ends); pie/donut slices sweep in with a legend.
- **Primitives** (explicit): `solid gradient shape text image particles pattern timecode`.
- **Composition** (explicit, `references/composition.md`): `group` (nesting, pivot, own clock, mask, blend),
  `path` (SVG `d`/points, draw-on, dash, arrow, morph), `repeat` (row/grid/circle copies, delay, vary), scene `camera`.
- **Script** (`references/scripting.md`): a `script` layer runs Rhai code every frame with `t` and draws through
  canvas-style calls (`circle line polygon text push/translate/rotate ...`). `fn setup()` precomputes state once.
  Frames render in parallel, so a frame may depend only on `t`, `P` and `S`.
- **Media** (`references/media.md`): `video` layer (`path fit trim speed loop volume radius`), top-level
  `tracks` (voice/music/sfx audio files; music ducks under voice) and `captions` (cues or SRT, word highlight).
- **Common fields**: `start end x y opacity scale rotation enter exit keyframes ambient card blend motion_path
  blur shadow glow`. `blur` is keyframable (focus pulls); `shadow`/`glow` take `true` or an object (`references/composition.md`).
- **Keyframes**: `{"dy": [{"t":0,"value":80},{"t":0.6,"value":0,"easing":"back_out"}]}`.
  - The easing shapes the segment *arriving* at that key.
  - `x`, `y` and `progress` override; `dx`, `dy` and `rotation` add; `scale` and `opacity` multiply.
- **Easings**: `linear ease_in ease_out ease_in_out ease_out_quad ease_in_out_sine ease_out_expo
  ease_in_out_expo back_out spring bounce elastic hold`.
- **Enter**: `none cut fade fade_up fade_down rise slide_left slide_right slide_up pop zoom_in drop slam spin typewriter draw write` (`write`: soft-edged handwriting reveal of a text layer over `duration`).
- **Exit**: `none cut fade fade_down slide_left zoom_out pop_out`.
- **Transitions** (how a scene enters): `cut crossfade slide wipe zoom glitch flash`. Use `"slide:up"` shorthand,
  or `{type, duration, easing, dir, color}`.
- **Colours**: hex, palette key (`text muted accent accent2 accent3 bg bg2 surface on_accent`), with an optional `@0.4` alpha.

## Styles → niches

| Style | Signature | Suits |
|---|---|---|
| `minimal_clean` | off-white, one coral accent, light type, crossfades | real estate, finance, tech, e-com, science |
| `kinetic_typography` | giant caps filling each line, colour-flip backgrounds, word slams | motivation, fitness, music, tech |
| `neon_synthwave` | sunset sun, neon grid, chrome-pink glow, zooms | music, tech, fitness, travel |
| `corporate_professional` | dot grid, navy Calibri, white data cards, push slides | finance, tech, real estate, e-com, science |
| `retro_vhs` | OCR-A typed caps, PLAY/timecode HUD, scanlines, glitch | music, travel, motivation, cooking |
| `brutalist` | flat primaries, Impact on black slabs, hard cuts, ticker | e-com, music, fitness, tech |
| `glassmorphism` | pastel blobs behind real-blur frosted cards | tech, e-com, finance, travel, science |
| `hand_drawn` | notebook paper, marker type, boiling strokes, highlighter | cooking, science, motivation, fitness, travel |
| `luxury` | black and gold, Bodoni gradient, hairlines, dip-to-black | real estate, e-com, travel, music |
| `playful_bouncy` | cream polka dots, Cooper Black, springs, confetti | cooking, e-com, fitness, motivation, science |

## Copywriting (short version; full guide in `references/copywriting.md`)

- Hook ≤ 7 words: a number, question, contrarian claim or concrete promise. Kicker of 1–3 words.
- 3–5 beats, one idea each. Bullets: 2–4 items of ≤ 5 words. Stat labels ≤ 6 words. Quotes ≤ 14 words.
- CTA of 2–4 words, verb first, plus a `sub` ("Link in bio"). Use real, specific numbers. No emoji (they render as '?').

## QA checklist

Run `probe` (machine checks) **and** look at frames (human checks). Record findings in `video-engine/QA.md`.

- [ ] `probe`: 12–20 s, 1080x1920 or 1920x1080, h264 + yuv420p, AAC audio present, A/V length within 0.15 s.
- [ ] `validate`: zero overflow, contrast, missing-glyph or long-CTA warnings (or each one consciously accepted).
- [ ] Frame 0 shows the hook (thumbnail and autoplay). The full hook is readable by 2 s.
- [ ] No text clipped by the canvas edge, a card edge or another block (check the 95% frame for the CTA width).
- [ ] Each beat has a readable plateau. If the frame at mid-scene is still fading, the style timing is too slow.
- [ ] Accent text is readable on **cards** as well as the background (the contrast check only sees backgrounds).
- [ ] Numbers are final when they matter (counters settle; currency reads "$1,890", not "1890$").
- [ ] Landscape: two-column layout reads left→right, and decorations don't cover content.
- [ ] File size is sane: about 1–15 MB per 15 s. A 100+ MB file means per-frame noise is fighting x264.
- [ ] Audio audible and not clipping (`ffmpeg -i x.mp4 -af volumedetect -f null -`: mean ≈ −16 dB, max < −1 dB).

Frame extraction:

```bash
$BIN preview spec.json --frames 0,25%,50%,75%,95% --out /tmp/f      # from the spec, exact engine frames
ffmpeg -ss 7.5 -i out/x.mp4 -frames:v 1 /tmp/x_7s5.png             # from the encoded file
$BIN contact-sheet out/0*.mp4 --out sheet.png --frames 5 --cell 150 # 5 frames per video, one row each
ffprobe -v error -show_entries format=duration:stream=codec_name,width,height,pix_fmt -of json out/x.mp4
```

The contact sheet samples fixed percentages, so a cell can land in the first half-second of a scene
(charts not yet grown, cards still sliding in). Re-check suspicious cells with `preview` at mid-scene
before calling it a bug.

## Pitfalls actually hit (read before changing the engine or a style)

1. **Never pass `-t` to ffmpeg when piping frames.** It closes stdin at the duration, so the writer gets a broken
   pipe and the render "fails" with exit 0 and empty stderr. The frame count defines the length.
2. **Per-frame grain or noise explodes file size.** VHS grain re-rolled every frame produced **185 MB** per 16 s
   (90 Mbps) and made x264 the bottleneck (5 fps). Each grain refresh costs about one noise I-frame (≈300 KB),
   whatever its amplitude or order. Use cell grain at a low refresh rate (`{"type":"grain","size":2,"fps":1}`,
   ≈12 MB/video). Encodes are capped at `-maxrate 12M` as a guard.
3. **Exits plus transitions make empty frames.** A style exit (pop_out) followed by a wipe left the outgoing
   scene blank. Exits now run only before hard cuts, so don't re-enable them elsewhere.
4. **Hook must exist at frame 0.** Scene-0 entrances are pre-rolled before t=0. Decorative blocks (icon, badge,
   spacer) must not delay the headline. Big entrance travel (slides, zooms) can still clip text at frame 0, which is
   why slides are 140u and zoom_in starts at 1.25×.
5. **Units vs canvas fractions in backgrounds.** A 1400u-tall floor rect covered synthwave's sun only in
   landscape (units scale with the short side). For anything tied to the canvas edge use percentages (`"h": "26%"`)
   or the style's `landscape` override block.
6. **Fit the whole component, not just its label.** Kinetic CTAs overflowed the canvas because padding and arrow
   were sized from the unshrunk font. Size padding from the *final* text size.
7. **Slow styles hide content.** Luxury's 1.2 s dip-to-black plus 1.4 s fades left 3 s beats readable for about 0.5 s.
   Keep transition + entrance ≤ about 40% of the shortest scene.
8. **The contrast checker can't see cards.** The glass accent (#6C4DFF) on frosted lavender was 2.3:1 and looked
   "blurry" in thumbnails. Check accents on card colours by eye, and darken them (#4426C8).
9. **Counter easing.** Expo-out leaves a counter at 99.8% for half the scene ("$848K" for $849K). Use cubic ease-out.
10. **Keyframing a prop replaces the enter preset's track for that prop.** Keyframe `opacity` and you lose the
    fade-in unless your keys include it. Prefer `dx`/`dy`/`scale` keys, which compose.
11. **tiny-skia `Transform::is_translate()` is false for the identity.** Test the matrix fields yourself, or
    full-frame sprites at (0,0) silently take the slow bilinear path (that cost ~10 ms/frame).
12. **Don't stroke static geometry every frame.** Bake it once (grid verticals, static backgrounds, vignettes)
    and crop bakes to their alpha bounds. A full-frame transparent bake still costs a full-frame blend.
13. **Highlight slabs must follow their words.** With word-by-word entrances, start each line's box with that
    line's first word, or black boxes appear before the text.
14. **Windows has no `fc-list`.** Fonts resolve by *file name* from assets/fonts and the system font dirs. A missing
    face falls through the style's candidate list to DejaVu or Segoe, and the look changes, so check the render log.
15. **Transitions are clamped** to ≤ 0.5× each adjacent scene. A long style transition on a short scene
    silently gets shorter.
16. **Placed semantic blocks used to follow the style's column alignment.** In left-aligned styles an icon
    given `x`/`y` landed far left, and `rotation` swung it around the column centre. They're now centred on x/y.
    Composition pitfalls (motion-path orientation, loops caught at a restart, group vs layer blend) are listed
    at the end of `references/composition.md`.
17. **Rhai shared values fail under parallel rendering** ("Data race detected", frames silently missing the
    layer). The engine now gives each rendering thread its own copy of the script state. Script gotchas
    (integer division, functions can't see top-level variables) are in `references/scripting.md`.
18. **Video layers were 3× slower than they needed to be, and CPU sat at 20–50%.** The cause wasn't
    ffmpeg. One synchronous decoder under a lock, an RGBA copy plus a blit per frame, and ~0.4 s per
    ffprobe/ffmpeg launch run one after another, all added up. Now there's a prefetch thread per clip,
    YUV is converted straight into the canvas, and media is probed and decoded in parallel. Profile with
    `VE_PROFILE=1` (compile, render, encoder backpressure) and `VE_DEBUG_MEDIA=1` (decoder restarts)
    before guessing. Media pitfalls (SAPI timing, captions) are in `references/media.md`.
19. **Text `max_width` is a fraction of the canvas width, not units.** A generator passed 940, and
    no caption ever wrapped. English happened to fit, but the Georgian version ran off the frame.
    Validation now warns when it's above 1. For voice-over videos in another language, drive timing
    from the TTS timestamps (`references/media.md`, "Syncing a video to a voice-over").
20. **Handwriting is `write`, not `typewriter`.** `typewriter` reveals a fixed time per character
    with a hard edge, and retro_vhs depends on that exact look. `write` is a separate, opt-in enter: a
    feathered edge sweeping across the text over the enter's `duration`, shared between lines by
    character count. Superscripts now come from rich-text markup (`x^2`) inside one layer; the chalk
    generator predates it and still places each exponent as its own layer from the font's advances.
21. **Rich text is opt-in and per character.** Markup only parses with `markup` on, so old specs
    with `*` or `_` in their copy can't change. Attributes are stored per character of the
    *sanitised* text, so `sanitize` must stay one-to-one (it maps each char to one char) and
    `uppercase` with markup maps each char to one char too (ß stays one letter). Plain text keeps
    the old measuring code exactly: `fit_lines` measures a rich line word by word, but a plain one
    as one joined string, because kerning against spaces would move every kinetic heading.

## Performance

Measured on a 20-thread machine:
- **Single video:** 150–250 fps (5–8× realtime for a 15 s 1080x1920 video).
- **Batch:** 100 videos (1848 s of video) take about 196 s at 10 concurrent jobs, a throughput of 283 fps aggregate (9.4× realtime).
- **Per-frame cost (`bench`):** corporate ≈3 ms, minimal ≈3.6, hand_drawn ≈3.7, brutalist ≈4.4, luxury ≈5, kinetic ≈6, playful ≈6.6, vhs ≈12, glass ≈13.5, synthwave ≈20.

- **Footage:** `media_demo` (full-bleed 1080x1920 clip + PIP + voice, music and captions) renders at ≈90 fps (3× realtime).

If something is slow, profile it with `bench` plus `VE_SKIP` before guessing. Details are in `video-engine/DECISIONS.md`.

## Extending

- **New layer type:**
  1. Add it to `LAYER_TYPES` in `src/spec.rs` (fields, required, semantic?).
  2. Build it in `src/layers/mod.rs` (primitive) or `src/blocks.rs` (semantic block).
  3. Document it in `references/spec-reference.md`.
- **New icon:** add it to `ICON_NAMES` in `src/layers/shape.rs` and add its parts to `icon()`.
- **New easing or transition:** use `src/timeline.rs` or `src/transitions.rs`, and update their `*_NAMES` lists. The validator uses those lists.
- **New style:** copy the closest `styles/*.json`, then check it against the other 10 in a contact sheet (`references/styles.md`).
