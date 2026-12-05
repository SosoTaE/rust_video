# Design decisions

This file records why the engine is built the way it is. Where a decision came from a bug we hit,
that bug is named. QA.md has the per-video detail.

## Dependencies

| Crate | Why |
|---|---|
| tiny-skia 0.11 | 2D rasteriser: paths, gradients, patterns, AA strokes. All drawing goes through it or our own blitter. |
| fontdue 0.9 | Glyph rasterisation and metrics (kerning, line metrics). Chosen over cosmic-text, see below. |
| image 0.25 (`png`, `jpeg` features only) | Load optional image layers and write thumbnails and contact sheets. With default features it pulls in about 20 codecs, so they are off. |
| serde / serde_json | Spec and style parsing. |
| rayon | Frames render in parallel within a video. |
| hound | Writes the synthesized WAV. |
| clap | CLI. |
| anyhow | Errors with context chains. Spec errors read like `scene 3 layer 2 (bullet_list): ...`. |
| rhai 1 (`sync`) | Added later for `script` layers: a sandboxed, pure-Rust scripting language. Justified in "Scripting" below. |

**No other crates.** Batch concurrency uses `std::thread` with an `AtomicUsize` work index. The writer
pipe uses `std::sync::mpsc::sync_channel`. Hashing and RNG are small integer hashes (`effects::hash01`).

### fontdue instead of cosmic-text
Every string we set is a short, single-script marketing line. cosmic-text's shaping, bidi and
font-fallback machinery would cost compile time and complexity and buy nothing here. fontdue
gives glyph bitmaps, advances and kerning pairs, which is everything our layout needs. We wrote
our own word wrap, line balancing (binary search on width so lines come out even, not one long
line plus an orphan), tracking, and auto-fit. **Trade-off:** no ligatures, no complex scripts, and no
per-glyph font fallback. `text::sanitize` replaces glyphs the font lacks with ASCII look-alikes
(curly quotes, dashes, ellipsis, bullets, →). Anything without a look-alike becomes '?', and the compiler warns
(`font has no glyph ...`).

### System fonts, located by filename
Windows has no `fc-list`. We index font *filenames* in the known font directories, and styles list
filename candidates (`segoeuil.ttf`, then `DejaVuSans-ExtraLight.ttf`, then ...). This is deterministic. A
family-name lookup would need to parse every font's `name` table on each run. Linux additionally
tries `fc-match`. See assets/fonts/LICENSES.md.

## Architecture: compile, then render read-only

`spec.json` is compiled once into a `Plan`, a tree of `Node`s per scene plus a background and an overlay.
Compilation does all the expensive and fallible work:

- **validation**: unknown fields get "did you mean" suggestions, and keyframes must be sorted
- **style merging** with overrides
- **text layout and rasterisation**: every word, line or char becomes a premultiplied sprite
- **auto-layout of semantic blocks**
- **static baking**: runs of static nodes are rendered once and cropped to their alpha bounds

After that, `render_frame(f)` is a pure function of the frame index and only reads the plan. That is what
makes per-frame rayon parallelism trivial, and it means a frame can be previewed in isolation
(`preview --frames 0,45,90`) with exactly what the encoder would see.

### Semantic layers first, primitives second
An LLM writes `{"type":"stat_counter","value":849000,"prefix":"$","label":"..."}`, not 40 keyframes.
Semantic blocks (headline, paragraph, bullet_list, stat_counter, quote, cta, bar_chart, progress_bar,
icon, badge, spacer) have no x/y. They are stacked by the layout engine inside the style's safe area,
and it auto-shrinks them (up to 6 tries, ×0.9) until the stack fits. Their look (card, bullets,
button, kicker, underline, enter animation, stagger) comes entirely from the style. That is why one
content script renders convincingly in 10 styles. Primitives (solid, gradient, shape, text, image,
particles, pattern, timecode) take explicit `x`/`y` and `keyframes` for when full control is needed.
Any layer can carry `keyframes`, `enter`, `exit` and `ambient` overrides.

### Units
- **Canvas percentages for edge-tied geometry.** Shape `w`/`h`/`r` also accept `"26%"`. A floor band defined in
  units (1400u tall) covered synthwave's sun in landscape, because units follow the short side.
- **`landscape` block in style presets.** Deep-merged over the preset when w > h, before spec overrides. Used where
  a composition genuinely differs between orientations (synthwave: smaller, lower sun; content safe area).
- `x`, `y`: fractions of the canvas, measured to the layer's centre (anchor). This is resolution-independent and survives the portrait/landscape switch.
- sizes, radii, offsets: **units**, where 1u = min(w, h)/1080 px. A 90u heading is 90 px on 1080x1920 and 90 px on 1920x1080.
- text `max_width`: a fraction of canvas width.
- keyframe `t`: seconds from the layer's start. Keyframes for `x`/`y` are in fractions, `dx`/`dy` in units.

### Keyframe semantics
A keyframe's `easing` shapes the segment that *arrives* at it (as in After Effects' incoming ease).
Props combine with base values like this: `x`, `y` and `progress` override; `dx`, `dy` and `rotation` add;
`scale` and `opacity` multiply. Then ambient motion (float, pulse, wobble, spin) is added.
This is why an enter preset (keyframes on opacity, dy and scale) composes with a user's `scale: 1.2`
without one clobbering the other.

### Easing
13 hand-written curves (`timeline.rs`): linear, ease_in, ease_out (cubic), ease_in_out, ease_out_quad,
ease_in_out_sine, ease_out_expo, ease_in_out_expo, back_out, spring (damped cosine, normalised so f(1)=1),
bounce, elastic, hold. `spring` is normalised because a raw damped spring ends at 0.998, which leaves
layers one pixel off and makes static-baked neighbours jitter.

## Rendering performance

A 15 s 1080x1920 video is 450 frames × 8.3 MB. The budget (2× realtime) is 60 fps for the whole pipeline.

- **Static baking + crop.** Leading static background layers are baked into one opaque pixmap that is
  `memcpy`'d per frame. Later static runs are baked and cropped to their visible bounds. A full-frame
  transparent bake costs a full-frame blend every frame, and cropping cut vignette-type layers by about 10×.
- **Own integer blitter.** tiny-skia's `draw_pixmap` does bilinear, per-pixel float work even for an
  integer translate. `render::blit` does source-over on packed u32 (two channels per multiply). We
  use it whenever the transform is a pure translate and the sprite is big, near-integer, or `soft`
  (blurred halos, shadows and blobs, where half-pixel snapping is invisible).
- **The tiny-skia `is_translate()` trap.** `Transform::is_translate()` returns **false for the
  identity**, so sprites at (0,0), such as the full-frame vignette, silently took the slow path. We test the
  matrix components directly.
- **Synthwave grid.** The converging verticals never move, so they are baked once. The scrolling
  horizontals are axis-aligned `fill_rect`s. Stroking 60 AA lines per frame was about 9 ms.
- **Glass blur.** Frosted cards blur a ×6-downsampled copy of the frame behind them.
- **Pipeline.** Frames are rendered in chunks of about 2× the thread count with rayon. A writer thread feeds
  ffmpeg stdin through a bounded channel and returns buffers for reuse, so allocation stays flat.

Profiling knobs: `bench <spec> --frames N` gives single-thread ms/frame, and `VE_SKIP=bg,scene,overlay,post`
skips stages to attribute cost.

## Encoding

`ffmpeg -f rawvideo -pix_fmt rgba -s WxH -r FPS -i - -i audio.wav -map 0:v -map 1:a -c:v libx264
-preset veryfast -crf 20 -pix_fmt yuv420p -c:a aac -b:a 160k -movflags +faststart out.mp4`

- **No `-t`.** With `-t`, ffmpeg stops reading stdin as soon as it reaches the duration, and any frames
  still in the pipe hit a broken pipe. Early on the brutalist render "failed" with exit 0 and empty
  stderr. We send exactly `frames` frames and the WAV is exactly the same length, so `-t` is never needed.
- `veryfast` / CRF 20 is a size/quality balance for flat motion graphics (about 1–5 MB per 15 s video).
  `--preset`/`--crf` override it.
- **`-maxrate 12M -bufsize 24M`** is a bitrate ceiling on top of CRF. Without it, the first 100-video run produced
  VHS files of **185 MB** (90 Mbps) because per-pixel grain re-rolled every frame can't be compressed,
  and x264 became the bottleneck (5 fps per video). 12 Mbps is above what platforms re-encode to.
- **Grain is low-rate by design** (`grain.size` in units, `grain.fps` refreshes/s). Each refresh costs about one
  full-frame noise I-frame (≈300 KB) whatever its amplitude, cell size or position in the effect chain. We measured
  all three: only the refresh count matters. VHS uses 2u cells refreshed once a second, which reads as tape noise and
  comes to ≈12 MB per video.
- In batch mode each ffmpeg gets `-threads cores/jobs`, so 10 concurrent x264s don't oversubscribe.

## Motion rules that came from QA

- **Hook pre-roll.** Scene 0 entrances start at `motion.start - max(0.25 + duration, 0.45)`, so
  **frame 0 already shows the hook**. Thumbnails and autoplay previews never show an empty frame.
- **Decorative blocks don't delay content.** icon, badge and spacer enter alongside the following block
  (+0.08 s). Before this, a hook icon pushed the headline past the 2 s hook deadline in slow styles.
- **Exits play only before hard cuts.** A style's exit (pop_out, zoom_out...) plus a wipe or crossfade
  transition meant the outgoing scene was already empty when the transition started. Playful's 50%
  frame was blank. The transition is the exit now. Exits run only when the next scene enters with `cut`.
- **Transition length is clamped** to ≤ 0.5× each adjacent scene. The 1.2 s luxury flash on a 2.4 s
  scene would otherwise eat the whole beat.
- **Count-up easing is cubic ease-out, not expo.** With expo the counter sat at $848K for half a
  second, which looks like a wrong number in a still frame.
- **Highlight slabs follow their words.** In brutalist (word-by-word cut-in) the black box behind
  each line now starts with that line's first word. Before, the slabs appeared before the words.
- **Smaller entrance travel.** The horizontal slide is 140u (was 280u) and zoom_in starts at 1.25× (was 1.5×).
  The larger values clipped the hook off-canvas at frame 0 and clipped big synthwave headlines.

## Component sizing

- **Fit the whole component.** The CTA button fits padding + arrow + label into the column together. Padding and
  arrow scale with the final type size, down to 0.3× the style's size. Shrinking the label alone overflowed the
  canvas in kinetic (whose base CTA size is 166u). The "too long" warning fires only when the button text drops
  below the style's body size, because shrinking a display-sized button is normal.
- **Numbers read like numbers.** Chart labels group thousands and put currency symbols first ("$1,890"). Counters
  do the same (`thousands` defaults on for ≥ 10 000).

## Styles

Each style is a JSON preset (`styles/*.json`) that sets palette, fonts, typography, layout safe area,
motion, transition (with an optional per-cut `cycle`), card, decor kinds, background layers (or a
`bg_cycle` of per-scene colours), per-scene decor, overlay, post effects and music. Specs can
override any field: `{"preset": "luxury", "overrides": {"palette": {"accent": "#C0A060"}}}`.

They were tuned against a contact sheet of thumbnails so that each style is identifiable at 150 px:

- **minimal**: warm off-white, one orange accent, thin type
- **kinetic**: full-bleed colour flips, giant uppercase lines filling the width
- **synthwave**: sun, grid, chrome type
- **corporate**: white cards on a dot grid
- **vhs**: dark, monospace, OSD chrome, tracking band
- **brutalist**: loud flat colour, black slabs, giant faint scene number, ticker band
- **glass**: pastel blobs and frosted cards
- **hand-drawn**: paper, ruled lines, boiling strokes
- **luxury**: black, gold gradient serif, inset frame
- **playful**: cream with polka dots, Cooper Black, hard shadows, confetti

Synthwave's content sits in a top safe area (`margin_bottom 0.47`) so it never overlaps the sun.

## Audio

A procedural synth (`audio.rs`) with no samples:

- drums: kick (pitch-swept sine), snare (noise + tone), hats (filtered noise)
- bass: sine, saw, square or triangle, through a one-pole lowpass
- pads: saw, sine, organ or choir, as detuned stacks
- leads: Karplus-Strong pluck, FM bell, saw arp, square
- groove and colour: swing, tape wow/flutter, hiss, master lowpass
- SFX on scene cuts (whoosh, thump, riser), timed from the compiled scene boundaries

The mix is tanh soft-clipped, then normalised to 0.89 × level and given fades. Tempo, scale, chord progressions and
instrumentation come from the style's `music` block: luxury is 72 bpm with bells, brutalist 140 bpm phrygian with thumps,
VHS lo-fi dorian with swing and hiss. The audio seed is per video, so the 10 videos sharing a style don't share a loop.

## Content generation

`gen-specs` turns `content/niches.json` (10 niches × 10 scripts: hook, 3–5 typed beats, CTA) into
100 specs. Within niche n, video p uses style (p+n) mod 10, so each niche gets every style once and
the landscape slot (every 10th video) falls on a different style each time. Scene durations come
from reading speed: `1.4 s + words/3.3 + per-type extra`, clamped to 2.4–4.2 s. The total is then
scaled into 12.5–19.5 s.

## Composition (groups, masks, paths, camera, repeat)

Added to make explainers, diagrams and motion graphics possible without leaving JSON. The aim is
for the semantic layer and the composition layer to describe the same node tree.

- **Groups keep canvas coordinates.** Children are written where they appear on the canvas. The
  group is a pivot point (default canvas centre) that can be moved, rotated and scaled. Internally
  it is an outer node at `x/y` plus an inner node offset by `-pivot`, so no renderer change was
  needed for nesting. The alternative, child coordinates relative to the group, would make
  LLM-written specs do coordinate maths, and that is where they make mistakes.
- **Clocks are a node field (`TimeMap`).** A group's `start`, `speed` and `loop` remap time for its
  children only. Everything time-based (keyframes, enter, counters, particles, motion paths) then
  works inside a delayed or looping group with no special cases. `repeat`'s `delay` reuses the same
  field.
- **Offscreen only when needed.** A group renders into a pooled full-canvas buffer only if it has
  a mask or a non-normal blend (`NodeKind::Comp`). Plain groups draw straight into the frame, so
  existing videos pay nothing. Their frames were compared pixel for pixel before and after (90
  frames, 15 specs, all identical).
- **All path segments are cubic Beziers.** The SVG parser converts lines, quadratics and arcs to
  cubics. Morphing is then a point-wise lerp. Paths with different segment counts are equalised by
  splitting the longest segment at t = 0.5 until both match. Only the number of subpaths must agree.
- **Motion paths are relative.** The curve is given in canvas fractions, stored minus the layer's
  own x/y and added to its position at render time. Semantic blocks, whose node origin carries
  layout offsets, follow the path exactly. Absolute positioning broke them. Movement is at constant
  speed (arc-length sampled) and shaped by the easing.
- **The camera is two groups:** an outer one at the frame centre with zoom and the inverse
  rotation, and an inner one offset by `-look_at`. Camera keyframes are rewritten into those nodes'
  tracks (x/y negated). The camera moves only the scene's own layers. Backgrounds, overlays and
  scene decor stay fixed, so a pan never reveals an empty canvas edge.
- **Repeat expands in JSON.** It clones the layer object per copy, sets x/y/rotation/scale/opacity,
  applies `vary` and `{i}` templating, and builds each copy normally. Every layer type, nested
  groups and repeats included, works as a repeat template without extra code.
- **Placed semantic blocks centre on x/y.** Building them with the style's column alignment
  (left in several styles) shifted them sideways and made rotation orbit the column centre.
  The fix changed no existing video, since none of the 100 specs place semantic blocks.
- **Not added yet:** true 3D. (Video and audio input came later; see "Media input" below.)

## Scripting (`script` layers, Rhai)

**Dependency: `rhai` (sync feature)**, beyond the originally allowed crate list. The justification:
- Some videos need logic, not description: simulations, recursion, noise and data-driven geometry.
  JSON can't express them, and recompiling Rust per video would be slow and fragile.
- Rhai is pure Rust (no C toolchain or runtime), sandboxed by design (no file, network or process
  access), embeddable in a few lines, and it has operation and call-depth limits, so a runaway loop
  fails one frame instead of hanging a batch.
- Alternatives considered:
  - Lua (mlua) needs a C build and has a weaker sandbox story on Windows.
  - JavaScript engines (boa, quickjs) are much larger or need C.
  - WASM needs a toolchain for authors.
- Rhai's syntax is close to Rust/JS, so LLMs write it well.

Design:
- **Immediate-mode drawing API.** Calls record commands into a thread-local buffer, then the
  renderer draws them through the node's transform and opacity. Scripts therefore compose with
  groups, masks, blend, camera and keyframes like any other layer.
- **Frames stay pure functions of time.** The top-level code runs per frame with `t`. `setup()`
  runs once at compile time and its result is the constant `S`. This keeps parallel, out-of-order
  rendering valid. Anything stateful is simulated in `setup()` and looked up per frame.
- **Per-layer pool of scopes rather than Rhai shared values.** `Dynamic::into_shared` uses a
  try-lock: under 20 rendering threads it failed with "Data race detected" and the layer vanished
  from those frames. Each thread now takes a scope from the layer's pool, with its own copy of `S`,
  then rewinds and returns it. There is no locking while scripts run.
- **Validation dry-runs the script** every 0.5 s of the scene, so most errors surface in
  `validate` with line and position. Native functions accept ints or floats (a mixed-type call
  otherwise fails with "Function not found"), and math functions get integer overloads.
- **Text in scripts** goes through the same sprite rasteriser as JSON text and is cached per
  (font, string, size, colour).

## Media input (video layers, audio tracks, captions)

**ffmpeg as a decoder** is a deliberate step beyond the original encode-only rule. Footage, voice-over
and music are what most short-form videos are made of, and decoding H.264/AAC/MP3 ourselves would mean
codec crates (several with C code) for a worse result. ffmpeg is already a hard requirement, so
decoding through it adds no dependency. All compositing still happens in the engine, so a clip
is just another layer: masks, blend modes, groups, keyframes and the camera all apply to it.

- **Streaming, not extraction.** Each `video` layer owns a `VideoStream`. On first use a background thread
  starts `ffmpeg -ss <t> -i clip -vf fps,scale,crop -f rawvideo -pix_fmt yuv420p pipe:1` (resampled to
  one decoded frame per output frame, already sized to the layer's box) and reads ahead into a
  frame cache. Render threads wait only for the frame they need. A request behind the decoder or far
  ahead of it restarts ffmpeg with a fast, accurate seek, so previews and loops work without
  temporary files.
- **YUV over the pipe, converted in the render threads.** The pipe carries 1.5 bytes/px instead of 4.
  For an untransformed clip, the requesting thread converts YUV straight into the canvas: one pass,
  in parallel, with no 8 MB intermediate. Transformed or rounded clips convert once into a shared RGBA
  frame and are drawn as a pattern. ffmpeg outputs full-range BT.601 whatever the source's matrix, so
  one fixed-point conversion is correct for every input.
- **Why it was slow first (1.3× realtime, CPU at 20–50%), measured with `VE_PROFILE`:**
  - The first decoder read frames synchronously under the stream's lock.
  - Every frame made an RGBA copy and a second full-frame blit. Under 20 threads these memory-bound
    passes ran about 10× slower than on one thread.
  - Each ffprobe/ffmpeg launch costs about 0.4 s on Windows, and there was one per file, run one after another.

  Fixes: prefetch thread, direct YUV draw, probes run in parallel (with a cache) and audio tracks decoded
  in parallel. `media_demo` went from 13.3 s to 5.8 s for 17.4 s of video.
- **Tried and rejected:**
  - A larger pipe buffer via `CreatePipe` was slower.
  - Decoding at source size and upscaling in tiny-skia was much slower (bilinear pattern fill of 2 MP
    takes about 250 ms under load).
- The decoder ffmpeg runs at above-normal priority on Windows. The render threads keep every core busy,
  and a starved decoder stalls all of them; at normal priority its reads were twice as slow under load.
- **Audio files** are decoded to 44.1 kHz stereo f32 by ffmpeg (with `atempo` chains for clip speed)
  and mixed in the engine. Mixing roles:
  - Voice drives a ducking envelope (attack 60 ms, hold 250 ms, release 450 ms).
  - Music, including the synth, is multiplied by it.
  - A soft limiter protects the master.

  The synth defaults to off when a music track is present, so two scores never clash.
- **Captions are ordinary nodes** built at compile time: a word sprite, plus a highlighted twin
  shown during that word's time. The plain word hides while the twin is visible, because the pop made
  both visible at different scales.

## Layer filters (blur, shadow, glow)

- Filters reuse the offscreen comp that masks and blend modes already used. A layer with
  `blur`/`shadow`/`glow` is wrapped in a comp node, and the comp node carries the animatable `blur`
  (its keyframe tracks are moved from the layer to the wrapper at build time). Groups carry it directly.
- **Cost control:**
  - The work is limited to the alpha bounding box of the offscreen layer, padded by 1.6× the radius.
  - The box is box-downsampled by up to 4× (radius/3) before the three-pass box blur, then upscaled
    with integer bilinear while compositing.
  - tiny-skia's bilinear pattern draw was not an option. It cost about 250 ms per 2 MP frame under
    load when tried for video upscaling.
  - With normal blending, the shadow, glow and content composite straight onto the canvas, with no
    second full-size buffer.

  The six-filter test scene went from 52 to 37 ms per frame single-threaded; the showcase renders at
  about 160 fps.
- Blur radii are in units and don't follow the layer's scale (screen-space blur). That's what a
  camera focus pull looks like, and it keeps shadows consistent across scaled copies.

## Line and pie charts

- **Built from existing pieces.** Lines and areas are path nodes (the `path` layer's renderer) drawn
  on by `progress`. Pie and donut slices are thick arcs (`svgpath::arc`, cubic segments of ≤ 90°)
  stroked with **butt caps** and drawn on, so a slice sweeps open exactly like a clock hand. A pie
  is the same thing with the stroke as wide as the radius. Round caps (the path default) made
  neighbouring slices bulge into each other.
- Slice sweeps are back-to-back in proportion to each slice's share (1.4 s total), so the whole pie
  reads as one continuous sweep.
- **Several lines are labelled directly** at their end points, to the right of the plot, pushed
  apart vertically when values end close together. Labels above each point collided with other
  lines (seen in the landscape hand-drawn check). One series keeps its value above the end dot.
- X labels thin themselves to every k-th so they never touch. The last label always shows,
  replacing a neighbour that would crowd it.


## Using the engine from other projects

The skill is meant to be installed globally (a junction or symlink from `~/.claude/skills/video-engine`
to this repo's `.claude/skills/video-engine`, so there is one copy, and it updates with `git pull`). The
engine's location goes in the `VIDEO_ENGINE` environment variable.
- **Root discovery** already fell back to the executable's location, so the binary can be run by its
  full path from any directory.
- **Default output** used to be `<root>/out` for every spec, which sent other projects' videos into
  this repo. A spec outside the engine folder now renders to `out/` next to itself. Specs inside the
  engine folder keep `<root>/out`, so in-repo commands and docs are unchanged.
- **`render --out`** now accepts a file name ending in `.mp4` as well as a folder. Treating `x.mp4` as
  a folder name had produced `x.mp4/x.mp4`.

## Rich text (inline markup)

Text layers and semantic blocks can mix colours and super/subscripts inside one block:
`*emphasis*`, `x^2`, `x^{n−1}`, `H_2O`, `{colour|span}`, with backslash escapes.
- **Opt-in:** `markup: true` per text layer, or `type.markup` in a style for every block. Copy
  such as `5*3` or `snake_case` in the 100 existing specs must not change meaning, and the
  regression frames are identical.
- **Per-character attributes, not runs:** the parser yields plain text plus one `Attr` (colour,
  script) per character. Layout, wrapping and balancing work on the plain text as before, each
  word remembers its start index, and measuring and rasterising read the attributes. Word, line and
  character animation, highlight slabs, glow and shadow need no changes, because they still get one
  sprite per word or line.
- **Scripts:** 62% size, raised 0.38 or lowered 0.16 of the line size; no kerning across a script
  change. Emphasis defaults to the accent; on a CTA filled with that colour it keeps the label
  colour instead of vanishing.
- **Why not separate layers:** the chalk template had to place every exponent as its own layer,
  measured with PIL. With markup a line of maths is one layer that wraps, centres and animates
  like any other text.

## Chalkboard template

`demos/src/make_chalk_video.py` writes a lesson on a classroom chalkboard, in the same given →
result → rule → next rhythm as the learning card, with every line written by hand while the voice
says it. A content file (`demos/chalk/*.json`) lists board lines and chalk marks; the board, font,
colours, grain, progress marks and sounds are fixed.
- **Chalk look without a chalk renderer:** a handwriting font (Caveat, OFL, bundled as a static
  Bold instance) in off-white and pastel chalk colours, drawn inside one group whose luma mask
  is a grain texture (`make_chalk_assets.py`): dark specks and horizontal drag streaks punch holes
  in everything written. The board is a generated PNG (slate, old eraser smudges, wooden frame and
  chalk tray), so it costs one blit per frame.
- **`write` enter (engine):** a feathered left-to-right reveal of a text layer's lines over the
  enter's duration. It is a new enter rather than a change to `typewriter`, whose hard clip
  retro_vhs depends on; the regression frames are unchanged. Sprites now carry a `Reveal` mode
  (none / hard / soft) instead of a bool.
- **Maths:** `^3` and `^{n−1}` become separate, smaller, raised text layers placed by the font's
  advances (measured with PIL; the engine's right edges match to the pixel). The baseline is at
  centre + 0.325 × size for Caveat, measured from a render. Caveat has no →, so arrows are drawn.
- **Marks:** circles, underlines, strike-outs, boxes and curved arrows are `path` layers with a
  slight wobble, drawn on when their word is spoken. Erasing fades a piece out under a faint smudge.
- **Sound:** a quiet looped chalk scratch while a line is written, taps for marks, an eraser swipe,
  and the card template's accent and click. No music.
- **Content:** knowledge.tae.software was down (502) while this was built, so the first board
  (`power_rule.json`) was written from the book behind the lesson (Thompson, *Calculus Made Easy*,
  ch. IV, public domain). Checked against the site afterwards: it is the lesson's check `c1`
  (differentiate y = x³ from scratch: expand, neglect the small terms, dy = 3x² dx) and card 2's
  rule ("the exponent comes down in front… falls by one"), so nothing had to change.

## Learning-card template

`demos/src/make_card_video.py` turns one content file (`demos/cards/*.json`) into a 9:16 short with
a fixed rhythm: given and question, then result, then rule, then next. Everything that defines the
look is fixed in the generator, so a new video changes only texts, code, the subject (which sets the
accent colour) and the voice clips.
- **Safe zones:** the progress bar sits 13.5% from the top, the card leaves 18% free on the right for
  the TikTok/Shorts action column, and the button's lower edge is 19% above the bottom (captions and
  user names cover the lowest ~18%).
- **Timing:** everything follows the narration. Clips are laid end to end with small gaps (no long
  pauses), each step starts just before its first clip, and each highlight and explanation sentence
  starts on its word.
- **One scene:** the card, progress bar and button persist, so the video is a single scene with
  timed layers, not scenes joined by transitions.
- **Engine additions it needed:**
  - `font("file.ttf")` and `text_width()` in scripts: a monospace code font, and highlights that
    sit exactly under a token.
  - `anchor` on text layers: sentences hang from computed tops instead of being centred.
  - FiraGO, which the source app uses, bundled under the OFL.
- **Audio:** no music (clean voice plus three quiet template sound effects). Voice clips are
  loudness-normalised to -16 LUFS first, because raw TTS levels vary by 3-5 dB.
