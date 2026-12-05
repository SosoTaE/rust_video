# Spec reference

The authoritative source is `video-engine/src/spec.rs` (`LAYER_TYPES` table). The validator
rejects unknown fields with a "did you mean" suggestion. Run `video-engine validate <spec>` after every edit.

## Top level

```jsonc
{
  "canvas": { "w": 1080, "h": 1920, "fps": 30 },   // even w/h. Defaults are shown. Landscape: 1920x1080
  "duration": 16.2,          // optional. If given it must equal the sum of scene durations (±1 frame)
  "style": "minimal_clean",  // or { "preset": "luxury", "overrides": { ...deep-merged into the preset... } }
  "audio": { "enabled": true, "bpm": 96, "seed": 7, "volume": 1.0, "sfx": true, "synth": true, "duck": 0.3 },  // all optional
  "meta": { "title": "Lake views from every room", "niche": "real_estate" },     // free-form. title feeds {title}
  "scenes": [ ... ],
  "tracks": [ { "path": "media/voice.wav", "role": "voice" } ],   // optional audio files (media.md)
  "captions": { "srt": "media/subs.srt" }                          // optional subtitles (media.md)
}
```

- `audio.bpm` overrides the style's tempo. `seed` varies chords and patterns (give every video its own).
  `sfx` adds whooshes/hits on scene cuts. `volume` is a linear gain on the normalised mix.
- `audio.synth` (default: true unless a `music` track exists) turns the procedural score and its cut SFX
  on or off. `audio.duck` is the music level while a voice track plays (1 = no ducking).
- `style.overrides` can change any style field (palette, fonts, type, layout, motion, transition, card,
  decor, background, overlay, post, music). Objects merge deeply and arrays replace whole.
  `landscape` is not allowed here; it belongs in the preset.

## Scene

```jsonc
{
  "duration": 3.0,                 // seconds, > 0
  "transition": "slide:left",      // optional, how this scene ENTERS. Default comes from the style
  "background": "accent2",         // optional solid colour replacing the style background for this scene
  "valign": "center",              // top | center | bottom (auto-laid-out blocks)
  "camera": { "zoom": 1.1, "keyframes": { "x": [...] } },  // optional pan/zoom/rotate, see composition.md
  "note": "anything",              // ignored, for humans
  "layers": [ ... ]                // drawn in order. Semantic blocks are auto-laid-out
}
```

`transition` is a name, `"name:dir"`, or an object
`{ "type": "wipe", "duration": 0.5, "easing": "ease_in_out", "dir": "right", "color": "accent" }`.
The engine clamps duration to ≤ 0.5 × each adjacent scene. The first scene's transition is ignored.

## Values

| Thing | Format |
|---|---|
| `x`, `y` | Fractions of the canvas measured to the layer's centre: 0.5 / 0.5 = centre. Values outside 0..1 are allowed (off-canvas). |
| sizes (`size`, `w`, `h`, `r`, `radius`, `stroke_width`, `spacing`, `dx`/`dy`) | **Units**: 1u = min(w,h)/1080 px, so 100u is 100 px on both 1080x1920 and 1920x1080. Shape `w`/`h`/`r` also accept `"25%"` (of canvas width / height / short side). |
| text `max_width` | Fraction of canvas width (default 0.84). |
| times (`start`, `end`, keyframe `t`, enter `at`) | Seconds from the start of the **scene**. |
| colours | `"#RGB"`, `"#RRGGBB"`, `"#RRGGBBAA"`, a palette key (`bg bg2 surface text muted accent accent2 accent3 on_accent`), `white`/`black`/`transparent`, optionally with `@alpha`: `"accent@0.4"`. |
| text templates | In style decor text: `{scene}` (01), `{scenes}` (06), `{title}` (meta.title, upper-cased). |

## Fields every layer accepts

| Field | Meaning |
|---|---|
| `type` | Layer type (below). |
| `id`, `note` | Ignored, for humans. |
| `start`, `end` | Visibility window in scene seconds. Semantic blocks use `start` to delay their entrance. |
| `x`, `y` | Position. On a **semantic** block this opts it out of auto-layout and places it there. |
| `opacity` (0..1), `scale`, `rotation` (deg) | Base values. |
| `enter` | Preset name, or `{ "type", "at", "duration", "easing", "stagger" }`. Overrides the style's entrance. |
| `exit` | Preset name, or `{ "type", "duration" }`. Plays so it ends at `end` (or scene end). |
| `keyframes` | `{ "prop": [ { "t": 0, "value": 1, "easing": "ease_out" }, ... ] }`, sorted by t. |
| `ambient` | `float` \| `pulse` \| `wobble` \| `spin`: continuous motion on top of everything else. |
| `card` | `false` keeps this block out of the style's card. |
| `blend` | Blend mode for this layer (multiply, screen, overlay, add, ...). See [composition.md](composition.md). |
| `blur` | Gaussian blur radius in units (0 = sharp). Keyframable as `blur` (focus pulls, defocus). |
| `shadow` | Drop shadow: `true`, or `{ "color": "#000000@0.45", "dx": 0, "dy": 14, "blur": 28 }` (units). |
| `glow` | Glow: `true`, or `{ "color": "self", "radius": 24, "strength": 1.2 }`. `self` glows in the layer's own colours. |
| `motion_path` | Move along a curve: `{ "points" or "d" (canvas fractions), "start", "duration", "easing", "orient", "orient_offset" }`. |

### Keyframes

Props: `x y dx dy scale scale_x scale_y rotation opacity progress morph blur`.

- `x`/`y` values are canvas fractions and **override** the position. `dx`/`dy` are units and **add**.
- `blur` (units) **overrides**; it works on any layer and on groups.
- `scale*` and `opacity` **multiply** the base. `rotation` **adds**. `progress` (0..1) drives draw-on shapes, bars and typewriter reveals.
- A keyframe's `easing` shapes the segment **arriving** at it (default `ease_in_out`).
- Before the first key the first value holds, and after the last key the last value holds.
- A keyframed prop **replaces** the enter preset's track for that prop. If you keyframe `opacity`
  on a layer that fades in, you lose the fade unless your keys include it.

### Easings

`linear`, `ease_in`, `ease_out` (cubic), `ease_in_out`, `ease_out_quad`, `ease_in_out_sine`, `ease_out_expo`,
`ease_in_out_expo`, `back_out` (overshoot), `spring` (damped, settles exactly at 1), `bounce`, `elastic`,
`hold` (jumps at the key: hard cuts).

### Enter presets
| Preset | Motion |
|---|---|
| `none` / `cut` | Already visible / appears at `at`. |
| `fade` | Opacity 0→1. |
| `fade_up`, `fade_down` | Fade plus a 70u rise / fall (the preset's easing shapes the travel). |
| `rise` | Fade plus a rise of 0.7× the block's own height (glass). |
| `slide_left`, `slide_right` | 140u horizontal travel plus fade. `slide_up`: 420u from below. |
| `pop` | Scale 0→1. Use `back_out` or `spring` easing for overshoot. |
| `zoom_in` | Scale 1.25→1 plus fade. |
| `drop` | Falls 520u from above (`bounce` easing). |
| `slam` | Appears instantly at 2.4× and snaps to 1× (kinetic). |
| `spin` | −120° plus scale 0.2→1. |
| `typewriter` | Fade per piece. Pair it with `animate: "chars"` for typing. |
| `write` | Handwriting (text layers): a soft-edged sweep uncovers the text left to right over `duration`, line after line. Other layers fade in. |
| `draw` | Strokes drawn on (`progress` 0→1). |

The style sets the default per-block entrance (`motion.enter`), split (`block | lines | words | chars`),
duration, stagger between pieces, and stagger between blocks.

### Exit presets
`none`, `cut`, `fade`, `fade_down`, `slide_left`, `zoom_out`, `pop_out`. Style exits play **only when the next scene
enters with a cut**. Otherwise the transition is the exit (see SKILL.md pitfalls).

### Transitions
| Name | Effect | Options |
|---|---|---|
| `cut` | Hard cut (duration forced to 0). | |
| `crossfade` | Dissolve. | |
| `slide` | New scene pushes the old one out. | `dir`: left/right/up/down |
| `wipe` | Hard-edged reveal with a coloured leading bar. | `dir`, `color` (`transparent` = no bar) |
| `zoom` | Old scene scales up and fades while the new one grows from 85%. | |
| `glitch` | RGB split, slice offsets, noise. | |
| `flash` | Dips through `color` (white flash, or black for a dip-to-black). | `color` |

## Semantic layers (auto-laid-out; look comes from the style)

| Type | Required | Optional |
|---|---|---|
| `headline` | `text` | `kicker` (small label above), `sub` (line below), `size` (`xl` / `l` / `m` / `s`), `align` (left/center/right), `color`, `animate` (block/lines/words/chars) |
| `paragraph` | `text` | `size`, `align`, `color` |
| `bullet_list` | `items` (2–5 strings) | `title`, `numbered` |
| `stat_counter` | `value` | `from` (0), `prefix`, `suffix`, `decimals`, `label`, `thousands` (auto ≥ 10 000), `count_duration` |
| `quote` | `text` | `author` |
| `cta` | `text` (2–4 words) | `sub` ("Link in bio") |
| `bar_chart` | `bars`: `[{ "label", "value" }]` (1–8) | `title`, `unit` (currency goes before the number, other units after), `decimals` |
| `line_chart` | `values`: `[..]` (2–60), or `series`: `[{ "name", "values", "color" }]` (1–4, same length) | `labels` (x axis, thinned automatically), `title`, `unit`, `decimals`, `min`/`max` (default: 0..max), `smooth` (true), `area` (default: true for one series), `color` |
| `pie_chart` | `slices`: `[{ "label", "value", "color" }]` (1–8) | `donut` (true = 0.58 hole, false = pie, or a hole size 0..0.9), `center` (text in the hole; default: biggest share and its label), `show` (`percent` default, or `value` in the legend), `title`, `unit`, `decimals` |
| `progress_bar` | `value` (0..1) | `label`, `w`, `h`, `color` |
| `icon` | `name` | `size` (200u), `color`, `badge` (circle behind, default true) |
| `badge` | `text` | `color` |
| `spacer` | — | `size` (60u) |

Icons: `house dumbbell coin flame plane chip star atom note bag heart check arrow bolt pin clock play
leaf trend globe sparkle quote`.

Layout: blocks stack inside the style's safe area with the style's gap and vertical alignment. The
stack auto-shrinks (×0.9, up to 6 times) until it fits, and warns if it still overflows. Landscape scenes that mix
a visual block (stat/chart/icon/progress) with text get two columns: visual left, text right.
`icon`, `badge` and `spacer` enter together with the block after them.

## Primitive layers (explicit placement)

| Type | Required | Optional (defaults) |
|---|---|---|
| `solid` | `color` | Full-canvas fill. |
| `gradient` | `colors` | `kind` (linear/radial), `angle` (180 = top→bottom, CSS convention), `center` ([0.5,0.4]), `radius` (0.8) |
| `shape` | `shape` | `w` (200) `h` `r` `radius` `color` `stroke` `stroke_width` (6) `points` `sides` `inner` (0.45) `slices` `sketchy` `gradient` (list) `draw_on` `x2` `y2` `soft` `inset` (40) |
| `text` | `text` | `size` (48) `font` (heading/body/accent) `color` `align` `max_width` (0.84) `uppercase` `tracking` (em) `animate` `glow` `anchor` (center; `top`/`bottom` pin that edge at y, for paragraphs of unknown height) `markup` (rich text, below; default `type.markup`) `emphasis` (colour of `*…*`; default `type.emphasis_color`) |
| `image` | `path` (relative to the spec) | `w` (600) `h` `fit` (cover/contain) `radius` |
| `particles` | — | `kind` (dot/square/confetti/star/sparkle/bubble/ember/streak) `count` (40) `colors` `size` ([4,10]) `speed` (40) `angle` (-90 = up) `spread` `area` ([x0,y0,x1,y1] fractions) `seed` `twinkle` `burst` `gravity` `life` |
| `pattern` | `pattern` | grid/dots/stripes/checker/scanlines/noise/paper: `color` `spacing` (60) `thickness` (2) `vx` `vy` (scroll px/s). `perspective_grid`: `horizon` (0.6) `spacing` (120) `speed` `thickness` (2.5) `glow` |
| `timecode` | — | `size` (40) `font` `color` `align` `from` (seconds offset) |

**Rich text** (`markup: true` on a text layer, or `"type": {"markup": true}` in the style for every
block's headings, bullets, body copy and CTA):

| Markup | Result |
|---|---|
| `*word*` | Emphasis, drawn in `emphasis` (default the accent) |
| `x^2`, `x^{n−1}` | Superscript (62% size, raised) |
| `H_2O`, `a_{ij}` | Subscript |
| `{yellow\|some words}` | Colour span: any palette key or colour a `color` field takes |
| `\*` `\^` `\_` `\{` `\\` | The literal character |

Spans nest (`*n*x^{*n*−1}`). A `{` with no `|` before its `}` is plain text, so `{x}` stays as typed.
Markup is off by default, so `snake_case` and `5*3` in existing specs are unaffected. On a CTA button
filled with the emphasis colour, `*…*` keeps the label colour. Every split (`block`, `lines`,
`words`, `chars`) and enter works with it.

Shapes:
- `rect` (`radius` rounds the corners)
- `frame` (canvas border at `inset`)
- `circle` (`r`; `slices` > 0 gives a striped sunset sun)
- `ellipse`, `ring`, `line` (from x,y to `x2`,`y2`)
- `triangle`
- `star` (`points`, `inner`)
- `polygon` (`sides`, or `points: [[x,y]...]` in units)
- `blob`, `squiggle`

`soft: true` gives a blurred radial falloff (glows, light blobs). `sketchy` gives wobbly boiling strokes.
`draw_on` animates the stroke with `progress`.

## Composition layers

Details and recipes are in [composition.md](composition.md).

| Type | Required | Optional |
|---|---|---|
| `group` | `layers` | `pivot` `mask` `mask_mode` (alpha/alpha_inverted/luma/luma_inverted) `speed` `loop`, plus `blend` and `start` (the children's clock starts here) |
| `path` | `d` or `points` | `coords` (units/canvas/viewbox) `viewbox` `w` `h` `color` `stroke` `stroke_width` `gradient` `fill_rule` `draw_on` `dash` `arrow` `morph_to` `smooth` `closed` `sketchy` |
| `repeat` | `layer` `count` | `arrange` (row/column/grid/circle) `cols` `dx` `dy` `center` `radius` `start_angle` `sweep` `orient` `rotate` `scale_step` `opacity_step` `delay` `vary` `pivot` |

`morph` (0..1) is keyframable on paths that have `morph_to`.

## Media layers

Details, tracks and captions are in [media.md](media.md).

| Type | Required | Optional |
|---|---|---|
| `video` | `path` | `w` `h` `fit` (cover/contain) `trim` `speed` (0.1..10) `loop` `volume` (clip audio, 0 = silent) `radius` |

## Style file fields (for `overrides` or new presets)

`palette` (9 keys), `fonts.heading/body/accent` (lists of font *file names*, first found wins),
`type`:
- sizes: `heading_size`, `body_size`, `kicker_size`, `stat_size`
- case: `heading_upper`, `kicker_upper`
- spacing: trackings, `line_height`
- `align`
- `heading_mode`: `wrap` or `fit_lines`
- colour: `heading_color`, `heading_fill` (gradient list), `line_colors`
- effects: `glow`, `shadow`, `highlight` (none/box/marker), `highlight_color`
- rich text: `markup` (bool, default false), `emphasis_color` (default `accent`)

`layout`: `margin_x`, `margin_y`, `margin_top`, `margin_bottom`, `gap`, `valign`.

`motion`: `enter`, `split`, `easing`, `duration`, `stagger`, `block_stagger`, `start`, `exit`, `exit_duration`, `ambient`, `count_duration`.

`transition`: `type`, `duration`, `easing`, `dir`, `color`, `cycle` (list such as `["zoom", "slide:up"]`).

`card`: `kind` (none/solid/glass/sketch/outline/brutal), `radius`, `padding`, `color`, `border`, `border_width`, `shadow`, `blur`, `apply_to`.

`decor`:
- `kicker`: text, pill, box, lines, prompt, circled, neon
- `underline`: none, bar, rule, scribble, neon
- `bullet`: dash, check, dot_num, square_num, number, diamond, chevron, triangle, checkbox, glass_dot
- `button`: pill, brutal, outline, sketch, neon, underline, block, inverted, glass
- `sketchy`, `boil_fps`, `hook_icon`, `cta_confetti`

Remaining fields:
- `background`: primitive layers, drawn in global time
- `bg_cycle`: per-scene colours
- `scene_decor`: primitive layers added to every scene
- `overlay`: primitives drawn over everything
- `post`: scanlines, chromatic, jitter, grain (`amount` / `size` / `fps`), tracking_band
- `music`: bpm, root, scale, progressions, drums, bass, pad, lead, swing, hiss, wow, sfx, lowpass, level
- `landscape`: a block deep-merged when w > h
