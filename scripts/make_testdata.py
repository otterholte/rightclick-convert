"""Builds testdata/in: one realistic sample of every format RightClick Convert reads."""
import math, os, random, subprocess, sys
from pathlib import Path
from PIL import Image, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
IN = ROOT / "testdata" / "in"
FF = str(ROOT / "vendor" / ("ffmpeg.exe" if sys.platform == "win32" else "ffmpeg"))
IN.mkdir(parents=True, exist_ok=True)


def photo(w, h, seed=1):
    """Something with the statistics of a photograph: smooth light, texture, edges."""
    rnd = random.Random(seed)
    small = Image.new("RGB", (w // 16, h // 16))
    px = small.load()
    for y in range(small.height):
        for x in range(small.width):
            px[x, y] = (
                int(127 + 120 * math.sin(x / 9.0 + seed)),
                int(127 + 120 * math.sin(y / 7.0 + x / 23.0)),
                int(127 + 120 * math.cos((x + y) / 13.0)),
            )
    img = small.resize((w, h), Image.BICUBIC)
    d = ImageDraw.Draw(img)
    for _ in range(140):
        x, y, r = rnd.randrange(w), rnd.randrange(h), rnd.randrange(20, w // 8)
        d.ellipse((x - r, y - r, x + r, y + r), fill=tuple(rnd.randrange(256) for _ in range(3)))
    img = img.filter(ImageFilter.GaussianBlur(3))
    noise = Image.effect_noise((w, h), 18).convert("RGB")
    img = Image.blend(img, noise, 0.12)
    d = ImageDraw.Draw(img)
    for i in range(30):
        d.line((rnd.randrange(w), rnd.randrange(h), rnd.randrange(w), rnd.randrange(h)), fill=(20, 20, 20), width=3)
    return img


def ff(*args):
    subprocess.run([FF, "-v", "error", "-y", *args], check=True)


def text_pdf(path, pages=3, per_page=14):
    """A plain PDF with real, selectable text: a title and Paragraph 1..N."""
    lines = ["Quarterly report"] + [f"Paragraph {i}: sales were steady and costs fell slightly." for i in range(1, pages * per_page - 1 + 1)]
    chunks = [lines[i:i + per_page] for i in range(0, len(lines), per_page)]
    objs = ["<< /Type /Catalog /Pages 2 0 R >>", None, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
    kids = []
    for chunk in chunks:
        text = "BT /F1 13 Tf 72 740 Td 18 TL " + " ".join(f"({l}) Tj T*" for l in chunk) + " ET"
        objs.append(f"<< /Length {len(text)} >>\nstream\n{text}\nendstream")
        objs.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {len(objs)} 0 R >>")
        kids.append(len(objs))
    objs[1] = f"<< /Type /Pages /Kids [{' '.join(f'{k} 0 R' for k in kids)}] /Count {len(kids)} >>"
    out, offsets = b"%PDF-1.4\n", []
    for n, body in enumerate(objs, 1):
        offsets.append(len(out))
        out += f"{n} 0 obj\n{body}\nendobj\n".encode("latin-1")
    xref = len(out)
    out += f"xref\n0 {len(objs) + 1}\n0000000000 65535 f \n".encode() + b"".join(f"{o:010d} 00000 n \n".encode() for o in offsets)
    out += f"trailer\n<< /Size {len(objs) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    path.write_bytes(out)


def main():
    # On Windows text.pdf comes from Word; elsewhere, write one directly.
    if not (IN / "text.pdf").exists():
        text_pdf(IN / "text.pdf")
    big = photo(4000, 3000, 1)
    big.save(IN / "photo.jpg", quality=93, subsampling=0)
    big.save(IN / "download.jfif", format="JPEG", quality=90)
    # Portrait photo stored sideways with an EXIF "rotate 90" flag, like phones do.
    exif = Image.Exif()
    exif[0x0112] = 6
    photo(1600, 1200, 2).save(IN / "sideways.jpeg", quality=90, exif=exif)
    photo(1920, 1080, 3).save(IN / "screenshot.png")
    photo(1200, 800, 4).save(IN / "picture.webp", quality=90)
    photo(1200, 800, 5).save(IN / "bitmap.bmp")
    photo(1200, 800, 6).save(IN / "scan.tiff", compression="tiff_lzw")
    photo(800, 600, 7).convert("L").save(IN / "gray.jpg", quality=90)
    photo(256, 256, 12).save(IN / "icon.ico")
    photo(640, 480, 13).save(IN / "targa.tga")

    # Logo with real transparency.
    logo = Image.new("RGBA", (1024, 1024), (0, 0, 0, 0))
    d = ImageDraw.Draw(logo)
    d.ellipse((112, 112, 912, 912), fill=(88, 86, 255, 255))
    d.ellipse((312, 312, 712, 712), fill=(255, 255, 255, 140))
    d.rectangle((462, 60, 562, 964), fill=(255, 120, 60, 200))
    logo.save(IN / "logo.png")

    frames = []
    for i in range(16):
        f = Image.new("RGB", (320, 240), (245, 245, 250))
        ImageDraw.Draw(f).ellipse((20 + i * 16, 80, 100 + i * 16, 160), fill=(88, 86, 255))
        frames.append(f)
    frames[0].save(IN / "animation.gif", save_all=True, append_images=frames[1:], duration=60, loop=0)
    frames[3].save(IN / "still.gif")

    (IN / "vector.svg").write_text(
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 80" width="120" height="80">'
        '<rect width="120" height="80" rx="12" fill="#5856ff"/>'
        '<circle cx="40" cy="40" r="22" fill="#fff" fill-opacity=".85"/>'
        '<path d="M70 58 L92 22 L112 58 Z" fill="#ffb347"/></svg>',
        encoding="utf-8",
    )

    ff("-i", str(IN / "photo.jpg"), "-vf", "scale=1600:-2", "-c:v", "libaom-av1", "-still-picture", "1",
       "-crf", "30", "-cpu-used", "8", str(IN / "modern.avif"))

    # Video: moving test pattern with a tone.
    src = ["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=6",
           "-f", "lavfi", "-i", "sine=frequency=440:duration=6"]
    ff(*src, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "16", "-c:a", "aac", "-b:a", "192k", str(IN / "clip.mp4"))
    ff("-i", str(IN / "clip.mp4"), "-c", "copy", str(IN / "phone.mov"))
    ff("-i", str(IN / "clip.mp4"), "-c", "copy", str(IN / "movie.mkv"))
    ff(*src, "-t", "3", "-c:v", "libvpx-vp9", "-crf", "34", "-b:v", "0", "-cpu-used", "8", "-c:a", "libopus",
       str(IN / "web.webm"))
    ff(*src, "-t", "3", "-c:v", "mpeg4", "-q:v", "4", "-c:a", "mp3", str(IN / "old.avi"))
    ff("-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=3", "-c:v", "libx264", "-pix_fmt", "yuv420p",
       str(IN / "silent.mp4"))
    ff("-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=30:duration=20", "-f", "lavfi", "-i",
       "sine=frequency=330:duration=20", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "14", "-preset", "fast",
       "-c:a", "aac", str(IN / "long1080.mp4"))

    # Audio: a chord that changes, so encoders have something to do.
    tone = ["-f", "lavfi", "-i", "sine=frequency=261:duration=12", "-f", "lavfi", "-i",
            "sine=frequency=392:duration=12", "-filter_complex", "[0][1]amix=inputs=2,volume=0.4"]
    ff(*tone, "-ar", "44100", "-ac", "2", str(IN / "song.wav"))
    ff("-i", str(IN / "song.wav"), "-b:a", "256k", str(IN / "song.mp3"))
    ff("-i", str(IN / "song.wav"), str(IN / "song.flac"))
    ff("-i", str(IN / "song.wav"), "-c:a", "aac", "-b:a", "192k", str(IN / "song.m4a"))
    ff("-i", str(IN / "song.wav"), "-c:a", "libvorbis", str(IN / "song.ogg"))
    ff("-i", str(IN / "song.wav"), "-c:a", "libopus", str(IN / "voice.opus"))
    ff("-i", str(IN / "song.wav"), "-t", "4", "-af", "volume=0.15", str(IN / "quiet.wav"))

    # A burst of photos for bulk tests.
    bulk = IN / "bulk"
    bulk.mkdir(exist_ok=True)
    for i in range(24):
        photo(3000, 2000, 100 + i).save(bulk / f"IMG_{i:04d}.jfif", format="JPEG", quality=90)
    # A real iPhone-style HEIC, made by macOS itself.
    if sys.platform == "darwin":
        subprocess.run(["sips", "-s", "format", "heic", str(IN / "photo.jpg"), "--out", str(IN / "phone.heic")],
                       check=True, capture_output=True)
    print("media ok")


if __name__ == "__main__":
    main()
