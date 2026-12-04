# The 10 style presets

Files are in `video-engine/styles/<name>.json`. `video-engine styles` prints them with their `suits` lists.
Every style was tuned so it is identifiable in a 150 px thumbnail. Pick by the niche's mood, not
by habit, and keep content constant while the style varies.

| Style | Look at a glance | Motion / transition | Music | Best niches | Avoid for |
|---|---|---|---|---|---|
| `minimal_clean` | Warm off-white, one coral accent, Segoe UI Light, lots of air, `01 / 06` counter | Slow fade-ups (expo out), 0.45 s crossfades | 92 bpm, sine pad and bell | real estate, finance, tech news, e-commerce, science | Hype and energy |
| `kinetic_typography` | Huge black caps scaled to fill each line, background flips black/blue/black/red | Words slam in on the beat, zoom/slide/flash cuts at 0.3 s | 124 bpm, punchy | motivation, fitness, music promo, tech news | Dense data, long bullets |
| `neon_synthwave` | Purple sky, striped sunset sun, scrolling neon grid, chrome-pink glowing condensed caps | Zoom-ins, zoom transitions | 100 bpm arps, riser | music promo, tech news, fitness, travel | Serious finance |
| `corporate_professional` | Grey-blue dot grid, navy Calibri, white shadowed cards, check bullets, blue pill CTA | Slide-right entrances, push-slide transitions | Clean, mid tempo | finance, tech news, real estate, e-commerce, science | Lifestyle, emotion |
| `retro_vhs` | Dark tape, OCR-A typed caps, PLAY / SP / timecode HUD, scanlines, chroma offset, tracking band | Typewriter, glitch cuts | Lo-fi dorian, swing, tape hiss | music promo, travel, motivation, cooking | Precise numbers (typewriter delays them) |
| `brutalist` | Yellow/orange/green flat colour, Impact on black slabs, giant faint scene number, ticker | Word-by-word hard cuts, wipes | 140 bpm phrygian, thumps | e-commerce, music promo, fitness, tech news | Calm or luxury brands |
| `glassmorphism` | Pastel gradient with drifting blobs behind real-blur frosted cards, Century Gothic | Soft rises, slide-up transitions | Lydian, airy | tech news, e-commerce, finance, travel, science | Gritty or retro |
| `hand_drawn` | Notebook paper, red margin, marker handwriting, boiling strokes, highlighter, scribbles | Page-wipe transitions, draw-ons | Plucked guitar | cooking, science, motivation, fitness, travel | Premium/luxury |
| `luxury` | Black and gold, Bodoni gold-gradient type, Copperplate kickers between hairlines, inset frame, gold dust | Slow sine fades, dip-to-black | 72 bpm strings and bells | real estate, e-commerce, travel, music promo | Fast hype, cheap deals |
| `playful_bouncy` | Cream polka dots, Cooper Black with a yellow drop shadow, springy shapes, confetti CTA | Spring pops, wipe-up with accent bar | 122 bpm bouncy | cooking, e-commerce, fitness, motivation, science | Serious finance and news |

## Choosing by niche

| Niche | First choice | Also good |
|---|---|---|
| Real estate | luxury (premium), minimal_clean (modern) | corporate_professional |
| Fitness | kinetic_typography | neon_synthwave, brutalist, playful_bouncy |
| Finance | corporate_professional | minimal_clean, glassmorphism |
| Recipe / cooking | playful_bouncy | hand_drawn, retro_vhs |
| Travel | glassmorphism | luxury, neon_synthwave, retro_vhs |
| Tech news | neon_synthwave or corporate_professional | glassmorphism, brutalist |
| Motivational quote | kinetic_typography | hand_drawn, retro_vhs |
| Science fact | hand_drawn | minimal_clean, corporate_professional |
| Music release promo | neon_synthwave | retro_vhs, brutalist, luxury |
| E-commerce launch | brutalist (drop) / luxury (premium) | playful_bouncy, glassmorphism |

## Per-style gotchas

- **kinetic_typography**: `fit_lines` scales every line to the full width, so a 1-word line becomes enormous. Write hooks as 2–4 balanced lines of 2–3 words. CTAs over about 4 words get shrunk (there's a warning).
- **neon_synthwave**: content lives in the top 45% (`margin_bottom: 0.47`) above the sun. A scene with a headline plus a long sub plus a chart will auto-shrink, so split it.
- **retro_vhs**: text types out character by character. Long lines take seconds, so keep beats to ≤ 8 words. Its grain is deliberately low-rate (1 refresh/s) because per-frame grain made 185 MB files.
- **brutalist**: background colour cycles per scene and highlight slabs sit behind each heading line. White text on the slab is guaranteed; don't override `highlight`.
- **glassmorphism**: cards blur what is behind them, which is the most expensive style to render (≈13 ms/frame). Accent text sits on a mid-tone frosted card, so keep accent colours dark (#4426C8 passes).
- **luxury**: slow by design. Give beats ≥ 3 s. Don't add more than 3 bullets.
- **hand_drawn**: strokes "boil" at 8 fps (re-jittered each tick). `sketchy: false` on a layer turns this off.
- **playful_bouncy**: the CTA fires a confetti burst. Spring easing overshoots, so leave margin near edges.
- **minimal_clean**: has only one accent, so don't add colours via overrides or it stops looking minimal.
- **corporate_professional**: the slide-right entrance starts 140u left of its final spot. A frame grabbed in the first 0.3 s of a scene can show text cut at the left edge (transient).

## Making a new style

Copy the closest preset and change palette, fonts, decor kinds and motion first. Then render one spec
per niche with `preview --frames 0,50%,95%` and put the result in a contact sheet next to the existing
10. If it isn't recognisable at 150 px, push the background treatment (pattern, bg_cycle, overlay) further.
