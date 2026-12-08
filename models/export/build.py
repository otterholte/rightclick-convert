"""Builds every model in models/manifest.json from its pinned sources and
checks the result against the manifest.

    pip install -r models/export/requirements.txt
    python models/export/build.py [--out FOLDER]

Models that upstream already publishes as ONNX are downloaded, checked and
copied unchanged; the others are exported from the official PyTorch weights.
The finished files are what the `models-v1` release holds, and together they
are the complete offline package: point Settings > Import models at the
folder, or run `rcc-cli --models import FOLDER`.
"""
import json, os, subprocess, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
if "--out" in sys.argv:
    os.environ["RCC_EXPORT_OUT"] = str(Path(sys.argv[sys.argv.index("--out") + 1]).resolve())

sys.path.insert(0, str(HERE))
import common  # noqa: E402

EXPORTS = [["realesrgan.py"], ["denoise.py", "scunet"], ["oldphoto.py"], ["ddcolor.py"]]
UPSTREAM = ["isnet-general-use.onnx", "u2netp.onnx", "face_detection_yunet_2023mar.onnx"]


def main():
    # Models with an address of their own (SeedVR2) are downloaded from there
    # by the app, so they are not built or published here.
    manifest = [m for m in json.loads((HERE.parent / "manifest.json").read_text())["models"]
                if not m.get("url") or m["file"] in UPSTREAM]
    for name in UPSTREAM:
        common.passthrough(name)
    for script in EXPORTS:
        subprocess.run([sys.executable, str(HERE / script[0]), *script[1:]], check=True)

    bad = 0
    lines = []
    for m in manifest:
        path = common.OUT / m["file"]
        if not path.exists():
            print(f"MISSING   {m['file']}")
            bad += 1
            continue
        size, digest = path.stat().st_size, common.sha256(path)
        ok = size == m["bytes"] and digest == m["sha256"]
        print(f"{'ok       ' if ok else 'DIFFERENT'} {m['file']}  {size} bytes  {digest}")
        if not ok:
            print(f"          manifest: {m['bytes']} bytes  {m['sha256']}")
            bad += 1
        lines.append(f"{digest}  {m['file']}")
    (common.OUT / "SHA256SUMS").write_text("\n".join(lines) + "\n")
    if bad:
        sys.exit(f"{bad} model(s) do not match models/manifest.json")
    print(f"all {len(manifest)} models match the manifest: {common.OUT}")


if __name__ == "__main__":
    main()
