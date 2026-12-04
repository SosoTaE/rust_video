# QA log

## How QA was run

1. **Probe**: `video-engine probe out` runs ffprobe on every mp4 and writes `out/qa_probe.csv`. It flags any of these:
   - duration outside 12–20.5 s
   - size other than 1080x1920 / 1920x1080
   - codec other than h264 or pixel format other than yuv420p
   - missing audio
   - audio/video length mismatch over 0.15 s
   - file under 50 KB
2. **Compile warnings**: the batch log (`out/render_log.csv`, `warnings` column) holds these:
   - text overflow and auto-shrink
   - contrast below 4.5:1 for text and 3:1 for muted text against each background
   - glyphs the font lacks (substituted)
   - font fallbacks
   - over-long CTAs
3. **Visual**: `contact-sheet` takes 5 frames per video at 0/25/50/75/95%. The sheets are `out/contact/sheet_00..09.png`, one per niche with 10 videos per sheet. Every row was inspected. Suspicious cells were re-rendered at full size with `preview <spec> --frames N`.

## Pass 1: 100 videos, first render

ffprobe: **100/100 OK**. Compile warnings: **0**. Throughput: 240 s wall for 1848 s of video (230 fps aggregate, 10 jobs).

| Video(s) | Issue | Fix | Scope |
|---|---|---|---|
| all 10 `retro_vhs` (005, 014, 023, 032, 041, 060, 069, 078, 087, 096) | **Files of 183–189 MB** for 16 s (≈90 Mbps), and the render crawled at 5.6 fps in the batch because x264 was the bottleneck. Per-pixel grain re-rolled every frame can't be compressed. | Grain is now drawn in `size`-unit cells and re-rolled `fps` times/s (VHS: 2u cells, 2 fps, applied before jitter). A global `-maxrate 12M -bufsize 24M` cap stops any style from ballooning. Result: 13.9 MB, 167 fps. | engine + style |
| 048, 057, 066, 075 (`kinetic_typography`) | **The CTA button was wider than the canvas**: "CHECK YOUR DEVICES FIRST →" was clipped on both sides. Only the label was shrunk, with a 0.4× floor, while padding and arrow were still sized from the original font size. | `build_cta` now fits padding + arrow + label together into the column (down to 0.3×) and emits a "CTA is long" warning below 75%. | engine |
| 040 (`neon_synthwave`, landscape) | **No sun.** The floor rect was 1400 **units** tall: on a 1080-tall canvas its top rose to 0.41 h and covered the sun. | Shape `w`/`h`/`r` accept canvas percentages (`"h": "26%"`), and the floor is now a band from the horizon to the bottom. Styles can carry a `landscape` override block, which synthwave uses for a smaller, lower sun and a safe area that clears it. | engine + style |
| 003, 021, 076 (charts with `unit: "$"`) | Values read **"1890$"**, with no thousands separators. | `fmt_val` puts currency symbols ($ € £ ¥ ₹) before the number and groups thousands: **"$1,890"**. | engine |
| 018, 027, 036, 045, 054, 063, 072, 081, 100 (`luxury`) | Mid-video frames were **nearly black**: "2%" and "Add electrolytes…" were barely visible. A 1.2 s flash-to-black plus a 1.4 s line fade and 0.55 s block stagger left a 3 s beat fully readable for well under a second. | Luxury timing: transition 0.7 s, enter 0.95 s, stagger 0.16, block stagger 0.3, start 0.1. Still slow and elegant, but every beat now has a readable plateau. | style |
| 007, 016, 089, 098 (`glassmorphism` stats) | At thumbnail size the stat number looked **blurred**. Full-size frames were crisp: the real problem was contrast. Accent #6C4DFF on a lavender frosted card is ≈2.3:1. The contrast checker didn't catch it because it tests against the style background, not the blurred card. | Glass accent darkened to #4426C8 (≈4.1:1 on the card, 8.9:1 for white on accent). Added to the skill's QA checklist: check accents against *card* colours by eye. | style |
| 003, 006, 012, 050, 052 | The contact sheet showed **empty chart cards**. | No engine bug. The 25/50% sample landed in the first ~0.5 s of the chart scene, before the bars grow. A full-size `preview` at mid-scene shows correct charts. Re-check: the chart scene must be ≥ 2.4 s so bars hold for ≥ 1 s. | (QA method) |
| 006, 015, 033, 079, 088 (`brutalist` quotes and bullets) | A card frame visible with only part of its words. | By design: brutalist words cut in at 0.13 s each with a hard `hold` easing. Every word is in by about 1.8 s, before the scene's midpoint. No change. | — |
| 002, 005, 014, 051, 075 (kinetic, vhs, brutalist hooks) | The frame-0 hook shows only its first words ("A LOFT WITH", "THE FREE SUF"). | Acceptable. The full hook lands by about 1.0–1.6 s, inside the 2 s hook window. The thumbnail is taken at 12% and shows the complete hook. | — |
| 077 (`corporate`) | The 50% frame showed bullet text cut by the canvas's left edge. | Transient: the frame was caught mid `slide_right` entrance (140u travel). It's fully on-canvas 0.4 s later. | — |

### Earlier milestones (fixed before the 100-video run)

| Video | Issue | Fix |
|---|---|---|
| m1 real-estate/minimal | Frame 0 was empty: the hook faded in from 0.3 s. | Scene-0 pre-roll: entrances start early enough that frame 0 already shows the hook. |
| m1 | Hook icon delayed the headline past 2 s. | Decorative blocks (icon, badge, spacer) enter alongside the next block instead of before it. |
| m1 | Counter frozen at "$848K" in frames 50–75%. | Count-up easing changed from expo-out to cubic-out. |
| m2 brutalist | Render "failed" with ffmpeg exit 0 and empty stderr. | Removed `-t`. ffmpeg stopped reading stdin at the duration and the writer hit a broken pipe. |
| m2 playful | 50% frame blank. | Style exits (pop_out) played *before* the wipe transition, emptying the outgoing scene. Exits now run only before hard cuts. |
| m2 brutalist | Black highlight slabs appeared before their words. | The slab start follows its line's first word. |
| m2 playful | Body labels looked blurry. | Removed drop shadows from body text (kept on headings). |
| m2 corporate | Hook clipped at frame 0. | Pre-roll lengthened. Horizontal slide travel halved to 140u. |
| m2 synthwave | Headline clipped by `zoom_in`, and the hook overlapped the sun. | zoom_in starts at 1.25× (was 1.5×). `margin_top`/`margin_bottom` safe area keeps content above the sun. |
| m2 all | Slow styles: synthwave 40+ ms/frame, glass 30+. | Baked grid verticals, pre-rasterised soft blobs, cropped bakes, integer blitter, and the `is_translate()`-identity fix. See DECISIONS.md. |

## Pass 2: re-render after the fixes (final)

ffprobe: **100/100 OK**. Compile/validate warnings: **0**. Batch: **195.9 s wall for 1848 s of video, which is 283 fps aggregate
(9.4× realtime)** with 10 concurrent jobs on 20 threads. Total output is 301 MB (it was ≈2.1 GB in pass 1, mostly VHS).

| Video(s) | Issue found in pass 2 | Fix |
|---|---|---|
| 39 videos (first pass-2 log) | The new "CTA too long" warning fired whenever the button shrank below 75%. That's normal for kinetic, whose base CTA size is 166u, so "Try it this week" counted as shrunk to 48%. The warning was noise. | The warning now fires only when button text drops below the style's **body size**, which is the real readability threshold. |
| 009, 036, 054, 072 (`luxury`) | Under the new threshold the outline CTAs ("FOLLOW FOR MORE EXPLAINERS") fell to 37–45u: uppercase Bodoni at 0.12 em tracking with wide padding. | Outline buttons use 0.06 em tracking and 0.6× padding. Three CTAs were still too long for a letter-spaced serif, so the copy was shortened in `content/niches.json`: "Start the dough", "Follow for more" (×2). |
| `retro_vhs` (all 10) | With 2 fps grain the batch files were still 19 MB on average (x264 run with 2 threads per job). | Grain refreshes at 1 fps, giving **12.7 MB average** (was 185 MB). |

Final average file size and per-video fps while 10 ran concurrently:

| Style | MB | fps (batch) |
|---|---|---|
| minimal_clean | 0.8 | 37.3 |
| kinetic_typography | 0.9 | 33.5 |
| neon_synthwave | 4.8 | 22.9 |
| corporate_professional | 1.3 | 31.7 |
| retro_vhs | 12.7 | 23.7 |
| brutalist | 1.0 | 35.1 |
| glassmorphism | 2.5 | 26.3 |
| hand_drawn | 2.8 | 33.3 |
| luxury | 1.6 | 28.5 |
| playful_bouncy | 1.7 | 30.9 |

A single video rendered alone runs at 150–250 fps (5–8× realtime). The 2× realtime target is met with a wide margin.

Visual re-check of the regenerated sheets (`out/contact/sheet_*.png`):
- kinetic CTAs inside the canvas (039, 048, 057, 066, 075)
- synthwave landscape sun visible (040)
- luxury beats readable mid-scene (018, 036, 054, 063)
- glass stats legible (007, 034, 098)
- chart currency labels correct (003, 021)

## Known weak spots (not fixed)

- **Kinetic CTAs are now small.** They fit, but at 30–50% of the style's display size the CTA is the least
  kinetic thing in the video. A two-line button would be better than shrinking.
- **Typewriter hooks (retro_vhs) are partial at frame 0** ("DICE AN ONIO…"). They're complete by about 1.5 s, but frame 0
  isn't a full sentence.
- **The contrast checker only knows backgrounds.** Text on cards (glass, solid, brutal) isn't checked
  automatically. Glass was fixed by hand.
- **Contact sheets sample fixed percentages**, so they can land at scene starts (charts not yet grown). This
  needs a human second look via `preview`. Sampling at scene midpoints would make the sheet a better QA tool.
- **Fonts are system-dependent.** On a machine without Office fonts, luxury, synthwave and glass fall back to DejaVu
  and lose much of their character (see assets/fonts/LICENSES.md).
