"""Draws Morph's icons on a warm orange squircle.

  icon      the app and "Convert with Morph": a shape that is a circle on one
            side and a square on the other
  compress  "Compress with Morph": two arrows squeezing a bar
"""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "crates" / "app" / "icons"
UI = ROOT / "ui"
S = 1024  # master size
SS = 4    # supersampling
TOP, BOTTOM = (255, 152, 92), (222, 82, 28)
SHADOW = (120, 40, 8)


def lerp(a, b, t):
    return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))


def background(n):
    small = Image.new("RGB", (64, 64))
    sp = small.load()
    for y in range(64):
        for x in range(64):
            sp[x, y] = lerp(TOP, BOTTOM, (x * 0.35 + y * 0.65) / 63)
    grad = small.resize((n, n), Image.BICUBIC)
    mask = Image.new("L", (n, n), 0)
    pad = int(n * 0.055)
    ImageDraw.Draw(mask).rounded_rectangle((pad, pad, n - pad, n - pad), radius=int(n * 0.225), fill=255)
    icon = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    icon.paste(grad, (0, 0), mask)
    # Soft top highlight for depth.
    hl = Image.new("L", (n, n), 0)
    ImageDraw.Draw(hl).ellipse((-n * 0.2, -n * 0.75, n * 1.2, n * 0.45), fill=44)
    hl = hl.filter(ImageFilter.GaussianBlur(n * 0.04))
    white = Image.new("RGBA", (n, n), (255, 255, 255, 0))
    white.putalpha(Image.composite(hl, Image.new("L", (n, n), 0), mask))
    return Image.alpha_composite(icon, white), mask


def glyph_convert(n):
    g = Image.new("L", (n, n), 0)
    d = ImageDraw.Draw(g)
    cx, cy, r = n * 0.5, n * 0.5, n * 0.235
    d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=255)
    d.rounded_rectangle((cx, cy - r, cx + r, cy + r), radius=int(n * 0.045), fill=255)
    d.rectangle((cx, cy - r, cx + r * 0.5, cy + r), fill=255)
    # A slim diagonal cut that reads as "becoming".
    cut = Image.new("L", (n, n), 0)
    w = n * 0.034
    ImageDraw.Draw(cut).polygon([(cx - w + r * 0.42, cy - r * 1.2), (cx + w + r * 0.42, cy - r * 1.2),
                                 (cx + w - r * 0.42, cy + r * 1.2), (cx - w - r * 0.42, cy + r * 1.2)], fill=255)
    return Image.composite(Image.new("L", (n, n), 0), g, cut)


def glyph_compress(n):
    g = Image.new("L", (n, n), 0)
    d = ImageDraw.Draw(g)
    cx, cy = n * 0.5, n * 0.5
    half, tall, gap, bar = n * 0.2, n * 0.17, n * 0.062, n * 0.03
    stem_w, stem_len = n * 0.062, n * 0.085
    # An arrow pointing down onto the bar, and its mirror pointing up.
    for sign in (-1, 1):
        tip = cy + sign * gap
        base = tip + sign * tall
        d.polygon([(cx - half, base), (cx + half, base), (cx, tip)], fill=255)
        far = base + sign * stem_len
        d.rounded_rectangle((cx - stem_w, min(base, far), cx + stem_w, max(base, far)), radius=int(n * 0.02), fill=255)
    d.rounded_rectangle((cx - n * 0.25, cy - bar, cx + n * 0.25, cy + bar), radius=int(bar), fill=255)
    return g


def render(glyph_fn):
    n = S * SS
    icon, mask = background(n)
    g = glyph_fn(n)
    shadow = g.filter(ImageFilter.GaussianBlur(n * 0.018))
    sh = Image.new("RGBA", (n, n), SHADOW + (0,))
    sh.putalpha(shadow.point(lambda v: int(v * 0.32)))
    sh = sh.transform((n, n), Image.AFFINE, (1, 0, 0, 0, 1, -n * 0.014))
    icon = Image.alpha_composite(icon, Image.composite(sh, Image.new("RGBA", (n, n), (0, 0, 0, 0)), mask))
    layer = Image.new("RGBA", (n, n), (255, 255, 255, 0))
    layer.putalpha(g)
    return Image.alpha_composite(icon, layer).resize((S, S), Image.LANCZOS)


def main():
    ICONS.mkdir(parents=True, exist_ok=True)
    sizes = [(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)]
    m = render(glyph_convert)
    m.save(ICONS / "icon.png")
    m.save(ICONS / "icon.ico", sizes=sizes)
    for s in (32, 44, 150, 256):
        m.resize((s, s), Image.LANCZOS).save(ICONS / f"icon-{s}.png")
    m.resize((128, 128), Image.LANCZOS).save(UI / "icon.png")
    c = render(glyph_compress)
    c.save(ICONS / "compress.ico", sizes=sizes)
    c.resize((256, 256), Image.LANCZOS).save(ICONS / "compress-256.png")
    site = ROOT / "site" / "media"
    site.mkdir(parents=True, exist_ok=True)
    m.resize((256, 256), Image.LANCZOS).save(site / "icon.png")
    c.resize((256, 256), Image.LANCZOS).save(site / "compress.png")
    print("icons ok")


if __name__ == "__main__":
    main()
