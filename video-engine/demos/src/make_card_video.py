"""Learning-card short (9:16): one card from knowledge.tae.software in a fixed 4-step rhythm.

    python demos/src/make_card_video.py demos/cards/python_generators_start.json

The template is fixed: background, card geometry, fonts, animation curves, progress bar, "next" button
and sound effects. A video changes only its content file (texts, code, subject accent, voice clips,
highlight cues). Steps:

  1. given + question   only the top block (question + code) is on screen
  2. result             progress segment 2 fills, the result field opens; a short pause after the answer
  3. rule               title, international term, 2-3 sentence explanation; the spoken token lights up
  4. transition         progress fills, the next button is pressed, one-sentence summary

Timing comes from the voice clips (ElevenLabs `with_timestamps` JSON next to each mp3): clips are laid
end to end with the gaps given in the content file, each step starts just before its first clip, and
every highlight and explanation sentence starts on the word that names it.

Safe zones (1080x1920): progress bar at 13.5% from the top, card leaves 18% free on the right for the
TikTok/Shorts action column, and the button's lower edge sits 19% above the bottom edge.
"""
import json, os, re, subprocess, sys

from PIL import ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
DEMOS = os.path.normpath(os.path.join(HERE, ".."))
FONTS = os.path.normpath(os.path.join(DEMOS, "..", "assets", "fonts"))

W, H = 1080, 1920
SUBJECT_ACCENT = {
    "programming": "#3366E0",
    "math": "#E0562B",
    "philosophy": "#7A58D0",
    "music": "#CF3F5E",
    "languages": "#14946A",
    "data-science": "#C98A0C",
}
PAPER, CARD, INK, MUTED = "#F2ECE2", "#FFFFFF", "#2B2825", "#857E74"
CODE_BG, CONSOLE_BG, CONSOLE_INK = "#F6F2EC", "#2B2825", "#F2ECE2"
TRACK = "#E3DBCE"
STR_C, NUM_C = "#1F8456", "#B0601A"

# geometry (px; 1 unit = 1 px at 1080 wide)
PB_Y, PB_X0, PB_X1 = 259, 54, 886
CARD_X0, CARD_X1, CARD_Y0, CARD_Y1 = 54, 886, 302, 1436
IN_X0, IN_X1 = 110, 830
BTN_Y, BTN_H = 1505, 100
FIRA = {"heading": "FiraGO-SemiBold.ttf", "body": "FiraGO-Regular.ttf", "accent": "FiraGO-Medium.ttf", "bold": "FiraGO-Bold.ttf"}
MONO = "consola.ttf"
LH = 1.32          # line height used for layout estimates (checked against renders)
RISE = 26          # px an entering block rises
ENTER = 0.28       # s, fade + rise, ease_out

KEYWORDS = {"def", "while", "for", "in", "if", "else", "elif", "return", "yield", "class", "import", "from",
            "with", "as", "try", "except", "finally", "lambda", "not", "and", "or", "is", "None", "True", "False"}


def font(role, size):
    return ImageFont.truetype(os.path.join(FONTS, FIRA[role]), size)


def wrap(text, role, size, max_w):
    f = font(role, size)
    lines, cur = [], ""
    for word in text.split(" "):
        cand = (cur + " " + word).strip()
        if cur and f.getlength(cand) > max_w:
            lines.append(cur)
            cur = word
        else:
            cur = cand
    if cur:
        lines.append(cur)
    return lines


def tokens(line):
    """Very small Python highlighter: [(text, colour)] runs."""
    runs = []
    for m in re.finditer(r'("[^"]*"|\'[^\']*\'|\b\d+\b|\b[A-Za-z_]\w*\b|\s+|.)', line):
        s = m.group(0)
        if s[0] in "\"'":
            c = STR_C
        elif s.isdigit():
            c = NUM_C
        elif s in KEYWORDS:
            c = "accent"
        else:
            c = INK
        if runs and runs[-1][1] == c:
            runs[-1][0] += s
        else:
            runs.append([s, c])
    return runs


def normalised(mp3):
    """Loudness-normalise a voice clip once (-16 LUFS, peaks under -1.5 dBTP): TTS clips come out
    at whatever level the voice has, and the mix should land near -16 dB mean."""
    wav = mp3[:-4] + ".norm.wav"
    if not os.path.exists(wav) or os.path.getmtime(wav) < os.path.getmtime(mp3):
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", mp3, "-af", "loudnorm=I=-16:TP=-1.5:LRA=9",
                        "-ar", "44100", "-ac", "1", wav], check=True)
    return wav


class Clip:
    def __init__(self, path):
        a = json.load(open(path + ".json", encoding="utf-8"))
        self.text = "".join(a["characters"])
        self.starts = a["character_start_times_seconds"]
        self.end = a["character_end_times_seconds"][-1]

    def at(self, phrase, nth=1):
        i = -1
        for _ in range(nth):
            i = self.text.find(phrase, i + 1)
            if i < 0:
                raise SystemExit(f"phrase {phrase!r} not in clip: {self.text}")
        return self.starts[i]


SCRIPT = r"""
fn rev(t, at) { ease("ease_out", clamp((t - at) / 0.28, 0.0, 1.0)) }
fn vis(t, a, b) { clamp((t - a) / 0.15, 0.0, 1.0) * (1.0 - clamp((t - b) / 0.25, 0.0, 1.0)) }

// progress bar: one segment per step
let n = 4;
let gap = 12.0;
let sw = (P.pb_x1 - P.pb_x0 - gap * (n - 1)) / n;
for i in 0..n {
  let x = P.pb_x0 + i * (sw + gap);
  rrect(x, P.pb_y - 6.0, sw, 12.0, 6.0, P.track);
  let f = if i == 0 { 1.0 } else { ease("ease_out", clamp((t - P.steps[i]) / 0.45, 0.0, 1.0)) };
  if f > 0.0 { rrect(x, P.pb_y - 6.0, max(sw * f, 12.0), 12.0, 6.0, "accent"); }
}

// code panel
rrect(P.panel[0], P.panel[1], P.panel[2], P.panel[3], 24.0, P.code_bg);
font(P.mono);
for h in P.hl {
  let a = vis(t, h.t0, h.t1);
  if a > 0.0 {
    let y = P.code_y0 + h.line * P.code_lh;
    let x0 = P.code_x + text_width(h.pre, P.code_size);
    let w = text_width(h.tok, P.code_size);
    let pop = 1.0 + 0.06 * (1.0 - ease("ease_out", clamp((t - h.t0) / 0.25, 0.0, 1.0)));
    rrect(x0 - 8.0 * pop, y - P.code_lh * 0.5 * pop, w + 16.0 * pop, P.code_lh * pop, 9.0, with_alpha("accent", 0.17 * a));
    rrect(x0 - 8.0, y + P.code_lh * 0.5 - 3.0, w + 16.0, 3.0, 1.5, with_alpha("accent", 0.85 * a));
  }
}
let li = 0;
for runs in P.code {
  let x = P.code_x;
  let y = P.code_y0 + li * P.code_lh;
  for r in runs {
    text(r[0], x, y, P.code_size, r[1], "left");
    x += text_width(r[0], P.code_size);
  }
  li += 1;
}

// result field (step 2), folds away when the rule arrives
let ra = rev(t, P.steps[1]) * (1.0 - clamp((t - P.steps[2]) / 0.25, 0.0, 1.0));
if ra > 0.0 {
  push();
  alpha(ra);
  translate(0.0, 26.0 * (1.0 - rev(t, P.steps[1])));
  font("accent");
  text(P.res_label, P.in_x0, P.res_y, 28, P.muted, "left");
  rrect(P.in_x0, P.res_y + 30.0, P.con_w, P.con_h, 18.0, P.console_bg);
  font(P.mono);
  let oi = 0;
  for o in P.out {
    let y = P.res_y + 30.0 + 36.0 + oi * 44.0;
    for h in P.out_hl {
      if h[2] == oi {
        let a = vis(t, h[0], h[1]);
        if a > 0.0 { rrect(P.in_x0 + 14.0, y - 22.0, P.con_w - 28.0, 44.0, 10.0, with_alpha("accent", 0.55 * a)); }
      }
    }
    text(o, P.in_x0 + 30.0, y, 30, P.console_ink, "left");
    oi += 1;
  }
  font(P.bold);
  let k = rev(t, P.steps[1] + 0.12);
  push();
  translate(P.in_x1, P.res_y + 30.0 + P.con_h * 0.5);
  scale(0.9 + 0.1 * k);
  text(P.answer, 0.0, 0.0, 84, with_alpha("accent", k), "right");
  pop();
  pop();
}

// international term chip (step 3)
let ca = rev(t, P.chip_t);
if ca > 0.0 {
  font("accent");
  let w = text_width(P.term, 30) + 40.0;
  push();
  alpha(ca);
  translate(0.0, 26.0 * (1.0 - ca));
  rrect(P.in_x0, P.chip_y - 25.0, w, 50.0, 25.0, with_alpha("accent", 0.12));
  text(P.term, P.in_x0 + 20.0, P.chip_y, 30, "accent", "left");
  pop();
}

// next button: idle until step 4, then filled and pressed
let act = ease("ease_out", clamp((t - P.steps[3]) / 0.3, 0.0, 1.0));
let pr = 0.0;
if t >= P.press { pr = if t < P.press + 0.08 { (t - P.press) / 0.08 } else { 1.0 - ease("ease_out", clamp((t - P.press - 0.08) / 0.22, 0.0, 1.0)) }; }
let s = 1.0 - 0.05 * pr;
push();
translate((P.btn_x0 + P.btn_x1) / 2.0, P.btn_y);
scale(s);
let bw = P.btn_x1 - P.btn_x0;
rrect(-bw / 2.0, -P.btn_h / 2.0, bw, P.btn_h, P.btn_h / 2.0, mix(with_alpha("accent", 0.12), "accent", act));
font("heading");
text(P.next + "  →", 0.0, 0.0, 40, mix("accent", "#FFFFFF", act), "center");
pop();
"""


def build(content_path):
    C = json.load(open(content_path, encoding="utf-8"))
    accent = SUBJECT_ACCENT[C["subject"]]
    vdir = C["voice"]["dir"]

    # --- timeline from the clips -----------------------------------------------------------------
    clips, starts, steps, cur = {}, {}, {}, 0.0
    for c in C["voice"]["clips"]:
        clip = Clip(os.path.join(DEMOS, vdir, c["name"]))
        st = cur + c["gap"]
        clips[c["name"]], starts[c["name"]] = clip, st
        if c["step"] not in steps:
            steps[c["step"]] = 0.0 if c["step"] == 1 else st - c.get("step_lead", 0.3)
        cur = st + clip.end
    total = round(cur + 0.8, 2)
    step = [steps[i] for i in (1, 2, 3, 4)]
    at = lambda ref: starts[ref[0]] + clips[ref[0]].at(ref[1], ref[2] if len(ref) > 2 else 1)

    # --- layout --------------------------------------------------------------------------------------
    in_w = IN_X1 - IN_X0
    q_lines = wrap(C["question"], "heading", 46, in_w)
    q_y = 352
    code_size, code_lh = 30, 40
    panel_y = q_y + len(q_lines) * 46 * LH + 24
    panel = [IN_X0 - 18, panel_y, in_w + 36, len(C["code"]) * code_lh + 40]
    lower = panel_y + panel[3] + 32
    t_size, b_size = 42, 34
    t_lines = wrap(C["rule"]["title"], "heading", t_size, in_w)
    chip_y = lower + len(t_lines) * t_size * LH + 30
    body_y = chip_y + 42
    body = []
    y = body_y
    for s in C["rule"]["body"]:
        n = len(wrap(s["text"], "body", b_size, in_w))
        body.append((s, y))
        y += n * b_size * LH + 10
    if y > CARD_Y1 - 30:
        print(f"warning: explanation ends at {y:.0f}px, below the card ({CARD_Y1 - 30})", file=sys.stderr)

    # --- highlights ----------------------------------------------------------------------------------
    hl, out_hl = [], []
    for h in C["highlights"]:
        t0 = at(h["at"])
        t1 = t0 + h["dur"]
        for line, tok in h.get("code", []):
            src = C["code"][line]
            i = src.find(tok)
            if i < 0:
                raise SystemExit(f"token {tok!r} not on code line {line}: {src!r}")
            hl.append({"t0": round(t0, 3), "t1": round(t1, 3), "line": line, "pre": src[:i], "tok": tok})
        for oi in h.get("output", []):
            out_hl.append([round(t0, 3), round(t1, 3), oi])

    press = step[3] + 0.35
    P = {
        "steps": [round(s, 3) for s in step], "press": round(press, 3),
        "pb_y": PB_Y, "pb_x0": PB_X0, "pb_x1": PB_X1, "track": TRACK,
        "panel": panel, "code_bg": CODE_BG, "mono": MONO, "bold": FIRA["bold"],
        "code": [tokens(l) for l in C["code"]], "code_x": IN_X0, "code_y0": panel_y + 20 + code_lh / 2,
        "code_lh": code_lh, "code_size": code_size, "hl": hl,
        "res_label": C["result"]["label"], "res_y": lower + 4, "out": C["result"]["output"], "out_hl": out_hl,
        "con_w": in_w * 0.56, "con_h": len(C["result"]["output"]) * 44 + 28, "console_bg": CONSOLE_BG,
        "console_ink": CONSOLE_INK, "answer": C["result"]["answer"], "muted": MUTED,
        "in_x0": IN_X0, "in_x1": IN_X1,
        "term": C["rule"]["term"], "chip_t": round(step[2] + 0.15, 3), "chip_y": chip_y,
        "btn_x0": CARD_X0, "btn_x1": CARD_X1, "btn_y": BTN_Y, "btn_h": BTN_H, "next": C["next"],
    }

    def txt(text, y, size, role, color, t_in, t_out=None, top=True):
        L = {"type": "text", "text": text, "x": IN_X0 / W, "y": round(y / H, 5), "anchor": "top" if top else "center",
             "align": "left", "size": size, "font": role, "color": color, "max_width": round(in_w / W, 4) + 0.002,
             "start": round(max(t_in, 0.0), 3),
             "enter": {"type": "fade", "at": round(max(t_in, 0.0), 3), "duration": ENTER * 0.8}}
        if t_in > 0:
            L["keyframes"] = {"dy": [{"t": round(t_in, 3), "value": RISE}, {"t": round(t_in + ENTER, 3), "value": 0, "easing": "ease_out"}]}
        if t_out is not None:
            L["end"] = round(t_out + 0.25, 3)
            L["exit"] = {"type": "fade", "duration": 0.25}
        return L

    layers = [
        {"type": "shape", "shape": "rect", "x": (CARD_X0 + CARD_X1) / 2 / W, "y": (CARD_Y0 + CARD_Y1) / 2 / H,
         "w": CARD_X1 - CARD_X0, "h": CARD_Y1 - CARD_Y0, "radius": 40, "color": CARD,
         "shadow": {"color": "#5A4630@0.10", "dy": 16, "blur": 36}},
        {"type": "script", "code": SCRIPT.strip("\n").split("\n"), "params": P},
        dict(txt(C["question"], q_y, 46, "heading", INK, 0.0, step[3]), enter="none"),
        txt(C["rule"]["title"], lower, t_size, "heading", INK, step[2]),
    ]
    for s, y in body:
        layers.append(txt(s["text"], y, b_size, "body", INK, at(s["at"])))
    # the summary replaces the question on one line: shrink it until it fits
    s_size = 46
    while s_size > 32 and len(wrap(C["summary"], "heading", s_size, in_w)) > 1:
        s_size -= 2
    layers.append(txt(C["summary"], q_y, s_size, "heading", "accent", step[3] + 0.2))

    # --- audio: voice + template sound effects -------------------------------------------------------
    for n in starts:
        normalised(os.path.join(DEMOS, vdir, n + ".mp3"))
    tracks = [{"path": f"{vdir}/{n}.norm.wav", "role": "voice", "start": round(starts[n], 3)} for n in starts]
    sfx = [("accent", step[1], 0.55)]                       # result opens
    sfx.append(("pop", step[2], 0.45))                      # rule title
    sfx += [("pop", at(s["at"]), 0.35) for s, _ in body]    # each explanation sentence
    sfx.append(("pop", step[3] + 0.2, 0.4))                 # summary
    sfx.append(("click", press, 0.45))                       # next button
    tracks += [{"path": f"media/sfx/{k}.wav", "role": "sfx", "start": round(t, 3), "volume": v} for k, t, v in sfx]

    spec = {
        "canvas": {"w": W, "h": H, "fps": 30},
        "style": {"preset": "minimal_clean", "overrides": {
            "palette": {"bg": PAPER, "bg2": PAPER, "surface": CARD, "text": INK, "muted": MUTED, "accent": accent},
            "fonts": {"heading": [FIRA["heading"]], "body": [FIRA["body"]], "accent": [FIRA["accent"]]},
            "scene_decor": []}},
        "audio": {"synth": False, "volume": 1.0},
        "meta": {"title": C["question"], "note": f"Learning card from {C['source']['site']} ({C['source']['book']}/"
                 f"{C['source']['lesson']}). Generated by demos/src/make_card_video.py from {os.path.relpath(content_path, DEMOS)}."},
        "tracks": tracks,
        "scenes": [{"duration": total, "layers": layers}],
    }
    out = os.path.join(DEMOS, C["id"] + ".json")
    with open(out, "w", encoding="utf-8") as fh:
        json.dump(spec, fh, ensure_ascii=False, indent=1)
    print("wrote", out, f"({total}s; steps at {', '.join(f'{s:.2f}' for s in step)})")


if __name__ == "__main__":
    for p in sys.argv[1:] or [os.path.join(DEMOS, "cards", "python_generators_start.json")]:
        build(os.path.abspath(p))
