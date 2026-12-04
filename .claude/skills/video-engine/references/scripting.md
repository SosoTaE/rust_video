# Script layers (Rhai)

Use a `script` layer for anything JSON can't express: simulations and physics, generative art,
recursive or noise-driven shapes, live plots, and data with custom logic. Everything else should
stay in JSON, which is easier to validate and restyle. Working example:
`video-engine/demos/bell_curve.json` (random walks, a Galton board, a recursive tree).

Scripts are written in [Rhai](https://rhai.rs), a small sandboxed language with Rust/JS-like syntax.
A script can't touch files, the network or the machine. Runaway loops stop at 30 M operations,
with an error instead of a hang.

## The layer

```jsonc
{ "type": "script",
  "params": { "balls": 260, "rows": 12 },   // any JSON, available as P (and passed to setup)
  "seed": 4,                                 // optional; rand()/noise() are deterministic per seed
  "code": [                                  // a string, or an array of lines (joined with \n)
    "fn setup(p) { ... return state ... }",  // optional, runs ONCE at compile time
    "let r = 40 + 20 * (t * 3.0).sin();",    // top-level code runs EVERY frame
    "circle(W / 2.0, H / 2.0, r * U, \"accent\");"
  ],
  // or "file": "sim.rhai"                   // path relative to the spec
  "x": 0.5, "opacity": 0.8, "enter": "fade", "keyframes": { ... }  // the common fields work as on any layer
}
```

The script draws in **canvas pixels**: (0, 0) is the top-left corner and (W, H) the bottom-right.
Layer fields such as `x`, `keyframes`, `opacity` and `enter` transform the whole drawing as one unit.
`x`/`y` default to the canvas centre, which shifts nothing. Setting `x: 0.6` moves the drawing right by
0.1 × W. Rotation and scale pivot around that point. Scripts may sit inside groups (masks, blend, local clock) like any other layer.

## Values in scope (top-level code)

| Name | Meaning |
|---|---|
| `t` | Seconds since the layer's scene (or group) clock started. |
| `W`, `H` | Canvas size in px. |
| `U` | One unit in px (min(W,H)/1080). Multiply sizes by `U` so they scale with the canvas. |
| `DUR` | Length of the scene, or of the group's local timeline, in seconds. |
| `P` | The `params` object (`P.rows`, `P.colors[0]`, ...). |
| `S` | Whatever `setup()` returned (unit `()` if there is no setup). Read-only. |

**Rhai functions can't see these variables.** A `fn` only sees its own parameters, so pass `t`, `U`, values
from `P`, and so on in as arguments (see `branch(...)` in the tree example). Native functions such as
`circle` and `rand` work everywhere.

## Frames are independent: precompute in setup()

Frames render in parallel and out of order. **A frame can depend only on `t`, `P` and `S`**, never on the
previous frame, so a variable updated "every frame" doesn't work. For anything with memory, such as
physics, collisions, accumulation or random walks:

1. Simulate the whole run in `setup()` with a fixed step (e.g. 1/60 s), storing positions or events in arrays.
2. In the frame code, look up the state at `t` (index = `(t * 60).to_int()`, or interpolate).

Event-driven setups are fine too. The Galton board stores each ball's release time, path and final
stack slot, and every frame computes positions analytically.

## Drawing functions

Coordinates and sizes are px. Colours are strings: palette keys (`"accent"`, `"text@0.4"`), `"#rrggbb"`
or `"#rrggbbaa"`, or the result of the colour helpers. Every number argument accepts ints or floats.

| Function | Draws |
|---|---|
| `circle(x, y, r, color)` | Filled circle |
| `ring(x, y, r, width, color)` | Circle outline |
| `ellipse(x, y, rx, ry, color)` | Filled ellipse |
| `rect(x, y, w, h, color)` | Filled rectangle, **top-left** at x,y |
| `rrect(x, y, w, h, radius, color)` | Rounded rectangle, top-left at x,y |
| `line(x1, y1, x2, y2, width, color)` | Round-capped line |
| `polyline(points, width, color)` | Open stroke through `[[x,y], ...]` or flat `[x,y,x,y,...]` |
| `polygon(points, color)` | Filled closed shape |
| `arc(x, y, r, a0, a1, width, color)` | Stroked arc, degrees (0 = right, 90 = down) |
| `pie(x, y, r, a0, a1, color)` | Filled wedge (pie charts, progress) |
| `path(d, color)` / `stroke_path(d, width, color)` | SVG path data in px |
| `text(s, x, y, size, color)` | Text centred on x,y. `size` is in **units**, like JSON text |
| `text(s, x, y, size, color, align)` | `align`: `"left"` (x = left edge), `"center"` or `"right"` |

State (like Canvas2D or p5.js) applies to the calls that follow it:

| Function | Effect |
|---|---|
| `push()` / `pop()` | Save and restore transform, alpha and font |
| `translate(x, y)`, `rotate(deg)`, `scale(s)`, `scale(sx, sy)` | Transform later drawing |
| `alpha(a)` | Multiply opacity (0..1) |
| `font("heading" \| "body" \| "accent")` | The style's fonts. The default is heading |
| `font("consola.ttf")` | Any other font file, found like style fonts (assets/fonts, then system folders), e.g. a monospace face for code |
| `text_width(s, size)` | Width of `s` in units with the current font, e.g. to place a highlight under one token of a code line |

## Helpers

| Function | Returns |
|---|---|
| `rand(i)`, `rand(i, j)` | Deterministic pseudo-random float in [0, 1) for integer keys. The same keys always give the same value |
| `noise(x)`, `noise(x, y)` | Smooth value noise in [0, 1]. Feed it `t * speed` for organic wobble |
| `ease(name, p)` | Any engine easing (`"ease_out"`, `"spring"`, `"bounce"`...) applied to p in 0..1 |
| `lerp(a, b, k)`, `clamp(x, lo, hi)` | The usual |
| `rgb(r, g, b)`, `rgba(r, g, b, a)` | Colour string (0..255 channels, alpha 0..1) |
| `hsl(h, s, l)`, `hsla(h, s, l, a)` | Colour from hue degrees, saturation and lightness (0..1) |
| `mix(c1, c2, k)`, `with_alpha(c, a)` | Blend two colours / scale alpha. Palette keys work |
| `sin cos tan asin acos atan sqrt exp ln log` | Accept ints too. `atan(y, x)`, `hypot(x, y)` |

Rhai built-ins also work: `x.sin()`, `x.floor()`, `x.to_int()`, `i.to_float()`, `PI()`, `abs`,
`min`, `max`, arrays (`push`, `len`, `extract(start, n)`), maps `#{ a: 1 }` with `m.a` access,
`for i in 0..n`, `loop`/`break`, and string `+`. `print(x)` writes to the render log, which is useful
while debugging.

## Rhai gotchas (all hit while writing the demos)

- **Integer division.** `d / maxd` with two ints is integer division, so it's 0 for d < maxd and a colour
  gradient silently disappears. Write `d * 1.0 / maxd` or `d.to_float() / maxd`.
- **Ints and floats mix in arithmetic and comparisons** (`1 + 2.5` and `i > n * 0.5` work), but some
  built-in methods are float-only. Use `.to_float()` when a call says "Function not found: ... (i64)".
- **Functions can't see top-level variables.** Pass them in as parameters.
- **`for b in array` copies each element.** That's fine for hundreds of items. For tens of thousands,
  index into `S` instead.
- **Strings in JSON need escaped quotes.** Inside `"code": [...]`, write `\"accent\"`. For long scripts
  use `"file": "name.rhai"` and skip the escaping.
- **Avoid shared mutable state.** There is no way to carry values between frames (see above).

## Errors

- **`validate` runs `setup()`, then a dry run of the frame code every 0.5 s of the scene.** Syntax
  errors, unknown functions, bad colours and runtime errors such as index out of range, division by
  zero or the operation limit all fail validation, with the line and position.
- **Errors that occur only between the sampled times appear during rendering** as
  `warning: ... script error at t=...`. The layer is skipped on the frames that fail, so treat the
  warning as a bug.

## Performance

The script runs once per frame on whichever thread renders that frame. As a guide, the bell-curve
demo, whose Galton scene moves 260 balls through 90 pegs every frame, renders at about 190 fps on a
20-thread machine. Keep per-frame work in the tens of thousands of operations, and precompute anything heavy in
`setup()`. Text is cached by string, size and colour, so a counter that changes every frame creates
new sprites, which is fine for short labels.
