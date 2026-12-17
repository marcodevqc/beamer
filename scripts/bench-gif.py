#!/usr/bin/env python3
"""Animate a scripts/bench result as a race: docs/images/benchmark.gif.

    scripts/bench > bench.out 2>&1
    python3 scripts/bench-gif.py bench.out [disk label]

Each bar fills at that tool's measured average rate, played at SPEED x real time.
Needs Pillow, ffmpeg, and the desktop app's node_modules (for the Geist fonts).
"""
import math
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs/images/benchmark.gif"
FONTS = ROOT / "apps/desktop/node_modules/@fontsource-variable"
W, H, FPS, SPEED, HOLD = 1000, 470, 15, 5, 4.0


def oklch(l, c, h):
    """The app's tokens are OKLCH; convert to 8-bit sRGB."""
    a, b = c * math.cos(math.radians(h)), c * math.sin(math.radians(h))
    l_, m_, s_ = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3, (l - 0.1055613458 * a - 0.0638541728 * b) ** 3, (l - 0.0894841775 * a - 1.2914855480 * b) ** 3
    lin = (4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
           -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
           -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_)
    enc = lambda x: 12.92 * x if x <= 0.0031308 else 1.055 * x ** (1 / 2.4) - 0.055
    return tuple(round(255 * min(1, max(0, enc(x)))) for x in lin)


# Same values as apps/desktop/src/tokens.css.
PAPER, PAPER3 = oklch(.09, .008, 75), oklch(.065, .007, 75)
INK, INK2, MUTED, MUTED2 = oklch(.94, .010, 80), oklch(.84, .011, 80), oklch(.68, .012, 80), oklch(.50, .010, 80)
RULE, ACCENT = oklch(.25, .010, 78), oklch(.72, .17, 45)


def font(name, size, weight):
    f = ImageFont.truetype(str(FONTS / name / f"files/{name}-latin-wght-normal.woff2"), size)
    f.set_variation_by_axes([weight])
    return f


def parse(text):
    head = re.search(r"^(\d+) GB, (.+?), disk:", text, re.M)
    rows = re.findall(r"^(\w+)\s+[\d.]+ s\s+([\d.]+) s\s+([\d.]+)\s.*\bok$", text, re.M)
    assert head and rows, "no finished bench table in the input"
    return int(head[1]), head[2], [(t, float(s), float(g)) for t, s, g in rows]


def main():
    size_gb, where, rows = parse(Path(sys.argv[1]).read_text())
    disk = sys.argv[2] if len(sys.argv) > 2 else ""
    title, label, mono, small = font("geist", 34, 500), font("geist", 22, 500), font("geist-mono", 18, 400), font("geist-mono", 15, 400)
    longest = max(s for _, s, _ in rows)
    frames = math.ceil(longest / SPEED * FPS) + 1
    x0, x1, top, gap = 48, W - 48, 150, 62
    tmp = Path(tempfile.mkdtemp())
    for i in range(frames):
        real = min(i * SPEED / FPS, longest)
        im = Image.new("RGB", (W, H), PAPER)
        d = ImageDraw.Draw(im)
        d.text((x0, 40), f"Transferring {size_gb} GB", font=title, fill=INK)
        d.text((x0, 92), f"{where}{', ' + disk if disk else ''}".upper(), font=small, fill=MUTED)
        clock = f"{real:5.1f} s"
        d.text((x1, 44), clock, font=font("geist-mono", 34, 400), fill=INK, anchor="ra")
        d.text((x1, 92), f"{SPEED}x SPEED", font=small, fill=MUTED, anchor="ra")
        for n, (tool, secs, gbps) in enumerate(rows):
            y = top + n * gap
            done = real >= secs
            lead = tool == "beamer"
            d.text((x0, y), tool, font=label, fill=INK if lead else INK2)
            if done:
                d.text((x1, y + 4), f"{secs:.1f} s   {gbps:.2f} Gbit/s", font=mono, fill=ACCENT if lead else INK2, anchor="ra")
            else:
                d.text((x1, y + 4), f"{size_gb * real / secs:4.1f} GB", font=mono, fill=MUTED, anchor="ra")
            by = y + 34
            d.rectangle((x0, by, x1, by + 10), fill=PAPER3, outline=RULE)
            w = (x1 - x0) * min(1, real / secs)
            if w >= 1:
                d.rectangle((x0, by, x0 + w, by + 10), fill=ACCENT if lead else MUTED2)
        d.line((x0, H - 62, x1, H - 62), fill=RULE)
        d.text((x0, H - 46), "scripts/bench. Transfer time once the sender is ready; bars fill at each tool's average rate.", font=small, fill=MUTED)
        im.save(tmp / f"{i:04d}.png")
    last = tmp / f"{frames - 1:04d}.png"
    for k in range(int(HOLD * FPS)):
        shutil.copy(last, tmp / f"{frames + k:04d}.png")
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-framerate", str(FPS), "-i", str(tmp / "%04d.png"),
                    "-vf", "split[a][b];[a]palettegen=max_colors=64:stats_mode=full[p];[b][p]paletteuse=dither=none",
                    "-loop", "0", str(OUT)], check=True)
    shutil.rmtree(tmp)
    print(f"{OUT} ({OUT.stat().st_size // 1024} KB, {frames / FPS:.1f} s + {HOLD:.0f} s hold)")


if __name__ == "__main__":
    main()
