# Composition: groups, masks, blend modes, paths, motion paths, camera, repeat

These features are for videos the semantic blocks can't express, such as explainers, animated
diagrams, logo animations and motion graphics. They can be mixed freely with semantic blocks in the
same scene. Working examples: `video-engine/demos/how_planes_fly.json` (an explainer) and
`demos/feature_test.json` (every feature, landscape).

Coordinates are the same everywhere: `x`/`y` are canvas fractions, and sizes are units
(1 unit = 1 px on a 1080-wide portrait canvas). Shapes and paths also accept `"N%"` sizes.

## group

```jsonc
{ "type": "group",
  "layers": [ ... ],             // required. Children use normal canvas coordinates
  "pivot": [0.5, 0.5],           // point the group scales and rotates around (canvas fractions)
  "x": 0.5, "y": 0.5,            // where the pivot is moved to (default: the pivot itself = no move)
  "start": 1.0,                  // children's clock starts here: their t = 0 is scene t = 1.0
  "speed": 2.0,                  // children's clock runs 2x
  "loop": 1.2,                   // children's clock repeats every 1.2 s (spinners, pulses)
  "mask": [ ... ],               // layers whose alpha cuts the group out (see Masks)
  "mask_mode": "alpha",          // alpha | alpha_inverted | luma | luma_inverted
  "blend": "multiply",           // composite the whole group with a blend mode
  "opacity": 0.8, "scale": 1.2, "rotation": 10, "keyframes": { ... }, "enter": "fade_up"
}
```

- **Authoring model:** place the children where they belong on the canvas, then animate the group to
  move, rotate or scale them all. No coordinate maths is needed.
- **Group opacity:** a group with a mask or blend renders offscreen, so its opacity fades the
  composite as one image. Overlapping children don't show through each other. A plain group
  multiplies opacity into each child instead.
- **Local clock:** inside a group with `start`, children's `start`, `enter.at`, keyframe `t` and
  `motion_path.start` are all relative to the group's start. Use this to reuse a block of animation
  at a different time: copy the group and change its `start`.
- **Semantic blocks inside a group** need no `x`/`y`. They are centred on (0.5, 0.5), or on their own
  `x`/`y` if given.
- Groups nest to any depth.

## Masks (track mattes)

```jsonc
{ "type": "group",
  "layers": [ { "type": "shape", "shape": "rect", "w": "220%", "h": "30%", "gradient": ["#C8371A", "#F2A541"] } ],
  "mask":   [ { "type": "text", "text": "STAY UP", "font": "accent", "size": 200, "y": 0.39 } ] }
```

| Effect | Recipe |
|---|---|
| Gradient or texture inside text | Content: gradient rect or particles. Mask: the text. |
| Wipe reveal | Content: the text. Mask: a full-width rect whose `dx` keyframe goes from -1080 to 0. |
| Hole punch / spotlight | `mask_mode: "alpha_inverted"` with a star, circle or text mask. |
| Fade-out edge | `mask_mode: "luma"` with a white→black `gradient` rect. |
| Text revealed through a moving shape | Mask: a shape with keyframes or a `motion_path`. |

The mask is drawn in the group's coordinates and on its clock, so moving the group moves the mask
with it. To move the mask alone, animate the mask layer.

## blend (any layer)

Any layer accepts `"blend"`: normal, multiply, screen, overlay, add, darken, lighten, color_dodge,
color_burn, hard_light, soft_light, difference, exclusion, hue, saturation, color, luminosity.

- **On a layer:** that layer blends with everything drawn before it. This is how overlapping
  circles in a Venn diagram darken where they overlap.
- **On a group:** the finished group blends as one image. Children overlap each other normally
  first, then the result blends with the background.

## Filters: blur, shadow, glow (any layer or group)

```jsonc
{ "type": "text", "text": "FOCUS", "keyframes": { "blur": [ {"t":0,"value":36}, {"t":1.3,"value":0,"easing":"ease_out"} ] } }
{ "type": "shape", "shape": "rect", "w": 760, "h": 380, "radius": 44, "color": "#FFFFFF",
  "shadow": { "dy": 26, "blur": 46, "color": "#000000@0.7" } }
{ "type": "path", "d": "...", "stroke": "accent", "draw_on": true, "glow": { "radius": 34, "strength": 2.2 } }
```

- `blur` (units) blurs the layer itself; keyframe it for focus pulls and defocus-out exits.
- `shadow` is drawn from the layer's shape (its alpha), offset by `dx`/`dy`, under the layer.
- `glow` is a blurred copy under the layer. It uses the layer's own colours by default, or a given
  `color`. `strength` (0..4) multiplies its opacity; neon looks want about 2.
- **On a group** the filter applies to the finished group, so one shadow sits under all the children
  together. Put the shadow on each child instead if each should cast its own.
- **Cost:** each filtered layer renders offscreen (one full-canvas pass) plus blurs of its bounding
  box. Big radii are blurred at reduced resolution, so a 40-unit blur costs about the same as a
  10-unit one. Expect ~3 ms per filtered layer per frame on one core. Fine for a handful per scene,
  but filter a group rather than 30 separate layers.
- Works through masks and blend modes: mask first, then the filters, then the blend.
- Working example: `video-engine/demos/fx_showcase.json`.

## path (SVG path data)

```jsonc
{ "type": "path",
  "d": "M2 17 C 12 2, 50 2, 98 17 C 60 21, 20 23, 2 17 Z",  // M L H V C S Q T A Z, abs + relative
  "viewbox": [0, 0, 100, 30], "w": 820,     // viewbox mode: the viewbox is scaled to w (or h) and centred on x/y
  "x": 0.5, "y": 0.53,
  "color": "text",                          // fill. "none" = no fill (default when only stroke is set)
  "stroke": "accent", "stroke_width": 6,
  "gradient": ["accent", "accent2"],        // vertical gradient fill instead of color
  "fill_rule": "nonzero",                   // or evenodd (holes in letters/donuts)
  "draw_on": true, "enter": { "type": "draw", "at": 0.5, "duration": 1.2 },
  "dash": [18, 16],                         // dashed stroke (units), also works while drawing on
  "arrow": 40,                              // arrowhead (units) that rides the draw-on tip
  "morph_to": "M2 17 C ...",                // second shape; keyframe "morph" 0 -> 1
  "sketchy": true                           // hand-drawn jitter (not with morph_to)
}
```

`coords` chooses how the numbers in `d` or `points` are read:

| coords | Numbers mean | Use for |
|---|---|---|
| `viewbox` (automatic when `viewbox` is set) | SVG user units, scaled so the viewbox is `w` units wide | Pasted SVG icons and shapes |
| `units` (default) | Units relative to the layer's x/y | Arrows, streamlines, drawn diagrams |
| `canvas` | Canvas fractions (0..1); x/y are ignored | Connectors between things placed on the canvas, trails |

- Instead of `d`, `points: [[x, y], ...]` draws a smooth curve through the points. `"smooth": false`
  gives straight segments and `"closed": true` closes the shape.
- **Morphing:** both shapes need the same number of subpaths (M commands). Segment counts may
  differ, because the engine splits segments to match. Keyframe it like this:
  `"keyframes": { "morph": [ { "t": 1, "value": 0 }, { "t": 2.4, "value": 1 } ] }`.
- **Draw-on:** `draw_on` needs the `draw` enter, or a `progress` keyframe, to animate. Without one
  the path is fully drawn from the start.

## motion_path (any layer)

```jsonc
"motion_path": { "points": [[-0.05, 0.78], [0.3, 0.62], [0.62, 0.7], [1.08, 0.52]],  // canvas fractions
                 "start": 0.2, "duration": 2.6, "easing": "ease_in_out",
                 "orient": true, "orient_offset": 90 }
// or "d": "M0.05 0.92 C 0.3 0.7, 0.7 1.1, 0.95 0.88"   (SVG data in canvas fractions)
```

- The layer travels the curve at constant speed, shaped by `easing`. Before `start` it waits at the
  first point and after the end it stays at the last.
- `orient` turns the layer to face along the path. `orient_offset` corrects for the artwork's own
  direction. The `plane` icon points up, so it needs **90**. Artwork that points right needs 0.
- **Trail:** a `path` with the same `points`, `coords: "canvas"`, `draw_on` and a `draw` enter with
  the same `at`/`duration`/`easing` draws a trail exactly behind the moving layer. Add `dash` for a
  dotted route.
- `motion_path` adds to the layer's position, so semantic blocks follow it too. Don't also keyframe
  `x`/`y`, because those override it.

## camera (scene)

```jsonc
"camera": { "x": 0.5, "y": 0.5, "zoom": 1.0, "rotation": 0,
            "keyframes": { "zoom": [ { "t": 0.4, "value": 1.0 }, { "t": 4.4, "value": 1.18 } ],
                           "y":    [ { "t": 0.4, "value": 0.5 }, { "t": 4.4, "value": 0.52 } ],
                           "x": [...], "rotation": [...] } }
```

- `x`/`y` is the canvas point shown at the centre of the frame and `zoom` magnifies around it.
- The camera moves the scene's own layers. The style background, overlay and scene decor (counters,
  HUD) stay fixed, so a camera move never shows an empty edge.
- **Pan across a world:** place content outside 0..1 (for example x = 1.5) and keyframe camera `x`
  from 0.5 to 1.5.
- Keep `zoom` at 1.2 or below for full-bleed content, since higher zooms crop it at the edges.
  Rotation of 5–8° reads as dynamic. More makes the frame corners show the plain background.

## repeat

```jsonc
{ "type": "repeat", "count": 4,
  "arrange": "circle",            // row | column | grid (with cols) | circle
  "center": [0.5, 0.52],          // the arrangement is centred here (circle: its centre)
  "dx": 0.08, "dy": 0.03,         // spacing in canvas fractions (row/column/grid)
  "cols": 10,                     // grid columns (implies arrange grid)
  "radius": 400, "start_angle": -90, "sweep": 360,   // circle: units, degrees (-90 = top), arc
  "orient": true,                 // circle: rotate each copy to point outward (artwork drawn pointing UP)
  "rotate": 15, "scale_step": -0.1, "opacity_step": -0.2,   // per-copy increments
  "delay": 0.3,                   // copy i runs on a clock delayed by i * 0.3 s
  "vary": { "text": ["LIFT", "THRUST", "WEIGHT", "DRAG"], "stroke": ["accent", "text"] },  // cycled per copy
  "layer": { "type": "path", "coords": "units", "d": "M0 -150 L0 -300", "stroke_width": 14, "arrow": 44,
             "draw_on": true, "enter": { "type": "draw", "at": 0.7, "duration": 0.6 } } }
```

- The copies' `x`/`y` are set by the arrangement, so any `x`/`y` in `layer` is ignored.
- Strings in `layer` may use `{i}` (1-based), `{i0}` (0-based) and `{n}` (count), for example
  `"text": "{i}/{n}"`.
- `vary` replaces whole fields per copy and cycles if shorter than `count`.
- `delay` also hides each copy until its turn, which suits staggered entrances. A copy without an
  `enter` simply appears at its delay.
- **Radial diagrams:** use `radius: 0` with `orient` and artwork pointing up from the origin. The
  copies then fan out from the centre. Put labels in a second repeat with a larger radius and no
  `orient`, so the text stays upright.
- The maximum is 500 copies. For more, nest a repeat inside a repeat.

## Pitfalls hit while building these

- **The style's alignment no longer moves placed blocks.** A semantic block with `x`/`y` (or inside
  a group) is centred on that point. Before this fix, left-aligned styles shifted it to the left of an
  invisible column, and rotating it swung it around that column's centre.
- **Loops can hide content in previews.** If a `loop` restarts on exactly the sampled frame, a
  fade-in loop shows nothing. Preview several frames, not just one, before deciding a looped layer
  is missing.
- **Group blend versus layer blend.** A multiply on the group doesn't darken overlaps between its
  children. Put `blend` on each child for that.
- **Offscreen cost.** Each masked or blended group adds a few milliseconds per frame at 1080×1920
  (two full-canvas buffers). Dozens per scene will slow rendering, so prefer one mask around
  several layers over many small masked groups.
- **Draw-on with a fill.** The fill appears at once while the stroke draws. For "draw, then fill",
  use two layers: a stroke-only path with `draw_on`, plus a fill-only copy with a delayed `fade`.
