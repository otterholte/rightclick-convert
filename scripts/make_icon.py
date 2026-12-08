"""Builds every icon from the two drawings in brand/.

  brand/logo.svg      the app and "RightClick Convert": a mouse with its right
                      button pressed
  brand/compress.svg  "RightClick Compress": two arrows squeezing a bar
  brand/tools.svg     "Image Tools": a picture with a sparkle

The SVGs are rendered by the app's own engine (rcc-cli), so build it first:
    cargo build --release -p rcc-engine
"""
import shutil
import subprocess
import tempfile
from pathlib import Path
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / "rcc-cli.exe"
if not CLI.exists():
    CLI = CLI.with_suffix("")
ICONS = ROOT / "crates" / "app" / "icons"
SIZES = [(s, s) for s in (16, 20, 24, 32, 40, 48, 64, 128, 256)]


def render(svg: Path) -> Image.Image:
    out = Path(tempfile.mkdtemp())
    subprocess.run([str(CLI), "--quiet", "--to", "png", "--max", "1024", "--out", str(out), str(svg)], check=True, capture_output=True)
    img = Image.open(out / (svg.stem + ".png")).convert("RGBA")
    img.load()
    shutil.rmtree(out, ignore_errors=True)
    return img


def tools():
    art = render(ROOT / "brand" / "tools.svg")
    art.save(ICONS / "tools.ico", sizes=SIZES)
    for s in (44, 150, 256):
        art.resize((s, s), Image.LANCZOS).save(ICONS / f"tools-{s}.png")


def main():
    ICONS.mkdir(parents=True, exist_ok=True)
    logo = render(ROOT / "brand" / "logo.svg")
    logo.save(ICONS / "icon.png")
    logo.save(ICONS / "icon.ico", sizes=SIZES)
    for s in (32, 44, 150, 256):
        logo.resize((s, s), Image.LANCZOS).save(ICONS / f"icon-{s}.png")
    logo.resize((128, 128), Image.LANCZOS).save(ROOT / "ui" / "icon.png")
    logo.resize((256, 256), Image.LANCZOS).save(ROOT / "site" / "media" / "icon.png")
    squeeze = render(ROOT / "brand" / "compress.svg")
    squeeze.save(ICONS / "compress.ico", sizes=SIZES)
    squeeze.resize((256, 256), Image.LANCZOS).save(ICONS / "compress-256.png")
    tools()
    shutil.copy(ROOT / "brand" / "logo.svg", ROOT / "site" / "media" / "logo.svg")
    print("icons ok")


if __name__ == "__main__":
    import sys

    if sys.argv[1:] == ["tools"]:
        tools()
    else:
        main()
