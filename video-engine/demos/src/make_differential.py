"""Generates demos/what_is_a_differential.json (the Rhai is easier to write here than inside JSON)."""
import json, os

# The curve used throughout: convex near x0 = 2, with a wiggle so it reads as "any curve".
F = """
fn f(x) { 0.4 + 0.18 * (x - 0.5) * (x - 0.5) + 0.25 * x + 0.15 * (2.0 * x).sin() }
fn fp(x) { 0.36 * (x - 0.5) + 0.25 + 0.3 * (2.0 * x).cos() }
fn fmt(v, d) {
  let ki = if d == 2 { 100 } else if d == 3 { 1000 } else { 10000 };
  let n = (abs(v) * ki).round().to_int();
  let fr = "" + (n % ki);
  while fr.len() < d { fr = "0" + fr; }
  (if v < 0.0 { "-" } else { "" }) + (n / ki) + "." + fr
}
font("accent");
"""

INK = "text"
TAN = "accent"          # tangent / dy (coral)
BLUE = "#2F6FDB"        # dx
GREEN = "#1E9E6A"       # curve rise (delta y)

def cap(text, start, end, y=0.14, size=58, color="text", font="heading"):
    return {"type": "text", "text": text, "font": font, "size": size, "y": y, "color": color, "max_width": 940,
            "start": start, "end": end, "enter": {"type": "fade_up", "at": start, "duration": 0.5}, "exit": {"type": "fade", "duration": 0.35}}

# Scene 2: zoom into a point until the curve looks straight, then back out with the tangent showing.
ZOOM = F + f"""
let x0 = 2.0;
let cx = W / 2.0; let cy = H * 0.56;
let s0 = 190.0 * U;
// zoom in 1 -> 60 (1.4..5.0 s), hold, back out (5.8..7.2 s)
let k_in = ease("ease_in_out", clamp((t - 1.4) / 3.6, 0.0, 1.0));
let k_out = ease("ease_in_out", clamp((t - 5.8) / 1.4, 0.0, 1.0));
let lz = ln(60.0) * (k_in - k_out);
let z = exp(lz);
let s = s0 * z;
let y0 = f(x0);
// axes (only when zoomed out)
let ax = clamp(1.0 - (z - 1.0) / 1.5, 0.0, 1.0);
if ax > 0.01 {{
  let ox = cx + (0.0 - x0) * s; let oy = cy + y0 * s;
  line(W * 0.06, oy, W * 0.94, oy, 3 * U, with_alpha("muted", 0.5 * ax));
  line(ox, H * 0.24, ox, H * 0.86, 3 * U, with_alpha("muted", 0.5 * ax));
  text("x", W * 0.93, oy + 34 * U, 34, with_alpha("muted", ax));
  text("y", ox + 26 * U, H * 0.25, 34, with_alpha("muted", ax));
}}
// tangent appears once the curve has straightened
let ta = clamp((lz - ln(6.0)) / (ln(20.0) - ln(6.0)), 0.0, 1.0);
let ta = if t > 5.8 {{ 1.0 }} else {{ ta }};
let draw = clamp(t / 1.2, 0.0, 1.0);
let m = fp(x0);
if ta > 0.01 {{
  let span = W * 0.46;
  line(cx - span, cy + m * span, cx + span, cy - m * span, 5 * U, with_alpha("{TAN}", 0.9 * ta));
}}
let pts = [];
let n = 180;
for i in 0..=n {{
  let sx = W * 0.06 + W * 0.88 * i / n;
  if sx > W * 0.06 + W * 0.88 * draw {{ break; }}
  let x = x0 + (sx - cx) / s;
  let sy = cy - (f(x) - y0) * s;
  if sy > H * 0.22 && sy < H * 0.88 {{ pts.push([sx, sy]); }} else if pts.len() > 1 {{ polyline(pts, 7 * U, "{INK}"); pts = []; }} else {{ pts = []; }}
}}
if pts.len() > 1 {{ polyline(pts, 7 * U, "{INK}"); }}
circle(cx, cy, 13 * U, "{TAN}");
if draw >= 1.0 {{ text("P", cx - 30 * U, cy - 34 * U, 40, "{TAN}"); }}
// zoom readout
let zi = z.round().to_int();
let za = clamp((t - 1.2) / 0.3, 0.0, 1.0) * (1.0 - clamp((t - 7.0) / 0.4, 0.0, 1.0));
if za > 0.0 {{ text("zoom ×" + zi, W * 0.92, H * 0.24, 36, with_alpha("muted", za), "right"); }}
"""

# Scene 3: the tangent's slope triangle.
SLOPE = F + f"""
let x0 = 2.0;
let cx = W / 2.0; let cy = H * 0.56;
let s = 190.0 * U;
let y0 = f(x0);
let m = fp(x0);
let ox = cx + (0.0 - x0) * s; let oy = cy + y0 * s;
line(W * 0.06, oy, W * 0.94, oy, 3 * U, with_alpha("muted", 0.5));
line(ox, H * 0.24, ox, H * 0.86, 3 * U, with_alpha("muted", 0.5));
let span = W * 0.46;
line(cx - span, cy + m * span, cx + span, cy - m * span, 5 * U, with_alpha("{TAN}", 0.9));
let pts = [];
for i in 0..=180 {{
  let sx = W * 0.06 + W * 0.88 * i / 180;
  let x = x0 + (sx - cx) / s;
  let sy = cy - (f(x) - y0) * s;
  if sy > H * 0.22 && sy < H * 0.88 {{ pts.push([sx, sy]); }}
}}
polyline(pts, 7 * U, "{INK}");
// slope triangle: run 1 (blue), rise f'(x0) (coral)
let run = s;
let k1 = ease("ease_out", clamp((t - 0.8) / 0.7, 0.0, 1.0));
let k2 = ease("ease_out", clamp((t - 1.6) / 0.7, 0.0, 1.0));
if k1 > 0.0 {{
  line(cx, cy, cx + run * k1, cy, 7 * U, "{BLUE}");
  if k1 >= 1.0 {{ text("1", cx + run / 2.0, cy + 44 * U, 44, "{BLUE}"); }}
}}
if k2 > 0.0 {{
  line(cx + run, cy, cx + run, cy - m * run * k2, 7 * U, "{TAN}");
  if k2 >= 1.0 {{ text("f′(x) = " + fmt(m, 2), cx + run + 24 * U, cy - m * run / 2.0, 44, "{TAN}", "left"); }}
}}
circle(cx, cy, 13 * U, "{TAN}");
text("P", cx - 30 * U, cy - 34 * U, 40, "{TAN}");
"""

# Scene 4: dx, dy and delta-y; then dx shrinks while the view zooms so the triangle keeps its size.
DIFF = F + f"""
let x0 = 2.0;
let y0 = f(x0); let m = fp(x0);
let d_max = 1.4; let d_min = 0.01;
let grow = ease("ease_out", clamp((t - 0.3) / 1.0, 0.0, 1.0));
let shrink = ease("ease_in_out", clamp((t - 5.6) / 3.6, 0.0, 1.0));
let dx = if shrink > 0.0 {{ exp(ln(d_max) + (ln(d_min) - ln(d_max)) * shrink) }} else {{ d_max * grow }};
dx = max(dx, 0.0001);
// view: keep the triangle the same size on screen
let z = if shrink > 0.0 {{ d_max / dx }} else {{ 1.0 }};
let s = 340.0 * U * z;
let wx = x0 + d_max / z / 2.0; let wy = y0 + m * d_max / z / 2.0;
let cx = W / 2.0; let cy = H * 0.46;
let px = cx + (x0 - wx) * s; let py = cy - (y0 - wy) * s;
let X = x0 + dx;
let qx = px + dx * s;
let qy = py - (f(X) - y0) * s;       // on the curve
let ty = py - m * dx * s;            // on the tangent
// tangent and curve
line(px - W, py + m * W, px + W, py - m * W, 5 * U, with_alpha("{TAN}", 0.85));
let pts = [];
for i in 0..=200 {{
  let sx = W * 0.04 + W * 0.92 * i / 200;
  let x = x0 + (sx - px) / s;
  let sy = py - (f(x) - y0) * s;
  if sy > H * 0.2 && sy < H * 0.68 {{ pts.push([sx, sy]); }}
}}
if pts.len() > 1 {{ polyline(pts, 7 * U, "{INK}"); }}
if grow > 0.0 {{
  // dx (blue), dy up to the tangent (coral), delta-y up to the curve (green, offset right)
  line(px, py, qx, py, 7 * U, "{BLUE}");
  let a1 = clamp((t - 1.3) / 0.4, 0.0, 1.0);
  let a2 = clamp((t - 2.0) / 0.4, 0.0, 1.0);
  let a3 = clamp((t - 3.4) / 0.4, 0.0, 1.0);
  text("dx", (px + qx) / 2.0, py + 46 * U, 46, with_alpha("{BLUE}", a1));
  if a2 > 0.0 {{
    line(qx + 22 * U, py, qx + 22 * U, py + (qy - py) * a2, 7 * U, "{GREEN}");
    text("Δy", qx + 44 * U, (py + qy) / 2.0, 46, with_alpha("{GREEN}", a2), "left");
  }}
  if a3 > 0.0 {{
    line(qx, py, qx, py + (ty - py) * a3, 7 * U, "{TAN}");
    text("dy", qx - 22 * U, (py + ty) / 2.0, 46, with_alpha("{TAN}", a3), "right");
  }}
  circle(qx, qy, 11 * U, "{GREEN}");
  circle(qx, ty, 9 * U, "{TAN}");
}}
circle(px, py, 13 * U, "{INK}");
// readouts
let ra = clamp((t - 4.0) / 0.5, 0.0, 1.0);
if ra > 0.0 {{
  let dy_ = m * dx; let Dy = f(X) - y0; let gap = Dy - dy_;
  let top = H * 0.73; let lh = 62 * U; let lx = W * 0.2; let rx = W * 0.8;
  rrect(W * 0.12, top - 50 * U, W * 0.76, lh * 4.0 + 40 * U, 28 * U, with_alpha("surface", 0.9 * ra));
  font("body");
  text("dx", lx, top, 44, with_alpha("{BLUE}", ra), "left");      text(fmt(dx, 3), rx, top, 44, with_alpha("{BLUE}", ra), "right");
  text("Δy", lx, top + lh, 44, with_alpha("{GREEN}", ra), "left"); text(fmt(Dy, 4), rx, top + lh, 44, with_alpha("{GREEN}", ra), "right");
  text("dy", lx, top + lh * 2.0, 44, with_alpha("{TAN}", ra), "left"); text(fmt(dy_, 4), rx, top + lh * 2.0, 44, with_alpha("{TAN}", ra), "right");
  text("gap ÷ dx", lx, top + lh * 3.0, 44, with_alpha("text", ra), "left"); text(fmt(gap / dx, 3), rx, top + lh * 3.0, 44, with_alpha("text", ra), "right");
}}
"""

def script(code, params=None):
    l = {"type": "script", "code": code.strip("\n").split("\n")}
    if params:
        l["params"] = params
    return l

spec = {
    "canvas": {"w": 1080, "h": 1920, "fps": 30},
    "style": "minimal_clean",
    "audio": {"seed": 52},
    "meta": {"title": "What is a differential?",
             "note": "Calculus explainer. Generated by demos/src/make_differential.py; edit that, not this file."},
    "scenes": [
        {"duration": 4.0, "layers": [
            {"type": "headline", "text": "What is a differential?", "kicker": "CALCULUS, VISUALLY"},
            {"type": "paragraph", "text": "The small idea that makes all of calculus work."},
        ]},
        {"duration": 7.6, "transition": "crossfade", "layers": [
            script(ZOOM),
            cap("Take any smooth curve.", 0.1, 1.6),
            cap("Zoom in on one point…", 1.7, 4.0),
            cap("…and it looks like a straight line.", 4.1, 7.6),
        ]},
        {"duration": 5.6, "transition": "cut", "layers": [
            script(SLOPE),
            cap("That line is the tangent.", 0.0, 2.2),
            cap("Its slope is the derivative, f′(x).", 2.3, 5.6),
        ]},
        {"duration": 11.0, "transition": "crossfade", "layers": [
            script(DIFF),
            cap("Nudge x by a small step, dx.", 0.2, 1.9),
            cap("The curve rises by Δy.", 2.0, 3.3),
            cap("The tangent rises by dy = f′(x)·dx.", 3.4, 5.5),
            cap("Now shrink dx…", 5.6, 8.0),
            cap("…and the gap vanishes even faster.", 8.1, 11.0),
        ]},
        {"duration": 5.0, "layers": [
            {"type": "headline", "text": "dy = f′(x) · dx", "kicker": "THE DIFFERENTIAL"},
            {"type": "paragraph", "text": "The straight-line part of a change. The smaller the step, the better it fits."},
        ]},
        {"duration": 8.0, "layers": [
            {"type": "text", "text": "Example: estimate 3.01²", "font": "heading", "size": 76, "y": 0.2, "color": "text",
             "enter": {"type": "fade_up", "at": 0.1, "duration": 0.6}},
            {"type": "text", "text": "f(x) = x²   so   f′(x) = 2x", "font": "body", "size": 52, "y": 0.34, "color": "muted",
             "enter": {"type": "fade_up", "at": 0.9, "duration": 0.5}},
            {"type": "text", "text": "At x = 3:   f′(3) = 6", "font": "body", "size": 52, "y": 0.42, "color": "muted",
             "enter": {"type": "fade_up", "at": 1.9, "duration": 0.5}},
            {"type": "text", "text": "dy = 6 × 0.01 = 0.06", "font": "accent", "size": 64, "y": 0.51, "color": "accent",
             "enter": {"type": "fade_up", "at": 2.9, "duration": 0.5}},
            {"type": "text", "text": "3.01² ≈ 9 + 0.06 = 9.06", "font": "heading", "size": 88, "y": 0.62, "color": "text",
             "enter": {"type": "fade_up", "at": 4.1, "duration": 0.6}},
            {"type": "text", "text": "Exact: 9.0601", "font": "body", "size": 50, "y": 0.71, "color": "muted",
             "enter": {"type": "fade_up", "at": 5.6, "duration": 0.5}},
        ]},
        {"duration": 6.0, "layers": [
            {"type": "headline", "text": "Small changes are almost linear"},
            {"type": "bullet_list", "items": ["Physics: motion in tiny time steps", "Engineering: how measurement errors spread",
                                              "Machine learning: gradients that train models"]},
        ]},
        {"duration": 3.2, "layers": [
            {"type": "cta", "text": "Follow for more", "sub": "Calculus, one idea at a time"},
        ]},
    ],
}

here = os.path.dirname(os.path.abspath(__file__))
out = os.path.join(here, "..", "what_is_a_differential.json")
with open(out, "w", encoding="utf-8") as fh:
    json.dump(spec, fh, ensure_ascii=False, indent=1)
print("wrote", os.path.normpath(out))
