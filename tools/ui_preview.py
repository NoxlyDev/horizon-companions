"""Paints what the UI test recorded, to check the layout without the game.

Usage: UI_DUMP=dir cargo test --lib   (in mod/)
       ui_preview.py dir out.png
Portraits are placeholder boxes; the font only approximates the game's.
"""
import sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

K, W, H = 3, 427, 240
font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 8 * K - 3)

def advance(c):
    return {**dict.fromkeys("i.!',|", 2), "l": 3, "t": 4, "I": 4, " ": 4, "f": 5, "k": 5}.get(c, 6)

def paint(path):
    img = Image.new("RGB", (W * K, H * K), (108, 140, 100))
    draw = ImageDraw.Draw(img, "RGBA")
    for line in path.read_text().splitlines():
        op, value, nums, *text = line.split("\t")
        n = [float(v) * K for v in nums.split()]
        if op == "entity":
            box = [n[0] + K, n[1] + K, n[2] - K, n[3] - K]
            draw.rounded_rectangle(box, 3 * K, fill=(120, 130, 145, 255))
            if n[2] - n[0] > 60 * K:
                draw.text((n[0] + 32 * K, n[1] + 36 * K), "model", font=font, fill="white")
            continue
        c = int(value)
        rgba = (c >> 16 & 255, c >> 8 & 255, c & 255, c >> 24)
        if op == "fill":
            if n[2] > 0 and n[3] > 0:
                draw.rectangle([n[0], n[1], n[0] + n[2] - 1, n[1] + n[3] - 1], fill=rgba)
        elif op == "quad":
            draw.polygon(list(zip(n[::2], n[1::2])), fill=rgba)
        else:
            x = n[0]
            for ch in text[0]:
                draw.text((x, n[1] - K), ch, font=font, fill=rgba)
                x += advance(ch) * K
    return img

names = sys.argv[3:] or ["hud", "info", "stats", "drag", "rename", "empty"]
sheet = Image.new("RGB", (W * K * 2, H * K * ((len(names) + 1) // 2)))
for i, name in enumerate(names):
    sheet.paste(paint(Path(sys.argv[1]) / f"{name}.txt"), (i % 2 * W * K, i // 2 * H * K))
sheet.save(sys.argv[2])
