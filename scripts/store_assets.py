"""Draws the Microsoft Store package's tiles and logo from the app icon.
   python scripts/store_assets.py OUT_DIR"""
import sys
from pathlib import Path
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
icon = Image.open(ROOT / "crates" / "app" / "icons" / "icon-256.png").convert("RGBA")
out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)


def square(size, pad):
    """The icon centred on a clear square, with `pad` of the size left around it."""
    canvas = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    inner = round(size * (1 - 2 * pad))
    canvas.alpha_composite(icon.resize((inner, inner), Image.LANCZOS), ((size - inner) // 2, (size - inner) // 2))
    return canvas


square(44, 0.0).save(out / "Square44x44Logo.png")
square(150, 0.16).save(out / "Square150x150Logo.png")
square(50, 0.0).save(out / "StoreLogo.png")
wide = Image.new("RGBA", (310, 150), (0, 0, 0, 0))
mark = icon.resize((96, 96), Image.LANCZOS)
wide.alpha_composite(mark, ((310 - 96) // 2, (150 - 96) // 2))
wide.save(out / "Wide310x150Logo.png")
print("store images ok")
