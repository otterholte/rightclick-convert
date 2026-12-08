"""Times every AI image tool on this computer and prints a table.

    python scripts/bench.py            # two runs on the graphics card, one on the processor
    python scripts/bench.py --runs 3

Needs the models (`rcc-cli --models install all`) and Pillow. The first run on
a graphics backend includes preparing the model for it (Core ML compiles each
model once and keeps the result), which is why the first and later runs are
shown separately. Paste the table into docs/BENCHMARKS.md with the name of the
computer.
"""
import json, os, platform, shutil, subprocess, sys, tempfile, time
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
EXE = ".exe" if sys.platform == "win32" else ""
CLI = Path(os.environ.get("RCC_CLI", ROOT / "target" / "release" / f"rcc-cli{EXE}"))
RUNS = int(sys.argv[sys.argv.index("--runs") + 1]) if "--runs" in sys.argv else 2


def pictures(folder: Path):
    """The pictures the tools are timed on, made from the public-domain portrait."""
    p = Image.open(ROOT / "scripts" / "fixtures" / "portrait.jpg").convert("RGB")
    p.save(folder / "photo512.png")
    p.crop((128, 0, 384, 256)).save(folder / "photo256.png")
    big = p.resize((1024, 1024), Image.LANCZOS)
    big.save(folder / "photo1024.jpg", quality=92)
    noise = Image.merge("RGB", [Image.effect_noise(p.size, 22) for _ in range(3)])
    ImageChops.add(p, noise, 1, -128).save(folder / "noisy512.png")
    old = p.convert("L").convert("RGB")
    for line in [(60, 0, 95, 511), (300, 20, 250, 500), (0, 330, 511, 300), (400, 0, 430, 260)]:
        ImageDraw.Draw(old).line(line, fill=(245, 245, 245), width=3)
    old.save(folder / "scratched512.png")
    aged = ImageChops.add(old.resize((256, 256), Image.LANCZOS), Image.merge("RGB", [Image.effect_noise((256, 256), 14)] * 3), 1, -128)
    aged.save(folder / "old256.jpg", quality=88)


CASES = [
    ("Upscale 4× (Standard)", "512×512", ["realesr-general-x4v3"], ["--tool", "upscale-4x"], "photo512.png"),
    ("Upscale 4× (Standard)", "1024×1024", ["realesr-general-x4v3"], ["--tool", "upscale-4x"], "photo1024.jpg"),
    ("Upscale 4× High Quality", "256×256", ["realesrgan-x4plus"], ["--tool", "upscale-4x-hq"], "photo256.png"),
    ("Enhance Artwork", "256×256", ["realesrgan-anime"], ["--tool", "upscale-art"], "photo256.png"),
    ("Remove Background", "1024×1024", ["isnet-general"], ["--tool", "remove-bg"], "photo1024.jpg"),
    ("Remove Background, small model", "1024×1024", ["u2netp"], ["--tool", "remove-bg", "--small-model"], "photo1024.jpg"),
    ("Enhance Faces", "512×512, one face", ["yunet", "gfpgan"], ["--tool", "restore-faces"], "photo512.png"),
    ("Remove Noise", "512×512", ["scunet"], ["--tool", "restore-denoise"], "noisy512.png"),
    ("Repair Scratches", "512×512", ["scratch-detector"], ["--tool", "restore-scratches"], "scratched512.png"),
    ("Automatic Restoration", "256×256 old photo", ["scratch-detector", "scunet", "realesr-general-x4v3", "yunet", "gfpgan"], ["--tool", "restore"], "old256.jpg"),
]


LEFT_GPU = []  # why a model was moved off the graphics backend, if any was


def run(args, picture, backend, out):
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    t = time.time()
    p = subprocess.run([str(CLI), "--quiet", *args, "--backend", backend, "--out", str(out), str(picture)],
                       capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=1800,
                       env={**os.environ, "RCC_TRACE": "1"})
    if backend == "gpu":
        for line in p.stderr.splitlines():
            if line.startswith("[trace] ") and line[8:] not in LEFT_GPU:
                LEFT_GPU.append(line[8:])
    secs = time.time() - t
    fin = next((json.loads(l) for l in p.stdout.splitlines() if l.startswith('{"type":"finished"')), None)
    if not fin or fin["failed"]:
        return None
    return secs


def fmt(s):
    return "failed" if s is None else (f"{s:.1f} s" if s < 100 else f"{s:.0f} s")


def main():
    if not CLI.exists():
        sys.exit("build first: cargo build --release -p rcc-engine")
    engine = json.loads(subprocess.run([str(CLI), "--engine-info"], capture_output=True, text=True).stdout)
    models = json.loads(subprocess.run([str(CLI), "--models", "list"], capture_output=True, text=True, encoding="utf-8", errors="replace").stdout)
    have = {m["id"] for m in models if m["installed"]}
    gpu = engine.get("gpu") if engine.get("gpuWorks") else None
    print(f"Computer: {platform.platform()}, {platform.machine()}, {os.cpu_count()} processor threads, {engine.get('memoryMb')} MB of memory")
    print(f"AI engine: {engine.get('problem') or 'ok'}. Graphics backend: "
          + (f"{gpu} (works)" if gpu else f"none usable ({engine.get('gpuProblem') or 'not offered on this system'})"))
    print()
    work = Path(tempfile.mkdtemp(prefix="rcc-bench-"))
    pictures(work)
    head = ["Tool", "Picture"] + ([f"{gpu}, first run"] + [f"{gpu}, run {i}" for i in range(2, RUNS + 1)] if gpu else []) + ["Processor"]
    print("| " + " | ".join(head) + " |")
    print("| " + " | ".join(["---", "---"] + ["---:"] * (len(head) - 2)) + " |")
    for name, size, needs, args, picture in CASES:
        if any(m not in have for m in needs):
            print(f"| {name} | {size} | " + " | ".join(["model not installed"] * (len(head) - 2)) + " |", flush=True)
            continue
        cells = [fmt(run(args, work / picture, "gpu", work / "o")) for _ in range(RUNS)] if gpu else []
        # The processor is timed after one unmeasured run, so reading the model from disk is not counted.
        run(args, work / picture, "cpu", work / "o")
        cells.append(fmt(run(args, work / picture, "cpu", work / "o")))
        print(f"| {name} | {size} | " + " | ".join(cells) + " |", flush=True)
    if gpu:
        print()
        print("Every model stayed on the graphics backend." if not LEFT_GPU else
              "Moved to the processor part-way (those graphics timings are really processor timings):")
        for line in LEFT_GPU:
            print(f"- {line[:400]}")
    shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
