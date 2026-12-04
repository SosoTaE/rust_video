"""Generates the "What is a differential?" explainer in English and Georgian.

    python demos/src/make_differential.py

writes demos/what_is_a_differential.json (English, fixed timing, synth music only) and
demos/what_is_a_differential_ka.json (Georgian, with an ElevenLabs voice-over). The Georgian timing comes
from the voice-over: scene lengths fit the narration, and every caption and animation beat is placed
on the word that names it, using the per-character timestamps saved next to demos/media/ka/n*.mp3.
The Rhai is easier to write here than inside JSON.
"""
import json, os, subprocess

HERE = os.path.dirname(os.path.abspath(__file__))
DEMOS = os.path.normpath(os.path.join(HERE, ".."))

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

# Scene 2: zoom into a point until the curve looks straight, then back out with the tangent showing.
# P: z0..z1 zoom in, o0..o1 zoom out, zoom_label.
ZOOM = F + f"""
let x0 = 2.0;
let cx = W / 2.0; let cy = H * 0.56;
let s0 = 190.0 * U;
let k_in = ease("ease_in_out", clamp((t - P.z0) / (P.z1 - P.z0), 0.0, 1.0));
let k_out = ease("ease_in_out", clamp((t - P.o0) / (P.o1 - P.o0), 0.0, 1.0));
let lz = ln(60.0) * (k_in - k_out);
let z = exp(lz);
let s = s0 * z;
let y0 = f(x0);
let ax = clamp(1.0 - (z - 1.0) / 1.5, 0.0, 1.0);
if ax > 0.01 {{
  let ox = cx + (0.0 - x0) * s; let oy = cy + y0 * s;
  line(W * 0.06, oy, W * 0.94, oy, 3 * U, with_alpha("muted", 0.5 * ax));
  line(ox, H * 0.24, ox, H * 0.86, 3 * U, with_alpha("muted", 0.5 * ax));
  text("x", W * 0.93, oy + 34 * U, 34, with_alpha("muted", ax));
  text("y", ox + 26 * U, H * 0.25, 34, with_alpha("muted", ax));
}}
// the tangent appears once the curve has straightened, and stays while zooming back out
let ta = clamp((lz - ln(6.0)) / (ln(20.0) - ln(6.0)), 0.0, 1.0);
let ta = if t > P.o0 {{ 1.0 }} else {{ ta }};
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
let zi = z.round().to_int();
let za = clamp((t - P.z0 + 0.2) / 0.3, 0.0, 1.0) * (1.0 - clamp((t - P.o1 + 0.2) / 0.4, 0.0, 1.0));
if za > 0.0 {{ text(P.zoom_label + " ×" + zi, W * 0.92, H * 0.24, 36, with_alpha("muted", za), "right"); }}
"""

# Scene 3: the tangent's slope triangle. P: k1 (run appears), k2 (rise appears).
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
let run = s;
let k1 = ease("ease_out", clamp((t - P.k1) / 0.7, 0.0, 1.0));
let k2 = ease("ease_out", clamp((t - P.k2) / 0.7, 0.0, 1.0));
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
# P: g0 (dx grows), a1 (dx label), a2 (delta-y), a3 (dy), r (readouts), s0..s1 (shrink), gap_label.
DIFF = F + f"""
let x0 = 2.0;
let y0 = f(x0); let m = fp(x0);
let d_max = 1.4; let d_min = 0.01;
let grow = ease("ease_out", clamp((t - P.g0) / 1.0, 0.0, 1.0));
let shrink = ease("ease_in_out", clamp((t - P.s0) / (P.s1 - P.s0), 0.0, 1.0));
let dx = if shrink > 0.0 {{ exp(ln(d_max) + (ln(d_min) - ln(d_max)) * shrink) }} else {{ d_max * grow }};
dx = max(dx, 0.0001);
let z = if shrink > 0.0 {{ d_max / dx }} else {{ 1.0 }};
let s = 340.0 * U * z;
let wx = x0 + d_max / z / 2.0; let wy = y0 + m * d_max / z / 2.0;
let cx = W / 2.0; let cy = H * 0.46;
let px = cx + (x0 - wx) * s; let py = cy - (y0 - wy) * s;
let X = x0 + dx;
let qx = px + dx * s;
let qy = py - (f(X) - y0) * s;
let ty = py - m * dx * s;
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
  line(px, py, qx, py, 7 * U, "{BLUE}");
  let a1 = clamp((t - P.a1) / 0.4, 0.0, 1.0);
  let a2 = clamp((t - P.a2) / 0.4, 0.0, 1.0);
  let a3 = clamp((t - P.a3) / 0.4, 0.0, 1.0);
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
let ra = clamp((t - P.r) / 0.5, 0.0, 1.0);
if ra > 0.0 {{
  let dy_ = m * dx; let Dy = f(X) - y0; let gap = Dy - dy_;
  let top = H * 0.73; let lh = 62 * U; let lx = W * 0.2; let rx = W * 0.8;
  rrect(W * 0.12, top - 50 * U, W * 0.76, lh * 4.0 + 40 * U, 28 * U, with_alpha("surface", 0.9 * ra));
  font("body");
  text("dx", lx, top, 44, with_alpha("{BLUE}", ra), "left");      text(fmt(dx, 3), rx, top, 44, with_alpha("{BLUE}", ra), "right");
  text("Δy", lx, top + lh, 44, with_alpha("{GREEN}", ra), "left"); text(fmt(Dy, 4), rx, top + lh, 44, with_alpha("{GREEN}", ra), "right");
  text("dy", lx, top + lh * 2.0, 44, with_alpha("{TAN}", ra), "left"); text(fmt(dy_, 4), rx, top + lh * 2.0, 44, with_alpha("{TAN}", ra), "right");
  text(P.gap_label, lx, top + lh * 3.0, 44, with_alpha("text", ra), "left"); text(fmt(gap / dx, 3), rx, top + lh * 3.0, 44, with_alpha("text", ra), "right");
}}
"""


def script(code, params):
    return {"type": "script", "code": code.strip("\n").split("\n"), "params": params}


def cap(text, start, end, y=0.14, size=58):
    return {"type": "text", "text": text, "font": "heading", "size": size, "y": y, "color": "text", "max_width": 0.86,
            "start": round(start, 3), "end": round(end, 3),
            "enter": {"type": "fade_up", "at": round(start, 3), "duration": 0.5}, "exit": {"type": "fade", "duration": 0.35}}


def caps(items, scene_end, **kw):
    """Captions shown back to back: [(text, start), ...]; each ends where the next begins."""
    out = []
    for i, (txt, st) in enumerate(items):
        en = items[i + 1][1] - 0.1 if i + 1 < len(items) else scene_end
        out.append(cap(txt, st, en, **kw))
    return out


def line_at(text, at, y, size, font="body", color="muted"):
    return {"type": "text", "text": text, "font": font, "size": size, "y": y, "color": color, "max_width": 0.9,
            "enter": {"type": "fade_up", "at": round(at, 3), "duration": 0.6 if font == "heading" else 0.5}}


# ---------------------------------------------------------------------------------------------
# Language data. Each scene: duration, captions/lines with times, script params.

def english():
    T = {
        "d": [4.0, 7.6, 5.6, 11.0, 5.0, 8.0, 6.0, 3.2],
        "zoom": {"z0": 1.4, "z1": 5.0, "o0": 5.8, "o1": 7.2, "zoom_label": "zoom"},
        "slope": {"k1": 0.8, "k2": 1.6},
        "diff": {"g0": 0.3, "a1": 1.3, "a2": 2.0, "a3": 3.4, "r": 4.0, "s0": 5.6, "s1": 9.2, "gap_label": "gap ÷ dx"},
        "c2": [("Take any smooth curve.", 0.1), ("Zoom in on one point…", 1.7), ("…and it looks like a straight line.", 4.1)],
        "c3": [("That line is the tangent.", 0.0), ("Its slope is the derivative, f′(x).", 2.3)],
        "c4": [("Nudge x by a small step, dx.", 0.2), ("The curve rises by Δy.", 2.0), ("The tangent rises by dy = f′(x)·dx.", 3.4),
               ("Now shrink dx…", 5.6), ("…and the gap vanishes even faster.", 8.1)],
        "ex": [("Example: estimate 3.01²", 0.1), ("f(x) = x²   so   f′(x) = 2x", 0.9), ("At x = 3:   f′(3) = 6", 1.9),
               ("dy = 6 × 0.01 = 0.06", 2.9), ("3.01² ≈ 9 + 0.06 = 9.06", 4.1), ("Exact: 9.0601", 5.6)],
        "hook": ("What is a differential?", "CALCULUS, VISUALLY", "The small idea that makes all of calculus work."),
        "formula": ("dy = f′(x) · dx", "THE DIFFERENTIAL", "The straight-line part of a change. The smaller the step, the better it fits."),
        "why": ("Small changes are almost linear", ["Physics: motion in tiny time steps", "Engineering: how measurement errors spread",
                                                    "Machine learning: gradients that train models"]),
        "cta": ("Follow for more", "Calculus, one idea at a time"),
        "title": "What is a differential?",
        "tracks": [],
    }
    return T


class Narration:
    """One voice-over clip with per-character timestamps (ElevenLabs `with_timestamps`)."""

    def __init__(self, n):
        base = os.path.join(DEMOS, "media", "ka", f"n{n}")
        a = json.load(open(base + ".json", encoding="utf-8"))
        self.text = "".join(a["characters"])
        self.starts = a["character_start_times_seconds"]
        self.end = a["character_end_times_seconds"][-1]
        self.rel = f"media/ka/n{n}.mp3"

    def at(self, phrase, nth=1):
        """Start time of the nth occurrence of a phrase."""
        i = -1
        for _ in range(nth):
            i = self.text.find(phrase, i + 1)
            if i < 0:
                raise SystemExit(f"phrase not found in narration: {phrase!r}")
        return self.starts[i]


def georgian():
    LEAD = 0.35   # voice starts this long after the scene cut
    N = {i: Narration(i) for i in range(1, 9)}
    v = lambda i, phrase, nth=1: LEAD + N[i].at(phrase, nth)
    end = lambda i: LEAD + N[i].end

    d1 = max(4.0, end(1) + 0.8)
    # zoom: in on "გაადიდეთ" ("zoom in"), straight by "სწორ" ("straight"), back out after the narration
    z0, z1 = v(2, "გაადიდეთ"), v(2, "სწორ") + 0.2
    o0 = max(z1 + 0.4, end(2) + 0.2)
    zoom = {"z0": z0, "z1": z1, "o0": o0, "o1": o0 + 1.4, "zoom_label": "გადიდება"}
    d2 = o0 + 1.4 + 0.4
    slope = {"k1": v(3, "მისი"), "k2": v(3, "წარმოებულია")}
    d3 = max(5.6, end(3) + 1.2, slope["k2"] + 1.6)
    diff = {"g0": v(4, "პატარა"), "a1": v(4, "დე იქსით"), "a2": v(4, "მრუდი") + 0.2, "a3": v(4, "მხები") + 0.2,
            "r": v(4, "რაც"), "s0": v(4, "ახლა", 2), "gap_label": "სხვაობა ÷ dx"}
    diff["s1"] = max(diff["s0"] + 3.6, end(4))
    d4 = diff["s1"] + 1.4
    d5 = max(5.0, end(5) + 0.9)
    ex = [("მაგალითი: შევაფასოთ 3.01²", 0.1), ("f(x) = x², ამიტომ f′(x) = 2x", v(6, "იქს კვადრატის")),
          ("x = 3-ზე:   f′(3) = 6", v(6, "სამთან")), ("dy = 6 × 0.01 = 0.06", v(6, "ამიტომ")),
          ("3.01² ≈ 9 + 0.06 = 9.06", v(6, "პასუხი")), ("ზუსტად: 9.0601", v(6, "ზუსტი"))]
    d6 = max(8.0, end(6) + 1.0)
    d7 = max(6.0, end(7) + 1.0)
    d8 = max(3.2, end(8) + 1.0)
    d = [d1, d2, d3, d4, d5, d6, d7, d8]
    starts = [sum(d[:i]) for i in range(8)]
    return {
        "d": d, "zoom": zoom, "slope": slope, "diff": diff,
        "c2": [("აიღეთ ნებისმიერი გლუვი მრუდი.", 0.1), ("გაადიდეთ მისი ერთი წერტილი…", z0),
               ("…და ის სწორ ხაზს დაემსგავსება.", v(2, "რაც"))],
        "c3": [("ეს ხაზი მხებია.", 0.0), ("მისი დახრილობა წარმოებულია: f′(x).", v(3, "მისი"))],
        "c4": [("x გავზარდოთ მცირე ნაბიჯით: dx.", 0.2), ("მრუდი Δy-ით მოიმატებს.", v(4, "მრუდი")),
               ("მხები კი dy = f′(x)·dx-ით.", v(4, "მხები")), ("ახლა dx შევამციროთ…", diff["s0"]),
               ("…და სხვაობა კიდევ უფრო სწრაფად ქრება.", v(4, "და სხვაობა"))],
        "ex": ex,
        "hook": ("რა არის დიფერენციალი?", "მათემატიკური ანალიზი", "პატარა იდეა, რომელზეც მთელი ანალიზი დგას."),
        "formula": ("dy = f′(x) · dx", "დიფერენციალი", "ცვლილების წრფივი ნაწილი. რაც უფრო მცირეა ნაბიჯი, მით უფრო ზუსტია."),
        "why": ("მცირე ცვლილებები თითქმის წრფივია", ["ფიზიკა: მოძრაობა მცირე ნაბიჯებით", "ინჟინერია: როგორ ვრცელდება ცდომილება",
                                                  "მანქანური სწავლება: გრადიენტები"]),
        "cta": ("გამოიწერეთ", "მათემატიკა, ერთი იდეა ყოველ ვიდეოში"),
        "title": "რა არის დიფერენციალი?",
        "tracks": [{"path": N[i].rel, "role": "voice", "start": round(starts[i - 1] + LEAD, 3)} for i in range(1, 9)],
    }


def build(T, lang):
    d = [round(x, 2) for x in T["d"]]
    ex = T["ex"]
    spec = {
        "canvas": {"w": 1080, "h": 1920, "fps": 30},
        "style": "minimal_clean",
        "audio": {"seed": 52},
        "meta": {"title": T["title"], "lang": lang,
                 "note": "Calculus explainer. Generated by demos/src/make_differential.py; edit that, not this file."},
        "scenes": [
            {"duration": d[0], "layers": [
                {"type": "headline", "text": T["hook"][0], "kicker": T["hook"][1]},
                {"type": "paragraph", "text": T["hook"][2]},
            ]},
            {"duration": d[1], "transition": "crossfade", "layers": [script(ZOOM, T["zoom"])] + caps(T["c2"], d[1])},
            {"duration": d[2], "transition": "cut", "layers": [script(SLOPE, T["slope"])] + caps(T["c3"], d[2])},
            {"duration": d[3], "transition": "crossfade", "layers": [script(DIFF, T["diff"])] + caps(T["c4"], d[3])},
            {"duration": d[4], "layers": [
                {"type": "headline", "text": T["formula"][0], "kicker": T["formula"][1]},
                {"type": "paragraph", "text": T["formula"][2]},
            ]},
            {"duration": d[5], "layers": [
                line_at(ex[0][0], ex[0][1], 0.2, 76, font="heading", color="text"),
                line_at(ex[1][0], ex[1][1], 0.34, 52),
                line_at(ex[2][0], ex[2][1], 0.42, 52),
                line_at(ex[3][0], ex[3][1], 0.51, 64, font="accent", color="accent"),
                line_at(ex[4][0], ex[4][1], 0.62, 88, font="heading", color="text"),
                line_at(ex[5][0], ex[5][1], 0.71, 50),
            ]},
            {"duration": d[6], "layers": [
                {"type": "headline", "text": T["why"][0]},
                {"type": "bullet_list", "items": T["why"][1]},
            ]},
            {"duration": d[7], "layers": [{"type": "cta", "text": T["cta"][0], "sub": T["cta"][1]}]},
        ],
    }
    if T["tracks"]:
        spec["tracks"] = T["tracks"]
    return spec


for lang, T, name in [("en", english(), "what_is_a_differential.json"), ("ka", georgian(), "what_is_a_differential_ka.json")]:
    out = os.path.join(DEMOS, name)
    with open(out, "w", encoding="utf-8") as fh:
        json.dump(build(T, lang), fh, ensure_ascii=False, indent=1)
    print("wrote", out, f"({sum(T['d']):.1f}s)")
