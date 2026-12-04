"""Chalkboard template assets: the board texture, the chalk-grain mask and the chalk sounds.

    python demos/src/make_chalk_assets.py

Writes demos/media/chalk/{board.png, grain.png, tap.wav, scratch.wav, swipe.wav}. Everything is
seeded, so the files come out the same on every run.

- board.png  1080x1920: a green slate with old eraser smudges, a wooden frame and a chalk tray.
- grain.png  1080x1920 greyscale: used as a luma mask over everything written in chalk. White keeps
  the chalk, the dark specks and horizontal drag streaks punch holes in it, which is what makes a
  smooth font read as chalk on slate.
"""
import math
import os
import subprocess

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "media", "chalk")
W, H = 1080, 1920

# Layout shared with make_chalk_video.py.
FRAME = 30          # wood border on the left, right and top
TRAY_Y = 1660       # top of the chalk tray ledge
TRAY_H = 46
SLATE = (39, 66, 55)


def smooth_noise(rng, w, h, scale):
    """Value noise: random grid of size w/scale x h/scale, upsampled with bicubic filtering."""
    gw, gh = max(2, int(w / scale)), max(2, int(h / scale))
    g = rng.random((gh, gw)).astype(np.float32)
    im = Image.fromarray((g * 255).astype(np.uint8), "L").resize((w, h), Image.BICUBIC)
    return np.asarray(im, np.float32) / 255.0


def board(rng):
    # Slate: base colour, two octaves of mottling, a little fine dust.
    m = 0.6 * smooth_noise(rng, W, H, 260) + 0.4 * smooth_noise(rng, W, H, 70)
    fine = rng.normal(0, 1, (H, W)).astype(np.float32)
    shade = 1.0 + (m - 0.5) * 0.16 + fine * 0.012
    img = np.zeros((H, W, 3), np.float32)
    for c in range(3):
        img[..., c] = SLATE[c] * shade

    # Old eraser smudges: wide, faint, blurred arcs of chalk residue.
    smudge = Image.new("L", (W, H), 0)
    d = ImageDraw.Draw(smudge)
    for _ in range(26):
        cx, cy = rng.uniform(-100, W + 100), rng.uniform(150, TRAY_Y - 60)
        r = rng.uniform(120, 420)
        a0 = rng.uniform(0, 360)
        d.arc([cx - r, cy - r * 0.55, cx + r, cy + r * 0.55], a0, a0 + rng.uniform(60, 170),
              fill=int(rng.uniform(40, 110)), width=int(rng.uniform(40, 110)))
    for _ in range(10):  # horizontal wipe bands
        y = rng.uniform(200, TRAY_Y - 100)
        x0 = rng.uniform(-200, W * 0.5)
        d.rectangle([x0, y, x0 + rng.uniform(300, 900), y + rng.uniform(50, 120)], fill=int(rng.uniform(25, 60)))
    smudge = smudge.filter(ImageFilter.GaussianBlur(38))
    s = np.asarray(smudge, np.float32) / 255.0
    s *= 0.55 + 0.45 * smooth_noise(rng, W, H, 30)  # streaky residue, not a flat haze
    residue = np.array([150, 170, 160], np.float32)
    img = img * (1 - s[..., None] * 0.4) + residue * (s[..., None] * 0.4)

    # Soft vignette so the middle reads brighter.
    yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
    v = ((xx - W / 2) / (W * 0.75)) ** 2 + ((yy - H * 0.45) / (H * 0.7)) ** 2
    img *= (1.0 - 0.35 * np.clip(v, 0, 1))[..., None]

    # Wooden frame (left, right, top) and the area under the tray.
    wood = wood_texture(rng, W, H)
    mask = np.zeros((H, W), bool)
    mask[:, :FRAME] = True
    mask[:, W - FRAME:] = True
    mask[:FRAME, :] = True
    mask[TRAY_Y:, :] = True
    img[mask] = wood[mask]
    # Inner bevel shadow along the frame edges.
    edge = np.zeros((H, W), np.float32)
    edge[:, FRAME:FRAME + 14] = np.linspace(1, 0, 14)[None, :]
    edge[:, W - FRAME - 14:W - FRAME] = np.maximum(edge[:, W - FRAME - 14:W - FRAME], np.linspace(0, 1, 14)[None, :])
    edge[FRAME:FRAME + 14, :] = np.maximum(edge[FRAME:FRAME + 14, :], np.linspace(1, 0, 14)[:, None])
    edge[TRAY_Y - 18:TRAY_Y, :] = np.maximum(edge[TRAY_Y - 18:TRAY_Y, :], np.linspace(0, 1, 18)[:, None])
    edge[mask] = 0
    img *= (1 - 0.45 * edge)[..., None]

    # Tray ledge: lighter wood strip with a highlight on top and a shadow below.
    ty0, ty1 = TRAY_Y, TRAY_Y + TRAY_H
    img[ty0:ty1, :] = wood[ty0:ty1, :] * 1.25
    img[ty0:ty0 + 4, :] *= 1.25
    sh = np.linspace(0.5, 1.0, 40)[:, None, None]
    img[ty1:ty1 + 40, :] *= sh
    # Wall below the tray, darker.
    img[ty1 + 40:, :] *= 0.62

    out = Image.fromarray(np.clip(img, 0, 255).astype(np.uint8), "RGB")
    d = ImageDraw.Draw(out)
    # Chalk sticks and a felt eraser on the tray.
    for x, ln, col in [(170, 118, (238, 236, 228)), (330, 70, (236, 226, 170)), (420, 52, (238, 236, 228))]:
        d.rounded_rectangle([x, ty0 - 15, x + ln, ty0 + 1], radius=7, fill=col)
        d.rounded_rectangle([x, ty0 - 15, x + ln, ty0 - 10], radius=4, fill=tuple(min(255, c + 12) for c in col))
    ex = 640
    d.rounded_rectangle([ex, ty0 - 44, ex + 210, ty0 + 2], radius=8, fill=(70, 60, 52))      # felt
    d.rounded_rectangle([ex, ty0 - 44, ex + 210, ty0 - 22], radius=8, fill=(150, 112, 70))   # wooden back
    d.rectangle([ex + 4, ty0 - 8, ex + 206, ty0 + 2], fill=(205, 205, 196))                  # chalky felt edge
    return out


def wood_texture(rng, w, h):
    y = np.arange(h, dtype=np.float32)[:, None]
    x = np.arange(w, dtype=np.float32)[None, :]
    warp = smooth_noise(rng, w, h, 140) * 40
    rings = np.sin((x * 0.02 + y * 0.004 + warp) * 2.6) * 0.5 + 0.5
    fine = smooth_noise(rng, w, h, 6)
    t = 0.75 + 0.18 * rings + 0.1 * fine
    base = np.array([112, 74, 44], np.float32)
    return base[None, None, :] * t[..., None]


def grain(rng):
    """Luma mask for chalk: mostly white, with dark specks and horizontal drag streaks."""
    speck = rng.random((H, W)).astype(np.float32)
    holes = (speck < 0.16).astype(np.float32)               # 16 % of single pixels drop out
    clumps = smooth_noise(rng, W, H, 2.2)
    holes = np.maximum(holes * 0.85, np.clip((clumps - 0.72) * 4.0, 0, 1))
    # Drag streaks: noise stretched horizontally, as chalk skips over the slate's grain.
    streak = np.asarray(Image.fromarray((rng.random((H // 2, W // 24)) * 255).astype(np.uint8), "L")
                        .resize((W, H), Image.BILINEAR), np.float32) / 255.0
    holes = np.maximum(holes, np.clip((streak - 0.78) * 3.0, 0, 1) * 0.8)
    keep = 1.0 - holes * 0.9
    # Overall pressure varies slowly so long strokes are not uniformly bright.
    keep *= 0.82 + 0.18 * smooth_noise(rng, W, H, 90)
    return Image.fromarray(np.clip(keep * 255, 0, 255).astype(np.uint8), "L").filter(ImageFilter.GaussianBlur(0.45))


def sounds():
    """Chalk sounds made with ffmpeg: a tap, a writing scratch, an eraser swipe."""
    def run(expr, path, dur, filt):
        subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", f"{expr}:d={dur}",
                        "-af", filt, "-ar", "44100", "-ac", "1", path], check=True)
    # Tap: a short click of filtered noise, like chalk touching the board.
    run("anoisesrc=c=pink:r=44100:a=0.9:seed=3", os.path.join(OUT, "tap.wav"), 0.09,
        "highpass=f=900,lowpass=f=6000,afade=t=in:d=0.002,afade=t=out:st=0.012:d=0.075,volume=1.4")
    # Scratch: band-passed noise with a fast irregular tremolo (the stick skipping), 1.2 s.
    run("anoisesrc=c=white:r=44100:a=0.6:seed=5", os.path.join(OUT, "scratch.wav"), 1.2,
        "bandpass=f=3200:width_type=o:w=1.6,tremolo=f=23:d=0.75,tremolo=f=7:d=0.4,"
        "afade=t=in:d=0.05,afade=t=out:st=1.0:d=0.2,volume=0.9")
    # Swipe: low, soft felt rub for the eraser.
    run("anoisesrc=c=brown:r=44100:a=0.8:seed=9", os.path.join(OUT, "swipe.wav"), 0.7,
        "highpass=f=200,lowpass=f=2200,afade=t=in:d=0.15,afade=t=out:st=0.35:d=0.35,volume=1.2")


def main():
    os.makedirs(OUT, exist_ok=True)
    rng = np.random.default_rng(1915)
    board(rng).save(os.path.join(OUT, "board.png"), optimize=True)
    grain(rng).save(os.path.join(OUT, "grain.png"), optimize=True)
    sounds()
    print("wrote", os.path.normpath(OUT))


if __name__ == "__main__":
    main()
