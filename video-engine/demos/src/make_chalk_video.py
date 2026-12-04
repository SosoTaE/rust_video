"""Chalkboard learning-card template: a lesson written by hand in chalk, in step with the voice-over.

    python demos/src/make_chalk_video.py [demos/chalk/<card>.json ...]

The board, the chalk font, the grain, the colours, the progress marks and the sounds are fixed here;
a content file only says what to write where, when (as phrases of the voice clips) and which chalk
marks to make. It follows the same 4-step rhythm as make_card_video.py (given + question, result,
rule, next) and writes demos/<id>.json.

Content file (see demos/chalk/power_rule.json):

- `board`: lines of chalk. `math` is the text, with `^3` / `^{n-1}` for superscripts, `->` for a
  drawn arrow and `|` to split a line into separately addressable pieces (so one piece can be
  erased). `x` is a pixel position or "<id>.<text>" (start at that text of another line), `base`
  is the baseline in px. Writing starts at the phrase `at` and ends at the phrase `until`, or after
  `dur` seconds.
- `marks`: chalk marks on board text, addressed as [line id, text on that line]:
  circle, underline, strike, box (on .. to), arrow (from .. to), erase, press (the "next" tap).

Needs demos/media/chalk/* from make_chalk_assets.py and the voice clips with their timestamp JSON.
"""
import json
import math
import os
import random
import subprocess
import sys

from PIL import ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
DEMOS = os.path.normpath(os.path.join(HERE, ".."))
FONTS = os.path.normpath(os.path.join(DEMOS, "..", "assets", "fonts"))
sys.path.insert(0, HERE)
from make_card_video import Clip, normalised  # noqa: E402  (shared voice helpers)

W, H = 1080, 1920
CHALK = {"white": "#F2F1EA", "yellow": "#F4DC7C", "pink": "#F2A7A2", "blue": "#A3D2F2"}
FONT = "Caveat-Bold.ttf"
BASE_K = 0.325     # baseline sits this many sizes below a text layer's centre (Caveat, measured)
SUP_K = 0.58       # superscript size
SUP_RISE = 0.42    # superscript baseline rise, in sizes of the line
SUP_GAP = 0.06     # space before a superscript, in sizes of the line
STROKE = 7         # chalk mark width, px
PROGRESS = (300, 780, 250)   # x0, x1, y of the four progress dashes (12-13 % from the top)

_fonts = {}


def adv(text, size):
    """Advance width in px; the engine lays text out with the same advances (checked by render)."""
    k = round(size * 4) / 4
    if k not in _fonts:
        _fonts[k] = ImageFont.truetype(os.path.join(FONTS, FONT), k)
    return _fonts[k].getlength(text)


def parse(math_s):
    """'x^n -> n·x^{n−1}' -> runs [(kind, text)], kind in text/sup/arrow/split."""
    runs, cur, i = [], "", 0
    while i < len(math_s):
        c = math_s[i]
        if c == "^":
            if cur:
                runs.append(("text", cur))
                cur = ""
            if math_s[i + 1] == "{":
                j = math_s.index("}", i)
                runs.append(("sup", math_s[i + 2:j]))
                i = j + 1
            else:
                runs.append(("sup", math_s[i + 1]))
                i += 2
            continue
        if math_s.startswith("->", i):
            if cur:
                runs.append(("text", cur))
                cur = ""
            runs.append(("arrow", "→"))
            i += 2
            continue
        if c == "|":
            if cur:
                runs.append(("text", cur))
                cur = ""
            i += 1
            continue
        cur += c
        i += 1
    if cur:
        runs.append(("text", cur))
    return runs


class Line:
    """One board line laid out into pieces, with a box for every character."""

    def __init__(self, spec, x):
        self.spec, self.id = spec, spec["id"]
        size, base = spec["size"], spec["base"]
        self.pieces, self.chars = [], []   # pieces: dict(kind, text, x, w, size, base)
        for kind, text in parse(spec["math"]):
            if kind == "arrow":
                w = 0.85 * size
                self.pieces.append(dict(kind=kind, text=text, x=x, w=w, size=size, base=base))
                self.chars.append((text, x + 0.12 * size, x + 0.72 * size, base, size))
                x += w
                continue
            s = size * SUP_K if kind == "sup" else size
            if kind == "sup":
                x += SUP_GAP * size   # Caveat leans right: keep the exponent clear of its base
            b = base - SUP_RISE * size if kind == "sup" else base
            lead = len(text) - len(text.lstrip(" "))
            x += adv(" " * lead, s)
            body = text.strip(" ")
            if body:
                self.pieces.append(dict(kind=kind, text=body, x=x, w=adv(body, s), size=s, base=b))
            for k, ch in enumerate(body):
                if ch == " ":
                    continue
                x0 = x + adv(body[:k], s)
                self.chars.append((ch, x0, x0 + adv(ch, s), b, s))
            x += adv(body, s) + adv(" " * (len(text) - lead - len(body)), s)
        self.flat = "".join(c[0] for c in self.chars)
        self.x1 = x

    def find(self, sub, nth=1):
        """Bounding box (x0, top, x1, bottom) and pieces of `sub` (spaces in `sub` are ignored)."""
        key = sub.replace(" ", "")
        i = -1
        for _ in range(nth):
            i = self.flat.find(key, i + 1)
            if i < 0:
                raise SystemExit(f"{self.id}: {sub!r} not in {self.flat!r}")
        cs = self.chars[i:i + len(key)]
        x0, x1 = cs[0][1], cs[-1][2]
        top = min(b - 0.62 * s for _, _, _, b, s in cs)
        bot = max(b + 0.08 * s for _, _, _, b, s in cs)
        return (x0, top, x1, bot), (cs[0][1], cs[-1][2])


def wobble(points, rng, amp=1.6, step=34):
    """Resample a polyline every ~step px and push the points sideways a little: a hand-drawn line."""
    out = []
    for (ax, ay), (bx, by) in zip(points, points[1:]):
        n = max(1, int(math.hypot(bx - ax, by - ay) / step))
        nx, ny = -(by - ay), bx - ax
        ln = math.hypot(nx, ny) or 1
        for k in range(n):
            f = k / n
            d = rng.uniform(-amp, amp)
            out.append((ax + (bx - ax) * f + nx / ln * d, ay + (by - ay) * f + ny / ln * d))
    out.append(points[-1])
    return out


def path(points, color, at, dur, width=STROKE, arrow=None, smooth=True):
    L = {"type": "path", "coords": "canvas", "points": [[round(x / W, 5), round(y / H, 5)] for x, y in points],
         "stroke": CHALK.get(color, color), "stroke_width": width, "smooth": smooth, "draw_on": True,
         "enter": {"type": "draw", "at": round(at, 3), "duration": round(dur, 3), "easing": "ease_in_out"}}
    if arrow:
        L["arrow"] = arrow
    return L


def ellipse_pts(box, rng, pad=16, turns=1.12):
    x0, y0, x1, y1 = box
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    rx, ry = (x1 - x0) / 2 + pad, (y1 - y0) / 2 + pad
    a0 = math.radians(rng.uniform(150, 210))
    n = 28
    pts = []
    for k in range(n + 1):
        f = k / n
        a = a0 - f * turns * 2 * math.pi           # clockwise on screen
        r = 1 + 0.06 * f + rng.uniform(-0.015, 0.015)  # spirals out a little, as a hand does
        pts.append((cx + rx * r * math.cos(a), cy + ry * r * math.sin(a)))
    return pts


def build(content_path):
    C = json.load(open(content_path, encoding="utf-8"))
    rng = random.Random(C["id"])
    vdir = C["voice"]["dir"]

    # --- timeline from the clips (same rules as the card template) -----------------------------------
    clips, starts, steps, cur = {}, {}, {}, 0.0
    for c in C["voice"]["clips"]:
        clip = Clip(os.path.join(DEMOS, vdir, c["name"]))
        st = cur + c["gap"]
        clips[c["name"]], starts[c["name"]] = clip, st
        if c["step"] not in steps:
            steps[c["step"]] = 0.0 if c["step"] == 1 else st - c.get("step_lead", 0.3)
        cur = st + clip.end
    total = round(cur + 1.0, 2)
    step = [steps[i] for i in (1, 2, 3, 4)]
    at = lambda ref: starts[ref[0]] + clips[ref[0]].at(ref[1], ref[2] if len(ref) > 2 else 1)

    # --- lay out the board lines ---------------------------------------------------------------------
    lines = {}
    for b in C["board"]:
        x = b["x"]
        if isinstance(x, str):
            lid, sub = x.split(".", 1)
            x = lines[lid].find(sub)[1][0]
        ln = Line(b, x)
        if ln.x1 > 900:
            print(f"warning: line {ln.id} ends at x={ln.x1:.0f}, under the app buttons (keep it left of 900)", file=sys.stderr)
        lines[b["id"]] = ln

    chalk, sfx = [], []

    # progress: four faint dashes, each one drawn over in chalk when its step starts
    x0, x1, py = PROGRESS
    seg = (x1 - x0 - 3 * 22) / 4
    for i in range(4):
        a = x0 + i * (seg + 22)
        pts = wobble([(a, py + 2), (a + seg, py - 2)], rng, amp=1.2)
        ghost = path(pts, "white", 0, 0.01)
        ghost.update(opacity=0.2, draw_on=False)
        del ghost["enter"]
        chalk.append(ghost)
        chalk.append(path(pts, "white", step[i] + 0.05, 0.4, width=9))

    if C.get("header"):
        chalk.append({"type": "text", "text": C["header"], "font": FONT, "size": 50, "color": CHALK["white"],
                      "opacity": 0.5, "x": 96 / W, "y": round((340 - BASE_K * 50) / H, 5), "align": "left",
                      "max_width": 0.9})

    # --- writing -------------------------------------------------------------------------------------
    erased = {}   # (line id, piece index) -> time it is wiped
    for m in C["marks"]:
        if m["kind"] == "erase":
            ln = lines[m["on"][0]]
            bx = ln.find(m["on"][1])[0]
            pi = next(k for k, p in enumerate(ln.pieces) if p["x"] <= bx[0] + 1 and p["x"] + p["w"] >= bx[2] - 1)
            erased[(ln.id, pi)] = at(m["at"]) - m.get("lead", 0.4)

    writes = []
    for b in C["board"]:
        ln = lines[b["id"]]
        t0 = at(b["at"])
        t1 = at(b["until"]) - 0.08 if "until" in b else t0 + b.get("dur", ln.x1 / 700)
        t1 = max(t1, t0 + 0.3)
        total_w = sum(p["w"] for p in ln.pieces)
        t = t0
        color = CHALK[b.get("color", "white")]
        for k, p in enumerate(ln.pieces):
            d = (t1 - t0) * p["w"] / total_w
            if p["kind"] == "arrow":
                y = p["base"] - 0.3 * p["size"]
                pts = wobble([(p["x"] + 0.12 * p["size"], y), (p["x"] + 0.72 * p["size"], y - 2)], rng, amp=1)
                chalk.append(path(pts, b.get("color", "white"), t, d, width=STROKE + 1, arrow=22))
            else:
                L = {"type": "text", "text": p["text"], "font": FONT, "size": round(p["size"], 2), "color": color,
                     "x": round(p["x"] / W, 5), "y": round((p["base"] - BASE_K * p["size"]) / H, 5),
                     "align": "left", "max_width": 0.95, "opacity": 0.94,
                     "enter": {"type": "write", "at": round(t, 3), "duration": round(d, 3)}}
                if (ln.id, k) in erased:
                    te = erased[(ln.id, k)]
                    L["keyframes"] = {"opacity": [{"t": round(te, 3), "value": 0.94},
                                                  {"t": round(te + 0.35, 3), "value": 0, "easing": "ease_in"}]}
                chalk.append(L)
            t += d
        writes.append((t0, t1 - t0))

    # --- marks ---------------------------------------------------------------------------------------
    smudges = []
    for m in C["marks"]:
        t = at(m["at"]) + m.get("delay", 0.0)
        d = m.get("dur", 0.5)
        col = m.get("color", "white")
        kind = m["kind"]
        if kind == "erase":
            ln = lines[m["on"][0]]
            x0_, y0_, x1_, y1_ = ln.find(m["on"][1])[0]
            te = t - m.get("lead", 0.4)
            r = max(x1_ - x0_, y1_ - y0_) * 0.9
            smudges.append({"type": "shape", "shape": "circle", "soft": True, "r": round(r, 1), "color": "#D8E0DA",
                            "x": round((x0_ + x1_) / 2 / W, 5), "y": round((y0_ + y1_) / 2 / H, 5),
                            "opacity": 0, "keyframes": {"opacity": [{"t": round(te, 3), "value": 0},
                                                                     {"t": round(te + 0.35, 3), "value": 0.13}]}})
            sfx.append(("chalk/swipe", te, 0.6))
            continue
        ln = lines[m["on"][0]] if "on" in m else lines[m["from"][0]]
        if kind in ("circle", "press"):
            box = ln.find(m["on"][1])[0]
            pad = max(18, 0.3 * (box[3] - box[1])) if kind == "circle" else 22
            chalk.append(path(ellipse_pts(box, rng, pad=pad), col, t, d))
            sfx.append(("chalk/tap", t, 0.5))
            if kind == "press":
                sfx.append(("sfx/click", t + d, 0.45))
                sfx.append(("chalk/tap", t + d, 0.8))
        elif kind == "underline":
            x0_, _, x1_, _ = ln.find(m["on"][1])[0]
            y = ln.spec["base"] + 0.17 * ln.spec["size"]
            chalk.append(path(wobble([(x0_ - 10, y + 3), (x1_ + 12, y - 4)], rng), col, t, d))
            sfx.append(("chalk/tap", t, 0.35))
        elif kind == "strike":
            x0_, y0_, x1_, y1_ = ln.find(m["on"][1])[0]
            ym = (y0_ + y1_) / 2 + 4
            pts = wobble([(x0_ - 8, ym - 6), (x1_ + 10, ym - 12), (x1_ - 20, ym + 6), (x0_ + 10, ym + 10)], rng, amp=2.5)
            chalk.append(path(pts, col, t, d))
            sfx.append(("chalk/scratch", t, 0.3))
        elif kind == "box":
            a = ln.find(m["on"][1])[0]
            bb = lines[m["to"][0]].find(m["to"][1])[0]
            x0_, y0_ = min(a[0], bb[0]) - 22, min(a[1], bb[1]) - 22
            x1_, y1_ = max(a[2], bb[2]) + 24, max(a[3], bb[3]) + 26
            pts = wobble([(x0_ + 30, y0_ - 2), (x1_, y0_ + 2), (x1_ + 3, y1_), (x0_, y1_ + 2), (x0_ - 2, y0_ - 6),
                          (x0_ + 60, y0_ - 4)], rng, amp=2)
            chalk.append(path(pts, col, t, d, smooth=False))
            sfx.append(("chalk/tap", t, 0.4))
        elif kind == "arrow":
            fa = ln.find(m["from"][1])[0]
            tb = lines[m["to"][0]].find(m["to"][1], 2 if m["from"] == m["to"] else 1)[0]
            sx, sy = (fa[0] + fa[2]) / 2, fa[1] - 10
            ex, ey = (tb[0] + tb[2]) / 2, tb[1] - 12
            cx, cy = (sx + ex) / 2, min(sy, ey) - 95
            pts = [((1 - f) ** 2 * sx + 2 * (1 - f) * f * cx + f * f * ex,
                    (1 - f) ** 2 * sy + 2 * (1 - f) * f * cy + f * f * ey) for f in [k / 16 for k in range(17)]]
            chalk.append(path(pts, col, t, d, arrow=24))
            sfx.append(("chalk/tap", t, 0.35))

    # --- audio ---------------------------------------------------------------------------------------
    for n in starts:
        normalised(os.path.join(DEMOS, vdir, n + ".mp3"))
    tracks = [{"path": f"{vdir}/{n}.norm.wav", "role": "voice", "start": round(starts[n], 3)} for n in starts]
    for i, (t0, d) in enumerate(writes):   # chalk on slate while a line is being written
        tracks.append({"path": "media/chalk/scratch.wav", "role": "sfx", "start": round(t0, 3),
                       "trim": round((i * 0.37) % 0.6, 2), "duration": round(d, 3), "loop": True,
                       "volume": 0.16, "fade_in": 0.04, "fade_out": 0.08})
    sfx.append(("sfx/accent", step[1] + 0.1, 0.4))   # the result
    tracks += [{"path": f"media/{k}.wav", "role": "sfx", "start": round(t, 3), "volume": v} for k, t, v in sfx]

    layers = [
        {"type": "image", "path": "media/chalk/board.png", "x": 0.5, "y": 0.5, "w": W, "h": H},
        *smudges,
        {"type": "group", "layers": chalk, "mask_mode": "luma",
         "mask": [{"type": "image", "path": "media/chalk/grain.png", "x": 0.5, "y": 0.5, "w": W, "h": H}]},
    ]
    spec = {
        "canvas": {"w": W, "h": H, "fps": 30},
        "style": {"preset": "minimal_clean", "overrides": {"scene_decor": []}},
        "audio": {"synth": False, "volume": 1.0},
        "meta": {"title": C["title"], "note": f"Chalkboard card after {C['source']['site']} ({C['source']['book']}/"
                 f"{C['source']['lesson']}); {C['source']['original']}. Generated by demos/src/make_chalk_video.py "
                 f"from {os.path.relpath(content_path, DEMOS)}."},
        "tracks": tracks,
        "scenes": [{"duration": total, "layers": layers}],
    }
    out = os.path.join(DEMOS, C["id"] + ".json")
    with open(out, "w", encoding="utf-8") as fh:
        json.dump(spec, fh, ensure_ascii=False, indent=1)
    print("wrote", out, f"({total}s; steps at {', '.join(f'{s:.2f}' for s in step)})")


if __name__ == "__main__":
    for p in sys.argv[1:] or [os.path.join(DEMOS, "chalk", "power_rule.json")]:
        build(os.path.abspath(p))
