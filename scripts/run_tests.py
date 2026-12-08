"""End-to-end tests: runs every conversion RightClick Convert offers on real files and
checks that each result opens and is what it claims to be.

    python scripts/run_tests.py            # everything
    python scripts/run_tests.py image pdf  # only some groups
    python scripts/run_tests.py tools      # the image tools

The image tools that use an AI model are tested with the models that are
installed (`rcc-cli --models install all`, or RCC_MODELS pointing at a
folder of them); a tool whose model is missing is reported as skipped, or as
failed when RCC_TEST_REQUIRE_MODELS is set (as it is on the build servers).
"""
import functools, http.server, json, os, shutil, subprocess, sys, threading, time
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw, ImageStat

ROOT = Path(__file__).resolve().parent.parent
IN = ROOT / "testdata" / "in"
OUT = ROOT / "testdata" / "out"
EXE = ".exe" if sys.platform == "win32" else ""
CLI = Path(__import__("os").environ.get("RCC_CLI", ROOT / "target" / "release" / f"rcc-cli{EXE}"))
FF = ROOT / "vendor" / f"ffmpeg{EXE}"

SAMPLES = {
    "jpg": "photo.jpg", "jpeg": "sideways.jpeg", "jfif": "download.jfif", "png": "logo.png", "webp": "picture.webp",
    "avif": "modern.avif", "gif": "animation.gif", "bmp": "bitmap.bmp", "tiff": "scan.tiff", "ico": "icon.ico",
    "tga": "targa.tga", "svg": "vector.svg", "heic": "phone.heic",
    "mp4": "clip.mp4", "mov": "phone.mov", "mkv": "movie.mkv", "webm": "web.webm", "avi": "old.avi",
    "mp3": "song.mp3", "wav": "song.wav", "flac": "song.flac", "m4a": "song.m4a", "ogg": "song.ogg", "opus": "voice.opus",
    "pdf": "text.pdf",
    "docx": "report.docx", "doc": "legacy.doc", "rtf": "notes.rtf", "odt": "open.odt",
    "xlsx": "budget.xlsx", "csv": "data.csv", "pptx": "deck.pptx",
}
GROUPS = {"image": "image", "video": "video", "audio": "audio", "pdf": "pdf",
          "document": "office", "spreadsheet": "office", "presentation": "office"}

results = []


def run(args, timeout=600, env=None):
    t = time.time()
    p = subprocess.run([str(CLI), "--quiet", *map(str, args)], capture_output=True, text=True, timeout=timeout,
                       encoding="utf-8", errors="replace", env={**os.environ, **env} if env else None)
    events = [json.loads(l) for l in p.stdout.splitlines() if l.startswith("{")]
    return events, time.time() - t


def probe(path):
    p = subprocess.run([str(FF), "-hide_banner", "-i", str(path)], capture_output=True, text=True, errors="replace")
    return p.stderr


def check_file(path: Path, target: str):
    """Raise if `path` is not a healthy file of type `target`."""
    if not path.exists():
        raise AssertionError("output missing")
    if path.is_dir():
        files = sorted(path.iterdir())
        if not files:
            raise AssertionError("empty folder")
        for f in files:
            check_file(f, target)
        return f"{len(files)} files"
    size = path.stat().st_size
    if size < 40:
        raise AssertionError(f"suspiciously small ({size} bytes)")
    if path.suffix.lower().lstrip(".") != target:
        raise AssertionError(f"wrong extension {path.suffix}")
    if target in ("jpg", "png", "webp", "avif", "gif", "bmp", "tiff", "ico"):
        with Image.open(path) as im:
            im.load()
            fmt = {"jpg": "JPEG", "tiff": "TIFF"}.get(target, target.upper())
            if im.format != fmt:
                raise AssertionError(f"is really {im.format}")
            return f"{im.width}x{im.height}"
    if target in ("mp4", "mov", "mkv", "webm", "mp3", "wav", "flac", "m4a", "ogg", "opus"):
        info = probe(path)
        if "Duration:" not in info or "Invalid data" in info:
            raise AssertionError("not playable")
        dur = info.split("Duration:")[1].split(",")[0].strip()
        if dur.startswith("N/A") or dur == "00:00:00.00":
            raise AssertionError("zero length")
        return dur
    if target == "pdf":
        head = path.read_bytes()[:5]
        if head != b"%PDF-":
            raise AssertionError("not a PDF")
        return f"{size // 1024} KB"
    if target in ("txt", "html", "csv", "rtf"):
        text = path.read_bytes()
        if len(text.strip()) < 10:
            raise AssertionError("empty text")
        return f"{len(text)} bytes"
    if target in ("docx", "xlsx"):
        if path.read_bytes()[:2] != b"PK":
            raise AssertionError("not an Office file")
        return f"{size // 1024} KB"
    return f"{size} bytes"


def case(name, group, args, target, expect_note=None, extra=None, expect_fail=None, allow_note=None):
    out = OUT / name
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    try:
        events, secs = run([*args, "--out", out])
    except subprocess.TimeoutExpired:
        results.append((group, name, "FAIL", "timed out", 0))
        return None
    done = [e for e in events if e["type"] == "itemDone"]
    failed = [e for e in events if e["type"] == "itemFailed"]
    fin = next((e for e in events if e["type"] == "finished"), None)
    status, detail = "ok", ""
    try:
        if expect_fail:
            assert failed and expect_fail.lower() in failed[0]["error"].lower(), f"expected failure '{expect_fail}', got {failed or done}"
            detail = failed[0]["error"]
        else:
            # A conversion that hands the work to Microsoft Office cannot be
            # tested on a computer without Office (the build servers).
            if failed and "is not installed" in failed[0]["error"] and "Microsoft" in failed[0]["error"]:
                results.append((group, name, "SKIP", failed[0]["error"], secs))
                return fin
            assert not failed, failed[0]["error"]
            assert fin is not None, "no finished event"
            assert done, "nothing was done"
            if allow_note and all((e.get("note") or "") == allow_note for e in done):
                detail = "(" + allow_note.lower() + ")"
            elif expect_note:
                assert all((e.get("note") or "") == expect_note for e in done), f"expected note '{expect_note}'"
                detail = expect_note
            else:
                outs = {e["output"] for e in done if e.get("output")}
                assert outs, f"no output ({done[0].get('note')})"
                infos = [check_file(Path(o), target) for o in outs]
                leftovers = [f.name for f in out.rglob("*rcc-tmp*")]
                assert not leftovers, f"temp files left behind: {leftovers}"
                detail = infos[0] + (f" (+{len(infos) - 1})" if len(infos) > 1 else "")
                if extra:
                    more = extra([Path(o) for o in outs], fin)
                    if more:
                        detail += " " + more
    except AssertionError as e:
        status, detail = "FAIL", str(e)
    results.append((group, name, status, detail, secs))
    return fin


def tools_tests():
    """The image tools: resize, metadata, upscale, background, restoration."""
    fixtures = ROOT / "scripts" / "fixtures"
    src = OUT / "tools-src"
    if src.exists():
        shutil.rmtree(src)
    src.mkdir(parents=True)
    portrait = Image.open(fixtures / "portrait.jpg").convert("RGB")  # 512 x 512

    def diff(a, b, box=None):
        """Mean difference between two pictures, 0-255."""
        a, b = a.convert("RGB"), b.convert("RGB")
        if box:
            a, b = a.crop(box), b.crop(box)
        return sum(ImageStat.Stat(ImageChops.difference(a, b)).mean) / 3

    def named(suffix):
        def f(outs, fin):
            assert outs[0].stem.endswith(suffix), f"name {outs[0].name}, wanted ...{suffix}"
            return ""
        return f

    def size_is(w, h, suffix=None):
        def f(outs, fin):
            with Image.open(outs[0]) as im:
                assert im.size == (w, h), f"size {im.size}, wanted {(w, h)}"
            if suffix:
                named(suffix)(outs, fin)
            return ""
        return f

    # --- No AI: resize and metadata -------------------------------------
    case("tool-resize-half", "tools", ["--tool", "resize-50", fixtures / "portrait.jpg"], "jpg", extra=size_is(256, 256, "-resized"))
    with Image.open(IN / "photo.jpg") as im:
        pw, ph = im.size
    fit = (1920, round(ph * 1920 / pw)) if pw >= ph else (round(pw * 1920 / ph), 1920)
    case("tool-resize-fit-1920", "tools", ["--tool", "resize-1920", IN / "photo.jpg"], "jpg", extra=size_is(*fit))
    case("tool-resize-custom-width", "tools", ["--tool", "resize", "--width", "300", fixtures / "portrait.jpg"], "jpg", extra=size_is(300, 300))
    case("tool-resize-percent", "tools", ["--tool", "resize", "--percent", "25", fixtures / "portrait.jpg"], "jpg", extra=size_is(128, 128))

    def keeps_alpha(outs, fin):
        with Image.open(outs[0]) as im:
            im = im.convert("RGBA")
            assert im.getpixel((2, 2))[3] == 0, "corner should be transparent"
            assert im.getpixel((int(im.width * 0.3), int(im.height * 0.3)))[3] > 200, "disc should be opaque"
        return "alpha ok"
    case("tool-resize-keeps-transparency", "tools", ["--tool", "resize-50", IN / "logo.png"], "png", extra=keeps_alpha)
    case("tool-resize-batch", "tools", ["--tool", "resize-50", fixtures / "portrait.jpg", IN / "photo.jpg", IN / "download.jfif"], "jpg",
         extra=lambda outs, fin: f"{fin['done']} files" if fin["done"] == 3 else (_ for _ in ()).throw(AssertionError(f"{fin['done']} of 3")))

    # Metadata: a camera name, a GPS position and a comment go in; none come out.
    exif = Image.Exif()
    exif[0x010F] = "SecretCam"
    exif[0x0110] = "Model X"
    exif[0x8825] = {1: "N", 2: (51.0, 30.0, 0.0), 3: "W", 4: (0.0, 7.0, 0.0)}
    portrait.save(src / "tagged.jpg", quality=90, exif=exif, comment=b"taken at home")
    assert b"SecretCam" in (src / "tagged.jpg").read_bytes()

    def jpg_clean(outs, fin):
        data = outs[0].read_bytes()
        for word in (b"SecretCam", b"Model X", b"taken at home"):
            assert word not in data, f"{word.decode()} is still in the file"
        with Image.open(outs[0]) as a, Image.open(src / "tagged.jpg") as b:
            assert not a.getexif().get(0x010F), "camera name is still there"
            assert ImageChops.difference(a.convert("RGB"), b.convert("RGB")).getbbox() is None, "the picture itself changed"
        named("-no-metadata")(outs, fin)
        return "no tags, picture untouched"
    case("tool-metadata-jpg", "tools", ["--tool", "strip-metadata", src / "tagged.jpg"], "jpg", extra=jpg_clean)

    from PIL import PngImagePlugin
    info = PngImagePlugin.PngInfo()
    info.add_text("Author", "Somebody Private")
    info.add_text("Comment", "made with secret software")
    portrait.resize((128, 128)).save(src / "tagged.png", pnginfo=info)

    def png_clean(outs, fin):
        data = outs[0].read_bytes()
        assert b"Somebody Private" not in data and b"secret software" not in data, "text is still in the file"
        with Image.open(outs[0]) as a, Image.open(src / "tagged.png") as b:
            assert ImageChops.difference(a.convert("RGB"), b.convert("RGB")).getbbox() is None, "the picture itself changed"
        return "no text, picture untouched"
    case("tool-metadata-png", "tools", ["--tool", "strip-metadata", src / "tagged.png"], "png", extra=png_clean)

    # The original is never replaced, and neither is an earlier result.
    d = OUT / "tool-never-overwrites"
    if d.exists():
        shutil.rmtree(d)
    d.mkdir(parents=True)
    shutil.copy(fixtures / "portrait.jpg", d / "holiday.jpg")
    before = (d / "holiday.jpg").read_bytes()
    t0 = time.time()
    run(["--tool", "resize-50", d / "holiday.jpg"])
    run(["--tool", "resize-50", d / "holiday.jpg"])
    names = sorted(p.name for p in d.iterdir())
    ok = (d / "holiday.jpg").read_bytes() == before and len(names) == 3 and "holiday-resized.jpg" in names
    results.append(("tools", "tool-never-overwrites", "ok" if ok else "FAIL", ", ".join(names), time.time() - t0))

    # --- AI tools ----------------------------------------------------------
    listing = subprocess.run([str(CLI), "--models", "list"], capture_output=True, text=True, encoding="utf-8", errors="replace").stdout
    models = {m["id"]: m for m in json.loads(listing)}
    have = {i for i, m in models.items() if m["installed"]}
    engine = json.loads(subprocess.run([str(CLI), "--engine-info"], capture_output=True, text=True).stdout)
    require = bool(os.environ.get("RCC_TEST_REQUIRE_MODELS"))
    works = {True: "works", False: f"does not work here ({engine.get('gpuProblem')}), so the processor is used", None: "not tried"}[engine.get("gpuWorks")]
    print(f"AI engine: {engine.get('problem') or 'ok'}; graphics: {engine.get('gpu') or 'none'} ({works}); "
          f"memory {engine.get('memoryMb')} MB; models installed: {sorted(have)}", flush=True)

    def ai(name, needs, args, target, **kw):
        why = engine.get("problem") or ", ".join(f"{m} model not installed" for m in needs if m not in have)
        if why:
            results.append(("tools", name, "FAIL" if require else "SKIP", why, 0))
            return
        case(name, "tools", args, target, **kw)

    small = portrait.resize((128, 128), Image.LANCZOS)
    small.save(src / "small.png")
    tiny = portrait.crop((150, 40, 342, 232)).resize((96, 96), Image.LANCZOS)
    tiny.save(src / "tiny.png")

    def upscaled(w, h, source, limit, suffix):
        def f(outs, fin):
            with Image.open(outs[0]) as im:
                assert im.size == (w, h), f"size {im.size}, wanted {(w, h)}"
                # Shrunk back down it must still be the same picture.
                back = diff(im.resize(source.size, Image.LANCZOS), source)
            assert back < limit, f"differs from the original by {back:.1f}"
            named(suffix)(outs, fin)
            return f"faithful to {back:.1f}"
        return f
    ai("tool-upscale-4x", ["realesr-general-x4v3"], ["--tool", "upscale-4x", src / "small.png"], "png", extra=upscaled(512, 512, small, 9, "-upscaled-4x"))
    ai("tool-upscale-2x", ["realesr-general-x4v3"], ["--tool", "upscale-2x", src / "small.png"], "png", extra=upscaled(256, 256, small, 9, "-upscaled-2x"))
    ai("tool-upscale-4x-high-quality", ["realesrgan-x4plus"], ["--tool", "upscale-4x-hq", src / "tiny.png"], "png", extra=upscaled(384, 384, tiny, 9, "-upscaled-4x"))
    ai("tool-upscale-artwork", ["realesrgan-anime"], ["--tool", "upscale-art", src / "tiny.png"], "png", extra=upscaled(384, 384, tiny, 12, "-upscaled-4x"))
    ai("tool-upscale-custom-width", ["realesr-general-x4v3"], ["--tool", "upscale", "--width", "300", src / "small.png"], "png", extra=size_is(300, 300))
    # "No AI" needs no model and no engine at all.
    case("tool-upscale-without-ai", "tools", ["--tool", "upscale", "--upscale-model", "lanczos", "--scale", "3", src / "small.png"], "png", extra=size_is(384, 384))

    def cut_out(outs, fin):
        with Image.open(outs[0]) as im:
            assert im.mode == "RGBA", f"no transparency ({im.mode})"
            alpha = im.getchannel("A")
            kept = sum(alpha.histogram()[129:]) / (im.width * im.height)
            assert 0.15 < kept < 0.85, f"{kept:.0%} of the picture kept"
            assert alpha.getpixel((230, 120)) > 200, "the face should be kept"
            assert alpha.getpixel((40, 250)) < 60 and alpha.getpixel((480, 60)) < 60, "the background should be gone"
        named("-no-background")(outs, fin)
        return f"{kept:.0%} kept"
    ai("tool-remove-background", ["isnet-general"], ["--tool", "remove-bg", fixtures / "portrait.jpg"], "png", extra=cut_out)
    ai("tool-remove-background-small-model", ["u2netp"], ["--tool", "remove-bg", "--small-model", fixtures / "portrait.jpg"], "png", extra=cut_out)

    def on_white(outs, fin):
        with Image.open(outs[0]) as im:
            assert im.mode == "RGB", f"should have no transparency ({im.mode})"
            assert min(im.getpixel((40, 250))) > 235, f"background should be white: {im.getpixel((40, 250))}"
        return "white background"
    ai("tool-remove-background-white", ["isnet-general"], ["--tool", "remove-bg", "--background", "#ffffff", fixtures / "portrait.jpg"], "jpg", extra=on_white)

    def face_only(outs, fin):
        with Image.open(outs[0]) as im:
            face = diff(im, portrait, (180, 60, 290, 180))
            corner = diff(im, portrait, (380, 380, 512, 512))
        assert face > 1.0, f"the face did not change ({face:.2f})"
        assert corner < 1.5, f"the rest of the picture changed ({corner:.2f})"
        named("-faces-enhanced")(outs, fin)
        return f"face changed {face:.1f}, elsewhere {corner:.1f}"
    ai("tool-enhance-faces", ["yunet", "gfpgan"], ["--tool", "restore-faces", fixtures / "portrait.jpg"], "jpg", extra=face_only)
    ai("tool-enhance-faces-none-found", ["yunet", "gfpgan"], ["--tool", "restore-faces", IN / "photo.jpg"], "jpg", expect_note="No faces were found")

    # Noise: the result must be closer to the clean picture than the noisy one was.
    clean = portrait.crop((128, 0, 384, 256))
    noise = Image.merge("RGB", [Image.effect_noise(clean.size, 22) for _ in range(3)])
    noisy = ImageChops.add(clean, noise, 1, -128)
    noisy.save(src / "noisy.png")

    def cleaner(outs, fin):
        with Image.open(outs[0]) as im:
            was, now = diff(noisy, clean), diff(im, clean)
        assert now < was * 0.6, f"noise {was:.1f} -> {now:.1f}"
        named("-denoised")(outs, fin)
        return f"error {was:.1f} -> {now:.1f}"
    ai("tool-remove-noise", ["scunet"], ["--tool", "restore-denoise", src / "noisy.png"], "png", extra=cleaner)

    # Scratches: white lines drawn across an old-looking photo.
    old = portrait.convert("L").convert("RGB")
    scratched = old.copy()
    mask = Image.new("L", old.size, 0)
    for line in [(60, 0, 95, 511), (300, 20, 250, 500), (0, 330, 511, 300), (400, 0, 430, 260)]:
        ImageDraw.Draw(scratched).line(line, fill=(245, 245, 245), width=3)
        ImageDraw.Draw(mask).line(line, fill=255, width=3)
    scratched.save(src / "scratched.png")

    def repaired(outs, fin):
        def err(im):
            d = ImageChops.difference(im.convert("L"), old.convert("L"))
            return ImageStat.Stat(d, mask).mean[0]
        with Image.open(outs[0]) as im:
            was, now = err(scratched), err(im)
        assert now < was * 0.6, f"scratches {was:.1f} -> {now:.1f}"
        named("-repaired")(outs, fin)
        return f"error on the scratches {was:.1f} -> {now:.1f}"
    ai("tool-repair-scratches", ["scratch-detector"], ["--tool", "restore-scratches", src / "scratched.png"], "png", extra=repaired)

    # Colorize: a black and white copy of the portrait gets colour back, and
    # keeps its own light and shade.
    portrait.convert("L").convert("RGB").save(src / "grey.jpg", quality=95)

    def colorized(outs, fin):
        with Image.open(outs[0]) as im:
            rgb = im.convert("RGB")
            assert rgb.size == portrait.size, f"size {rgb.size}"
            hsv = rgb.convert("HSV")
            sat = ImageStat.Stat(hsv.split()[1]).mean[0]
            light = diff(rgb.convert("L").convert("RGB"), Image.open(src / "grey.jpg"))
        assert sat > 25, f"hardly any colour (saturation {sat:.0f})"
        assert light < 6, f"light and shade changed by {light:.1f}"
        named("-colorized")(outs, fin)
        return f"saturation {sat:.0f}, light kept to {light:.1f}"
    ai("tool-colorize", ["ddcolor"], ["--tool", "restore-colorize", src / "grey.jpg"], "jpg", extra=colorized)

    # Automatic restoration of a small, scratched, noisy black and white photo.
    aged = ImageChops.add(scratched.resize((256, 256), Image.LANCZOS), Image.merge("RGB", [Image.effect_noise((256, 256), 14)] * 3), 1, -128)
    aged.save(src / "aged.jpg", quality=88)
    plan = subprocess.run([str(CLI), "--plan", src / "aged.jpg"], capture_output=True, text=True, encoding="utf-8", errors="replace").stdout
    try:
        stages = json.loads(plan.splitlines()[0])["stages"]
        ok = "Upscale" in " ".join(stages) and "Colorize" not in " ".join(stages)
        results.append(("tools", "tool-restore-plan", "ok" if ok else "FAIL", ", ".join(stages), 0))
    except Exception as e:  # noqa: BLE001
        results.append(("tools", "tool-restore-plan", "FAIL", f"{e}: {plan[:200]}", 0))

    def restored(outs, fin):
        with Image.open(outs[0]) as im:
            assert im.width > 256, f"should have been enlarged ({im.size})"
            bands = im.convert("RGB").split()
            assert diff(Image.merge("RGB", [bands[0]] * 3), im) < 2, "a black and white photo must stay black and white"
        named("-restored")(outs, fin)
        return ""
    ai("tool-restore-automatic", ["scratch-detector", "scunet", "realesr-general-x4v3", "yunet", "gfpgan"],
       ["--tool", "restore", src / "aged.jpg"], "jpg", extra=restored)

    # --- Models: a clear message when one is missing; downloads are checked --
    empty = OUT / "tool-no-models"
    if empty.exists():
        shutil.rmtree(empty)
    empty.mkdir(parents=True)
    events, secs = run(["--tool", "upscale-4x", src / "small.png", "--out", empty], env={"RCC_MODELS": str(empty / "models")})
    failed = [e for e in events if e["type"] == "itemFailed"]
    ok = bool(failed) and ("not installed" in failed[0]["error"] or "AI engine" in failed[0]["error"]) and not list(empty.glob("*.png"))
    results.append(("tools", "tool-model-missing-says-so", "ok" if ok else "FAIL", failed[0]["error"] if failed else "it did not fail", secs))

    if "u2netp" not in have:
        results.append(("tools", "tool-model-download-checked", "FAIL" if require else "SKIP", "u2netp model not installed", 0))
        return
    # A folder served on this computer stands in for the download site.
    site = OUT / "tool-download-site"
    if site.exists():
        shutil.rmtree(site)
    site.mkdir(parents=True)
    good = Path(models["u2netp"]["path"]) if models["u2netp"].get("path") else None
    if good is None or not good.exists():
        good = Path(engine["modelsDir"]) / models["u2netp"]["file"]
    shutil.copy(good, site / models["u2netp"]["file"])
    class Quiet(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *a):
            pass
    handler = functools.partial(Quiet, directory=str(site))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    env = {**os.environ, "RCC_MODELS_URL": f"http://127.0.0.1:{server.server_address[1]}", "RCC_MODELS": str(site / "installed"),
           "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"}
    t0 = time.time()
    first = subprocess.run([str(CLI), "--models", "install", "u2netp"], capture_output=True, text=True, env=env)
    arrived = (site / "installed" / models["u2netp"]["file"]).exists()
    # The same download with one byte changed must be refused and thrown away.
    data = bytearray((site / models["u2netp"]["file"]).read_bytes())
    data[len(data) // 2] ^= 0xFF
    (site / models["u2netp"]["file"]).write_bytes(data)
    shutil.rmtree(site / "installed")
    second = subprocess.run([str(CLI), "--models", "install", "u2netp"], capture_output=True, text=True, env=env)
    kept = (site / "installed" / models["u2netp"]["file"]).exists()
    server.shutdown()
    ok = first.returncode == 0 and arrived and second.returncode != 0 and not kept
    detail = "downloaded and verified; a changed file is refused" if ok else f"good: {first.returncode} {first.stderr.strip()[:120]} / changed: {second.returncode} {second.stderr.strip()[:120]} kept={kept}"
    results.append(("tools", "tool-model-download-checked", "ok" if ok else "FAIL", detail, time.time() - t0))

    # --- The AI add-on: off until added, kept where the user says ----------
    names = [m for m in models]
    if any(m not in have for m in names):
        results.append(("tools", "addon", "FAIL" if require else "SKIP", "needs every model installed", 0))
        return
    where = {}
    for m in models.values():
        f = Path(m["path"]) if m.get("path") else Path(engine["modelsDir"]) / m["file"]
        where[m["file"]] = f if f.exists() else Path(engine["modelsDir"]) / m["file"]

    class Site(Quiet):
        """Serves each model from wherever it is installed."""
        def translate_path(self, path):
            return str(where.get(path.rsplit("/", 1)[-1], OUT / "no-such-file"))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    box = OUT / "addon"
    if box.exists():
        shutil.rmtree(box)
    box.mkdir(parents=True)
    env = {k: v for k, v in os.environ.items() if k != "RCC_MODELS"}
    env.update({"RCC_AI_STATE": str(box / "state.txt"), "RCC_MODELS_URL": f"http://127.0.0.1:{server.server_address[1]}",
                "NO_PROXY": "127.0.0.1", "no_proxy": "127.0.0.1"})

    def cli(*args):
        p = subprocess.run([str(CLI), *map(str, args)], capture_output=True, text=True, encoding="utf-8", errors="replace", env=env)
        return p.returncode, p.stdout, p.stderr.strip()

    def status():
        return json.loads(cli("--ai-tools", "status")[1])

    def record(name, t0, check):
        try:
            detail = check() or ""
            results.append(("tools", name, "ok", detail, time.time() - t0))
        except Exception as e:  # noqa: BLE001
            results.append(("tools", name, "FAIL", str(e)[:300], time.time() - t0))

    def off_at_first():
        st = status()
        assert not st["on"] and not st["custom"] and st["missingBytes"] > 0, st
    record("addon-off-until-added", time.time(), off_at_first)

    drive, drive2 = box / "SSK", box / "Second drive"
    drive.mkdir(); drive2.mkdir()
    folder = drive / "RightClick Convert AI tools"

    def stored(m):
        """A model's name in the folder: its file, or for a zip the folder it unpacks to."""
        return m["file"][:-4] if m.get("unpack") else m["file"]

    def adds():
        # A zip is unpacked when installed and not kept, so it can't be served
        # again: put the unpacked folder (with its mark) where it will be.
        folder.mkdir()
        for m in models.values():
            if m.get("unpack") and not m.get("bundled"):
                shutil.copytree(Path(engine["modelsDir"]) / stored(m), folder / stored(m))
        code, out, err = cli("--ai-tools", "add", "--folder", drive)
        assert code == 0, err
        st = status()
        assert st["on"] and st["custom"] and st["missingBytes"] == 0, st
        assert Path(st["folder"]) == folder, st["folder"]
        got = sorted(f.name for f in folder.iterdir() if not f.name.endswith((".part", ".moving")))
        need = sorted(stored(m) for m in models.values() if not m.get("bundled"))
        assert got == need, f"in the folder: {got}"
        assert (box / "state.txt").read_text().splitlines()[0] == "on"
        return f"{len(got)} models, {sum(f.stat().st_size for f in folder.rglob('*') if f.is_file()) // 1048576} MB, in the chosen folder"
    record("addon-adds-everything-to-the-chosen-folder", time.time(), adds)

    def runs_from_there():
        out = box / "out"
        out.mkdir(exist_ok=True)
        p = subprocess.run([str(CLI), "--quiet", "--tool", "upscale-4x", str(src / "small.png"), "--out", str(out)], capture_output=True, text=True, env=env)
        assert list(out.glob("*.png")), p.stdout[-300:] + p.stderr[-300:]
    record("addon-tools-run-from-the-chosen-folder", time.time(), runs_from_there)
    server.shutdown()  # nothing below may download

    def moves():
        code, out, err = cli("--ai-tools", "move", drive2)
        assert code == 0, err
        st = status()
        new = drive2 / "RightClick Convert AI tools"
        assert st["on"] and Path(st["folder"]) == new and st["missingBytes"] == 0, st
        assert not folder.exists(), "the old folder should be gone"
        return "moved to a second folder without downloading again"
    record("addon-moves-to-another-folder", time.time(), moves)

    def unplugged():
        new = drive2 / "RightClick Convert AI tools"
        away = box / "unplugged"
        drive2.rename(away)
        try:
            st = status()
            assert st["problem"] and "can't be found" in st["problem"], st
            out = box / "out2"
            out.mkdir(exist_ok=True)
            p = subprocess.run([str(CLI), "--quiet", "--tool", "upscale-4x", str(src / "small.png"), "--out", str(out)], capture_output=True, text=True, env=env)
            failed = [json.loads(l) for l in p.stdout.splitlines() if l.startswith('{"type":"itemFailed"')]
            assert failed and "connect it" in failed[0]["error"], p.stdout[-300:]
            code, _, err = cli("--models", "install", "u2netp")
            assert code != 0 and "can't be found" in err, f"a download must not start: {code} {err}"
            assert not new.exists(), "nothing may be recreated where the drive was"
        finally:
            away.rename(drive2)
        assert status()["problem"] is None
        return "says the folder can't be found and to connect the drive; downloads nothing"
    record("addon-drive-not-connected-says-so", time.time(), unplugged)

    def removes():
        code, out, err = cli("--ai-tools", "remove")
        assert code == 0, err
        st = status()
        assert not st["on"] and not st["custom"], st
        assert not list(drive2.rglob("*.onnx")), "models left behind"
    record("addon-remove-deletes-the-models", time.time(), removes)


def want(groups, g):
    return not groups or g in groups


def main():
    groups = set(sys.argv[1:])
    if not CLI.exists():
        sys.exit("build first: cargo build --release -p rcc-engine")
    catalog = json.loads(subprocess.run([str(CLI), "--catalog"], capture_output=True, text=True).stdout)

    # 1. Every format -> every target the catalog offers.
    for ext, sample in SAMPLES.items():
        entry = catalog.get(ext)
        if entry is None:  # not offered on this system (Office files on a Mac)
            continue
        g = GROUPS[entry["kind"]]
        if not want(groups, g) or not (IN / sample).exists():
            continue
        for target in entry["targets"]:
            case(f"{ext}-to-{target}", g, ["--to", target, IN / sample], target)
        if entry["compress"]:
            for level in ("light", "balanced", "max"):
                if g != "image" and level != "balanced":
                    continue
                case(f"{ext}-compress-{level}", g, ["--compress", level, IN / sample], entry["compress"], allow_note="Already as small as it gets")

    def size_is(w, h):
        def f(outs, fin):
            with Image.open(outs[0]) as im:
                assert im.size == (w, h), f"size {im.size}, wanted {(w, h)}"
            return "size ok"
        return f

    def smaller(outs, fin):
        assert fin["outBytes"] < fin["inBytes"], f"not smaller: {fin['inBytes']} -> {fin['outBytes']}"
        return f"-{100 - round(100 * fin['outBytes'] / fin['inBytes'])}%"

    if want(groups, "image"):
        # EXIF rotation must be baked in: 1600x1200 stored sideways is 1200x1600 upright.
        case("orientation-png", "image", ["--to", "png", IN / "sideways.jpeg"], "png", extra=size_is(1200, 1600))
        case("orientation-webp", "image", ["--to", "webp", IN / "sideways.jpeg"], "webp", extra=size_is(1200, 1600))
        case("resize-1000", "image", ["--to", "jpg", "--max", "1000", IN / "photo.jpg"], "jpg", extra=size_is(1000, 750))
        case("resize-never-enlarges", "image", ["--to", "png", "--max", "9000", IN / "picture.webp"], "png", extra=size_is(1200, 800))

        def lossless_copy(outs, fin):
            assert outs[0].read_bytes() == (IN / "download.jfif").read_bytes(), "jfif->jpg should be a byte-for-byte copy"
            return "bit-identical"
        case("jfif-jpg-is-lossless", "image", ["--to", "jpg", IN / "download.jfif"], "jpg", extra=lossless_copy)

        def keeps_alpha(outs, fin):
            with Image.open(outs[0]) as im:
                im = im.convert("RGBA")
                assert im.getpixel((2, 2))[3] == 0, "corner should be transparent"
                assert im.getpixel((int(im.width * 0.3), int(im.height * 0.3)))[3] > 200, "disc should be opaque"
            return "alpha ok"
        for t in ("webp", "avif", "gif", "tiff", "ico"):
            case(f"alpha-{t}", "image", ["--to", t, IN / "logo.png"], t, extra=keeps_alpha)

        def white_bg(outs, fin):
            with Image.open(outs[0]) as im:
                assert min(im.convert("RGB").getpixel((2, 2))) > 245, "transparent areas should become white"
            return "white bg"
        case("alpha-flattens-jpg", "image", ["--to", "jpg", IN / "logo.png"], "jpg", extra=white_bg)

        def animated(outs, fin):
            with Image.open(outs[0]) as im:
                assert getattr(im, "n_frames", 1) > 1, "animation was lost"
            return "animated"
        case("gif-webp-keeps-animation", "image", ["--to", "webp", IN / "animation.gif"], "webp", extra=animated)
        case("svg-crisp-2000", "image", ["--to", "png", "--max", "2000", IN / "vector.svg"], "png", extra=size_is(2000, 1333))
        case("compress-photo-smaller", "image", ["--compress", "balanced", IN / "photo.jpg"], "jpg", extra=smaller)
        case("compress-png-smaller", "image", ["--compress", "balanced", IN / "screenshot.png"], "png", extra=smaller)
        case("convert-and-compress", "image", ["--to", "webp", "--compress", "max", IN / "photo.jpg"], "webp", extra=smaller)
        case("already-same", "image", ["--to", "png", IN / "logo.png"], "png", expect_note="Already PNG")
        case("gray-jpg", "image", ["--to", "png", IN / "gray.jpg"], "png")

        # Bulk: 24 JFIFs at once.
        bulk = sorted((IN / "bulk").glob("*.jfif"))

        def all_24(outs, fin):
            assert fin["done"] == 24, f"only {fin['done']} of 24"
            return f"24 files in {fin['ms']} ms"
        for t in ("jpg", "png", "webp", "avif"):
            case(f"bulk-jfif-{t}", "bulk", ["--to", t, *bulk], t, extra=all_24)
        case("bulk-jfif-webp-compressed", "bulk", ["--to", "webp", "--compress", "balanced", *bulk], "webp", extra=all_24)
        case("bulk-combine-pdf", "bulk", ["--to", "pdf", "--merge", *bulk], "pdf",
             extra=lambda outs, fin: (None if len(outs) == 1 else (_ for _ in ()).throw(AssertionError("expected one PDF"))) or "one file")

        # Names never collide and originals are never overwritten.
        clash = OUT / "no-clobber"
        if clash.exists():
            shutil.rmtree(clash)
        clash.mkdir(parents=True)
        (clash / "logo.jpg").write_bytes(b"precious")
        events, secs = run(["--to", "jpg", IN / "logo.png", "--out", clash])
        ok = (clash / "logo.jpg").read_bytes() == b"precious" and (clash / "logo (JPG).jpg").exists()
        results.append(("image", "never-overwrites", "ok" if ok else "FAIL", "existing file untouched" if ok else str(list(clash.iterdir())), secs))

        # Beside the original, the result says what it is (Windows hides extensions).
        beside = OUT / "beside"
        if beside.exists():
            shutil.rmtree(beside)
        beside.mkdir(parents=True)
        shutil.copy(IN / "gray.jpg", beside / "holiday.jfif")
        t0 = time.time()
        run(["--to", "jpg", beside / "holiday.jfif"])
        run(["--to", "png", beside / "holiday.jfif"])
        run(["--to", "png", beside / "holiday.jfif"])
        names = sorted(p.name for p in beside.iterdir())
        want_names = ["holiday (JPG).jpg", "holiday (PNG) (2).png", "holiday (PNG).png", "holiday.jfif"]
        results.append(("image", "names-result-by-type", "ok" if names == want_names else "FAIL", ", ".join(names), time.time() - t0))
        # Bad input is reported, not crashed on.
        bad = OUT / "_bad"
        bad.mkdir(parents=True, exist_ok=True)
        (bad / "broken.jpg").write_bytes(b"this is not a picture at all")
        (bad / "mislabeled.png").write_bytes((IN / "gray.jpg").read_bytes())
        case("corrupt-image-fails-cleanly", "image", ["--to", "png", bad / "broken.jpg"], "png", expect_fail="could not be read")
        case("mislabeled-still-converts", "image", ["--to", "webp", bad / "mislabeled.png"], "webp")
        case("missing-file", "image", ["--to", "png", bad / "nope.jpg"], "png", expect_fail="could not be found")

        # A file that cannot be read at first (still downloading, locked by a
        # sync tool...) must be retried, not reported as failed.
        late = OUT / "retry"
        if late.exists():
            shutil.rmtree(late)
        late.mkdir(parents=True)
        t0 = time.time()
        proc = subprocess.Popen([str(CLI), "--quiet", "--to", "png", str(late / "late.jfif")], stdout=subprocess.PIPE, text=True)
        time.sleep(0.35)
        shutil.copy(IN / "gray.jpg", late / "late.jfif")
        out, _ = proc.communicate(timeout=60)
        ok = (late / "late (PNG).png").exists() and '"itemFailed"' not in out
        results.append(("image", "retries-until-it-works", "ok" if ok else "FAIL", "recovered on a later attempt" if ok else out[-300:], time.time() - t0))
    if want(groups, "video"):
        def codec(name):
            def f(outs, fin):
                assert name in probe(outs[0]), f"expected {name}"
                return name
            return f

        def fast(limit):
            def f(outs, fin):
                assert fin["ms"] < limit, f"took {fin['ms']} ms (limit {limit})"
                return f"{fin['ms']} ms"
            return f
        case("mov-mp4-is-instant-copy", "video", ["--to", "mp4", IN / "phone.mov"], "mp4", extra=fast(1500))
        case("avi-mp4-reencodes-h264", "video", ["--to", "mp4", IN / "old.avi"], "mp4", extra=codec("h264"))
        case("video-compress-smaller", "video", ["--compress", "balanced", IN / "long1080.mp4"], "mp4", extra=smaller)
        case("video-compress-cpu", "video", ["--compress", "balanced", "--no-gpu", IN / "long1080.mp4"], "mp4", extra=smaller)
        case("video-resize-480", "video", ["--to", "mp4", "--max", "480", IN / "clip.mp4"], "mp4", extra=codec("854x480"))
        case("silent-video-to-mp3-fails", "video", ["--to", "mp3", IN / "silent.mp4"], "mp3", expect_fail="no sound")
        case("silent-video-to-webm", "video", ["--to", "webm", IN / "silent.mp4"], "webm")
        case("gif-to-mp4", "video", ["--to", "mp4", IN / "animation.gif"], "mp4", extra=codec("h264"))

    if want(groups, "audio"):
        case("audio-normalize", "audio", ["--to", "mp3", "--normalize", IN / "quiet.wav"], "mp3")
        case("audio-combine", "audio", ["--to", "mp3", "--merge", IN / "song.wav", IN / "quiet.wav"], "mp3",
             extra=lambda outs, fin: "00:00:16" in probe(outs[0]) and "16 s" or (_ for _ in ()).throw(AssertionError("expected 16 s")))
        case("wav-compress-is-flac", "audio", ["--compress", "balanced", IN / "song.wav"], "flac", extra=smaller)
        case("bulk-audio", "audio", ["--to", "m4a", IN / "song.wav", IN / "song.mp3", IN / "song.flac", IN / "song.ogg"], "m4a")

    if want(groups, "pdf"):
        def pages(n):
            def f(outs, fin):
                o = outs[0]
                got = len(list(o.iterdir())) if o.is_dir() else 1
                assert got == n, f"{got} pages, wanted {n}"
                return f"{n} pages"
            return f
        # Build inputs from our own output.
        tmp = OUT / "_pdfsrc"
        if tmp.exists():
            shutil.rmtree(tmp)
        tmp.mkdir(parents=True)
        run(["--to", "pdf", "--merge", IN / "photo.jpg", IN / "screenshot.png", IN / "logo.png", "--out", tmp])
        photos_pdf = next(tmp.glob("*.pdf"))
        case("pdf-photos-to-jpg", "pdf", ["--to", "jpg", photos_pdf], "jpg", extra=pages(3))
        case("pdf-compress-photos", "pdf", ["--compress", "balanced", photos_pdf], "pdf", extra=smaller)
        case("pdf-compress-max", "pdf", ["--compress", "max", photos_pdf], "pdf", extra=smaller)
        fin = case("pdf-merge", "pdf", ["--merge", IN / "text.pdf", photos_pdf], "pdf")
        merged = next((OUT / "pdf-merge").glob("*.pdf"), None)
        if merged:
            case("pdf-merged-page-count", "pdf", ["--to", "png", "--compress", "max", merged], "png")

        def has_words(outs, fin):
            t = outs[0].read_text(encoding="utf-8", errors="replace")
            assert "Quarterly report" in t and "Paragraph 40" in t, "text is missing"
            return "words ok"
        case("two-pdfs-one-job", "pdf", ["--to", "jpg", "--compress", "max", IN / "text.pdf", photos_pdf], "jpg",
             extra=lambda outs, fin: f"{fin['done']} PDFs" if fin["done"] == 2 else (_ for _ in ()).throw(AssertionError(f"{fin['done']} of 2")))
        case("pdf-text-content", "pdf", ["--to", "txt", IN / "text.pdf"], "txt", extra=has_words)
        case("pdf-scan-has-no-text", "pdf", ["--to", "txt", photos_pdf], "txt", expect_fail="no selectable text")
        bad = OUT / "_bad"
        bad.mkdir(parents=True, exist_ok=True)
        (bad / "broken.pdf").write_bytes(b"%PDF-1.4 nonsense")
        case("corrupt-pdf-fails-cleanly", "pdf", ["--to", "jpg", bad / "broken.pdf"], "jpg", expect_fail="damaged")

    if want(groups, "office") and sys.platform == "win32":
        def docx_words(outs, fin):
            t = outs[0].read_text(encoding="utf-8", errors="replace")
            assert "Quarterly report" in t and "Café & résumé <tagged>" in t and "Widgets\t42" in t, t[-200:]
            assert fin["ms"] < 500, f"should not need Word: {fin['ms']} ms"
            return f"words ok, {fin['ms']} ms"
        case("docx-txt-fast-path", "office", ["--to", "txt", IN / "report.docx"], "txt", extra=docx_words)
        case("office-bulk-mixed", "office", ["--to", "pdf", IN / "report.docx", IN / "legacy.doc", IN / "budget.xlsx", IN / "deck.pptx"], "pdf",
             extra=lambda outs, fin: f"{fin['done']} files" if fin["done"] == 4 else (_ for _ in ()).throw(AssertionError(f"{fin['done']} of 4")))

    if want(groups, "size"):
        # "Fit everything under N MB": the whole set must come in under the limit.
        def fits(limit_mb, done=None):
            def f(outs, fin):
                assert fin["targetBytes"] == int(limit_mb * 1048576), fin["targetBytes"]
                assert fin["finalBytes"] <= fin["targetBytes"], f"{fin['finalBytes']} bytes is over the limit"
                if done is not None:
                    assert fin["done"] == done, f"{fin['done']} compressed, wanted {done}"
                return f"{fin['finalBytes'] / 1048576:.2f} MB of {limit_mb}"
            return f
        bulk = sorted((IN / "bulk").glob("*.jfif"))
        case("fit-24-photos-in-5mb", "size", ["--fit-mb", "5", *bulk], "jpg", extra=fits(5, 24))
        case("fit-24-photos-in-1mb", "size", ["--fit-mb", "1", *bulk], "jpg", extra=fits(1, 24))
        # A video, a photo, audio, a PDF and a small logo: the small files are left alone.
        events, secs = run(["--fit-mb", "10", IN / "long1080.mp4", IN / "photo.jpg", IN / "song.wav", IN / "text.pdf", IN / "logo.png",
                            "--out", OUT / "fit-mixed"])
        fin = next(e for e in events if e["type"] == "finished")
        spared = [e for e in events if e["type"] == "itemDone" and e.get("note") == "Small enough already"]
        ok = fin["finalBytes"] <= 10 * 1048576 and fin["failed"] == 0 and len(spared) >= 1
        results.append(("size", "fit-mixed-set-in-10mb", "ok" if ok else "FAIL",
                        f"{fin['finalBytes'] / 1048576:.2f} MB, {fin['done']} compressed, {len(spared)} small files left alone", secs))
        case("fit-already-under", "size", ["--fit-mb", "50", IN / "photo.jpg", IN / "song.mp3"], "jpg", expect_note="Already under the limit")
        case("fit-impossible-video", "size", ["--fit-mb", "0.05", IN / "long1080.mp4"], "mp4", expect_fail="too long to fit")
        if (IN / "phone.heic").exists():
            case("fit-heic-becomes-jpg", "size", ["--fit-mb", "0.3", IN / "phone.heic"], "jpg", extra=fits(0.3, 1))
        for style, want_name in (("paren", "holiday (PNG).png"), ("dash", "holiday-png.png"), ("plain", "holiday.png")):
            d = OUT / f"naming-{style}"
            if d.exists():
                shutil.rmtree(d)
            d.mkdir(parents=True)
            shutil.copy(IN / "gray.jpg", d / "holiday.jfif")
            t0 = time.time()
            run(["--naming", style, "--to", "png", d / "holiday.jfif"])
            names = sorted(p.name for p in d.iterdir())
            results.append(("size", f"naming-{style}", "ok" if want_name in names else "FAIL", ", ".join(names), time.time() - t0))

    if want(groups, "tools"):
        tools_tests()

    # Report
    width = max(len(r[1]) for r in results) if results else 10
    bad = [r for r in results if r[2] == "FAIL"]
    skipped = [r for r in results if r[2] == "SKIP"]
    last = None
    for g, name, status, detail, secs in results:
        if g != last:
            print(f"\n[{g}]")
            last = g
        print(f"  {'PASS' if status == 'ok' else status}  {name.ljust(width)}  {secs:6.2f}s  {detail}")
    print(f"\n{len(results) - len(bad) - len(skipped)} passed, {len(bad)} failed" + (f", {len(skipped)} skipped" if skipped else ""))
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
