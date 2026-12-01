"""Draws the Morph icon: a shape that is a circle on one side and a square
on the other, on an indigo-to-violet squircle. Writes .ico and .png sizes."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "crates" / "app" / "icons"
UI = ROOT / "ui"
S = 1024  # master size
SS = 4    # supersampling


def lerp(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))


def master():
    n = S * SS
    # Diagonal gradient.
    top, bottom = (124, 108, 255), (72, 52, 212)
    grad = Image.new("RGB", (n, n))
    px = grad.load()
    for y in range(n):
        for x in range(0, n):
            pass
    # Fast gradient: build a small one and scale up.
    small = Image.new("RGB", (64, 64))
    sp = small.load()
    for y in range(64):
        for x in range(64):
            sp[x, y] = lerp(top, bottom, (x * 0.35 + y * 0.65) / 63)
    grad = small.resize((n, n), Image.BICUBIC)

    mask = Image.new("L", (n, n), 0)
    d = ImageDraw.Draw(mask)
    pad = int(n * 0.055)
    d.rounded_rectangle((pad, pad, n - pad, n - pad), radius=int(n * 0.225), fill=255)

    icon = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    icon.paste(grad, (0, 0), mask)

    # Soft top highlight for depth.
    hl = Image.new("L", (n, n), 0)
    ImageDraw.Draw(hl).ellipse((-n * 0.2, -n * 0.75, n * 1.2, n * 0.45), fill=46)
    hl = hl.filter(ImageFilter.GaussianBlur(n * 0.04))
    white = Image.new("RGBA", (n, n), (255, 255, 255, 0))
    white.putalpha(Image.composite(hl, Image.new("L", (n, n), 0), mask))
    icon = Image.alpha_composite(icon, white)

    # The glyph: left half circle, right half square.
    g = Image.new("L", (n, n), 0)
    gd = ImageDraw.Draw(g)
    cx, cy, r = n * 0.5, n * 0.5, n * 0.235
    gd.ellipse((cx - r, cy - r, cx + r, cy + r), fill=255)
    gd.rounded_rectangle((cx, cy - r, cx + r, cy + r), radius=int(n * 0.045), fill=255)
    gd.rectangle((cx, cy - r, cx + r * 0.5, cy + r), fill=255)
    # A slim diagonal cut that reads as "becoming".
    cut = Image.new("L", (n, n), 0)
    cd = ImageDraw.Draw(cut)
    w = n * 0.034
    cd.polygon([(cx - w + r * 0.42, cy - r * 1.2), (cx + w + r * 0.42, cy - r * 1.2),
                (cx + w - r * 0.42, cy + r * 1.2), (cx - w - r * 0.42, cy + r * 1.2)], fill=255)
    g = Image.composite(Image.new("L", (n, n), 0), g, cut)

    shadow = g.filter(ImageFilter.GaussianBlur(n * 0.018))
    sh = Image.new("RGBA", (n, n), (30, 16, 110, 0))
    sh.putalpha(shadow.point(lambda v: int(v * 0.35)))
    sh = sh.transform((n, n), Image.AFFINE, (1, 0, 0, 0, 1, -n * 0.014))
    icon = Image.alpha_composite(icon, Image.composite(sh, Image.new("RGBA", (n, n), (0, 0, 0, 0)), mask))
    glyph = Image.new("RGBA", (n, n), (255, 255, 255, 0))
    glyph.putalpha(g)
    icon = Image.alpha_composite(icon, glyph)
    return icon.resize((S, S), Image.LANCZOS)


def main():
    ICONS.mkdir(parents=True, exist_ok=True)
    m = master()
    m.save(ICONS / "icon.png")
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    m.save(ICONS / "icon.ico", sizes=[(s, s) for s in sizes])
    for s in (32, 44, 150, 256):
        m.resize((s, s), Image.LANCZOS).save(ICONS / f"icon-{s}.png")
    m.resize((128, 128), Image.LANCZOS).save(UI / "icon.png")
    print("icon ok")


if __name__ == "__main__":
    main()
