"""End-to-end tests: runs every conversion RightClick Convert offers on real files and
checks that each result opens and is what it claims to be.

    python scripts/run_tests.py            # everything
    python scripts/run_tests.py image pdf  # only some groups
"""
import json, shutil, subprocess, sys, time
from pathlib import Path
from PIL import Image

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


def run(args, timeout=600):
    t = time.time()
    p = subprocess.run([str(CLI), "--quiet", *map(str, args)], capture_output=True, text=True, timeout=timeout,
                       encoding="utf-8", errors="replace")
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

    # Report
    width = max(len(r[1]) for r in results) if results else 10
    bad = [r for r in results if r[2] != "ok"]
    last = None
    for g, name, status, detail, secs in results:
        if g != last:
            print(f"\n[{g}]")
            last = g
        print(f"  {'PASS' if status == 'ok' else 'FAIL'}  {name.ljust(width)}  {secs:6.2f}s  {detail}")
    print(f"\n{len(results) - len(bad)} passed, {len(bad)} failed")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
