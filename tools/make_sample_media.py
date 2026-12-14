"""Generate a fake frontend media folder for testing FEMO.

Covers the awkward cases real scraped folders contain:
large JPG covers, PNG screenshots, transparent PNG marquees, already-small art,
a WebP, a palette PNG, a JPEG saved with a .png extension, a corrupt file,
an animated GIF, a macOS "._" metadata file, a nested subfolder and a non-image.

Usage: python3 make_sample_media.py <output_folder> [count_per_type]
"""
import os
import random
import sys

from PIL import Image, ImageDraw, ImageFilter


def art(w, h, mode="RGB", seed=0):
    rnd = random.Random(seed)
    img = Image.new("RGB", (w, h))
    d = ImageDraw.Draw(img)
    for y in range(0, h, 4):
        c = (rnd.randint(0, 255), (y * 255) // h, rnd.randint(0, 255))
        d.rectangle([0, y, w, y + 4], fill=c)
    for _ in range(40):
        x, y = rnd.randint(0, w), rnd.randint(0, h)
        r = rnd.randint(10, w // 4)
        d.ellipse([x - r, y - r, x + r, y + r], fill=tuple(rnd.randint(0, 255) for _ in range(3)))
    img = img.filter(ImageFilter.GaussianBlur(1))
    if mode == "RGBA":
        img = img.convert("RGBA")
        mask = Image.new("L", (w, h), 0)
        ImageDraw.Draw(mask).rounded_rectangle([w // 10, h // 10, w * 9 // 10, h * 9 // 10], radius=h // 5, fill=255)
        img.putalpha(mask)
    return img


def main():
    out = sys.argv[1]
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 20
    for sub in ["snes/covers", "snes/screenshots", "snes/marquees", "gba/covers", "gba/covers/hacks"]:
        os.makedirs(os.path.join(out, sub), exist_ok=True)

    for i in range(n):
        art(1000, 1400, seed=i).save(f"{out}/snes/covers/Game {i:03d} (USA).jpg", quality=95)
        art(1280, 960, seed=100 + i).save(f"{out}/snes/screenshots/Game {i:03d} (USA).png")
        art(1200, 400, "RGBA", seed=200 + i).save(f"{out}/snes/marquees/Game {i:03d} (USA).png")
        # Already small: must be left alone.
        art(200, 280, seed=300 + i).save(f"{out}/gba/covers/Small {i:03d}.jpg", quality=90)

    art(1600, 1600, seed=900).save(f"{out}/gba/covers/hacks/Hack (World).webp", quality=90)
    art(900, 1200, seed=901).convert("P", palette=Image.ADAPTIVE, colors=64).save(f"{out}/gba/covers/Palette.png")
    # Scrapers sometimes save JPEG data with a .png name. Must stay JPEG.
    art(1100, 1500, seed=902).save(f"{out}/gba/covers/Mislabeled.png", format="JPEG", quality=92)
    with open(f"{out}/gba/covers/Corrupt.png", "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\nthis is not really a png")
    frames = [art(600, 600, seed=950 + k) for k in range(3)]
    frames[0].save(f"{out}/gba/covers/Animated.gif", save_all=True, append_images=frames[1:], duration=200, loop=0)
    with open(f"{out}/gba/covers/._Game 001 (USA).jpg", "wb") as f:
        f.write(b"\x00\x05\x16\x07 mac metadata")
    with open(f"{out}/gba/gamelist.xml", "w") as f:
        f.write("<gameList/>")


if __name__ == "__main__":
    main()
